//! Bracket-expression (`[...]`) scanning and case-pattern bracket stepping for SC2136.

use super::{CaseFrame, CasePhase, ParenScanner};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum BracketState {
    #[default]
    Outside,
    First,
    AfterCaret,
    Inside,
}

fn step_bracket_escape(bracket: &mut BracketState, bytes: &[u8], i: usize) -> usize {
    if bytes.get(i + 1) == Some(&b'\n') {
        return i + 2;
    }
    if bytes.get(i + 1..i + 3) == Some(b"\r\n") {
        return i + 3;
    }
    *bracket = BracketState::Inside;
    (i + 2).min(bytes.len())
}

pub(super) fn step_bracket_fields(
    bracket: &mut BracketState,
    posix: &mut u8,
    bytes: &[u8],
    i: usize,
) -> usize {
    if *posix != 0 {
        let hit = bytes[i] == *posix && bytes.get(i + 1) == Some(&b']');
        if hit {
            *posix = 0;
        }
        return if hit { i + 2 } else { i + 1 };
    }
    match bytes[i] {
        b'\\' => step_bracket_escape(bracket, bytes, i),
        b'[' if matches!(bytes.get(i + 1), Some(b':' | b'.' | b'=')) => {
            *posix = bytes[i + 1];
            *bracket = BracketState::Inside;
            i + 2
        }
        b'^' | b'!' if *bracket == BracketState::First => {
            *bracket = BracketState::AfterCaret;
            i + 1
        }
        b']' => {
            let literal = matches!(*bracket, BracketState::First | BracketState::AfterCaret);
            *bracket = if literal {
                BracketState::Inside
            } else {
                BracketState::Outside
            };
            i + 1
        }
        _ => {
            *bracket = BracketState::Inside;
            i + 1
        }
    }
}

fn skip_scan_single(bytes: &[u8], start: usize) -> usize {
    let mut i = start + 1;
    while i < bytes.len() && bytes[i] != b'\'' {
        i += 1;
    }
    (i + 1).min(bytes.len())
}

fn skip_scan_double(bytes: &[u8], start: usize) -> usize {
    let mut i = start + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i = (i + 2).min(bytes.len()),
            b'"' => return i + 1,
            _ => i += 1,
        }
    }
    bytes.len()
}

fn skip_scan_cmdsub(bytes: &[u8], start: usize) -> usize {
    let mut i = start + 2;
    let mut depth = 1usize;
    while i < bytes.len() && depth > 0 {
        match bytes[i] {
            b'\\' => i = (i + 2).min(bytes.len()),
            b'\'' => i = skip_scan_single(bytes, i),
            b'"' => i = skip_scan_double(bytes, i),
            b'(' => {
                depth += 1;
                i += 1;
            }
            b')' => {
                depth -= 1;
                i += 1;
            }
            _ => i += 1,
        }
    }
    i
}

fn is_scan_delim(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r' | b'\n' | b';')
}

fn scan_posix_class(bytes: &[u8], mut i: usize, delim: u8) -> Result<usize, usize> {
    while i < bytes.len() {
        if bytes[i] == delim && bytes.get(i + 1) == Some(&b']') {
            return Ok(i + 2);
        }
        if is_scan_delim(bytes[i]) {
            return Err(i);
        }
        i += 1;
    }
    Err(bytes.len())
}

fn advance_bracket_atom(bytes: &[u8], i: usize) -> Result<usize, usize> {
    match bytes[i] {
        b'\\' => Ok((i + 2).min(bytes.len())),
        b'\'' => Ok(skip_scan_single(bytes, i)),
        b'"' => Ok(skip_scan_double(bytes, i)),
        b'$' if bytes.get(i + 1) == Some(&b'(') => Ok(skip_scan_cmdsub(bytes, i)),
        b'[' if matches!(bytes.get(i + 1), Some(b':' | b'.' | b'=')) => {
            scan_posix_class(bytes, i + 2, bytes[i + 1])
        }
        _ => Ok(i + 1),
    }
}

fn scan_closing_bracket(bytes: &[u8], start: usize) -> Result<(), usize> {
    let mut i = start;
    if matches!(bytes.get(i), Some(b'^' | b'!')) {
        i += 1;
    }
    if bytes.get(i) == Some(&b']') {
        i += 1;
    }
    while i < bytes.len() {
        let b = bytes[i];
        if is_scan_delim(b) {
            return Err(i);
        }
        if b == b']' {
            return Ok(());
        }
        i = advance_bracket_atom(bytes, i)?;
    }
    Err(bytes.len())
}

impl<'a> ParenScanner<'a> {
    pub(super) fn in_case_extglob(&self) -> bool {
        let depth = self.frames.len();
        matches!(
            self.cases.last(),
            Some(CaseFrame {
                frame_depth,
                phase: CasePhase::InPattern { pat_parens, .. }
            }) if *frame_depth == depth && *pat_parens > 0
        )
    }

    pub(super) fn split_pattern_bracket(&mut self, word: &[u8], i: usize) -> Option<usize> {
        if !self.in_active_pattern() {
            return None;
        }
        let bpos = word.iter().position(|&b| b == b'[')?;
        if bpos == 0 {
            return None;
        }
        self.at_word_start = false;
        let depth = self.frames.len();
        if let Some(top) = self.cases.last_mut().filter(|c| c.frame_depth == depth) {
            if let CasePhase::InPattern { at_pat_start, .. } = &mut top.phase {
                *at_pat_start = false;
            }
        }
        Some(i + bpos)
    }
    pub(super) fn has_closing_bracket_from(&mut self, start: usize) -> bool {
        if start < self.no_close_bracket_until {
            return false;
        }
        match scan_closing_bracket(self.bytes, start) {
            Ok(()) => true,
            Err(end) => {
                self.no_close_bracket_until = self.no_close_bracket_until.max(end);
                false
            }
        }
    }

    fn step_case_bracket_special(&mut self, i: usize, b: u8) -> usize {
        match b {
            b'$' => self.step_dollar(i),
            b'`' => {
                self.toggle_backtick(i, false);
                i + 1
            }
            _ => self.open_quote(i, b),
        }
    }

    fn try_open_case_bracket(&mut self, i: usize) -> Option<usize> {
        if self.bytes[i] != b'[' || !self.has_closing_bracket_from(i + 1) {
            return None;
        }
        let depth = self.frames.len();
        if let Some(top) = self.cases.last_mut().filter(|c| c.frame_depth == depth) {
            if let CasePhase::InPattern {
                at_pat_start,
                bracket,
                ..
            } = &mut top.phase
            {
                *bracket = BracketState::First;
                *at_pat_start = false;
            }
        }
        self.at_word_start = false;
        Some(i + 1)
    }

    pub(super) fn step_case_pattern_bracket(&mut self, i: usize) -> Option<usize> {
        let depth = self.frames.len();
        let in_bracket = matches!(
            self.cases.last(),
            Some(c) if c.frame_depth == depth
                && matches!(c.phase, CasePhase::InPattern { bracket, .. } if bracket != BracketState::Outside)
        );
        if !in_bracket {
            return if self.in_active_pattern() {
                self.try_open_case_bracket(i)
            } else {
                None
            };
        }
        self.at_word_start = false;
        let b = self.bytes[i];
        if matches!(b, b'$' | b'`') || (matches!(b, b'"' | b'\'') && i < self.quote_limit) {
            self.set_case_bracket_inside();
            return Some(self.step_case_bracket_special(i, b));
        }
        let next = self.advance_case_bracket_byte(i);
        self.line_num += self.bytes[i..next].iter().filter(|&&c| c == b'\n').count();
        Some(next)
    }

    fn set_case_bracket_inside(&mut self) {
        if let Some(top) = self.cases.last_mut() {
            if let CasePhase::InPattern { bracket, .. } = &mut top.phase {
                *bracket = BracketState::Inside;
            }
        }
    }

    fn advance_case_bracket_byte(&mut self, i: usize) -> usize {
        let Some(top) = self.cases.last_mut() else {
            return i + 1;
        };
        let CasePhase::InPattern { bracket, posix, .. } = &mut top.phase else {
            return i + 1;
        };
        step_bracket_fields(bracket, posix, self.bytes, i)
    }
}
