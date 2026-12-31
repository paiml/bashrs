//! Bracket-expression (`[...]`) scanning and case-pattern bracket stepping for SC2136.

use super::mask_state::find_and_unescape_backtick;
use super::{CaseFrame, CasePhase, Frame, ParenScanner};

const TAG_SINGLE: u8 = 0;
const TAG_ANSI: u8 = 1;
pub(super) const TAG_DOUBLE: u8 = 2;
pub(super) const TAG_BRACE_PLAIN: u8 = 3;
pub(super) const TAG_BRACE_DOUBLE: u8 = 4;
pub(super) const TAG_CMDSUB: u8 = 5;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum BracketState {
    #[default]
    Outside,
    First,
    AfterCaret,
    Inside,
}

fn skip_line_conts(bytes: &[u8], mut j: usize) -> usize {
    loop {
        if bytes.get(j..j + 2) == Some(b"\\\n") {
            j += 2;
        } else if bytes.get(j..j + 3) == Some(b"\\\r\n") {
            j += 3;
        } else {
            return j;
        }
    }
}

fn is_posix_non_class_delim(b: u8) -> bool {
    matches!(
        b,
        b' ' | b'\t'
            | b'\r'
            | b'\n'
            | b';'
            | b']'
            | b'['
            | b')'
            | b'('
            | b'|'
            | b'&'
            | b'\''
            | b'"'
            | b'`'
            | b'$'
            | b'\\'
    )
}

pub(super) fn match_posix_class(bytes: &[u8], i: usize) -> Option<usize> {
    if bytes.get(i) != Some(&b'[') {
        return None;
    }
    let &delim = bytes.get(i + 1)?;
    if !matches!(delim, b':' | b'.' | b'=') {
        return None;
    }
    let mut j = i + 2;
    while j < bytes.len() {
        if bytes[j] == delim && bytes.get(j + 1) == Some(&b']') {
            return Some(j + 2);
        }
        let invalid = if delim == b':' {
            !bytes[j].is_ascii_alphabetic()
        } else {
            is_posix_non_class_delim(bytes[j])
        };
        if invalid {
            return None;
        }
        j += 1;
    }
    None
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

pub(super) fn step_bracket_fields(bracket: &mut BracketState, bytes: &[u8], i: usize) -> usize {
    match bytes[i] {
        b'\\' => step_bracket_escape(bracket, bytes, i),
        b'[' => {
            *bracket = BracketState::Inside;
            match_posix_class(bytes, i).unwrap_or(i + 1)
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

fn is_scan_delim_at(bytes: &[u8], i: usize, allow_space: bool) -> bool {
    (!allow_space && matches!(bytes[i], b' ' | b'\t'))
        || matches!(bytes[i], b'\r' | b'\n' | b';')
        || (matches!(bytes[i], b'&' | b'|') && bytes.get(i + 1) == Some(&bytes[i]))
        || (bytes[i] == b')' && bytes.get(i + 1) != Some(&b']'))
}

impl<'a, 'b> ParenScanner<'a, 'b> {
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

    fn skip_scan_single(&mut self, start: usize, ansi: bool) -> usize {
        let tag = if ansi { TAG_ANSI } else { TAG_SINGLE };
        if let Some(&(end, _)) = self.atom_end.get(&(start, tag)) {
            return end;
        }
        let mut i = start + 1;
        while i < self.bytes.len() {
            match self.bytes[i] {
                b'\\' if ansi => {
                    i = if self.bytes.get(i + 1..i + 3) == Some(b"\r\n") {
                        i + 3
                    } else {
                        (i + 2).min(self.bytes.len())
                    };
                }
                b'\'' => {
                    i += 1;
                    break;
                }
                _ => i += 1,
            }
        }
        self.atom_end.insert((start, tag), (i, 0));
        i
    }

    fn advance_bracket_dollar(&mut self, i: usize) -> usize {
        match self.bytes.get(i + 1) {
            Some(b'\'') if i + 1 < self.quote_limit => self.skip_scan_single(i + 1, true),
            Some(b'{') => {
                self.scan_sub_frame(i, i + 2, Frame::Brace { in_double: false }, TAG_BRACE_PLAIN)
            }
            Some(b'(') => self.scan_sub_frame(i, i + 2, Frame::CmdSubst(i), TAG_CMDSUB),
            _ => i + 1,
        }
    }

    fn advance_bracket_atom(&mut self, i: usize) -> usize {
        match self.bytes[i] {
            b'\\' => {
                if self.bytes.get(i + 1..i + 3) == Some(b"\r\n") {
                    i + 3
                } else {
                    (i + 2).min(self.bytes.len())
                }
            }
            b'\'' if i < self.quote_limit => self.skip_scan_single(i, false),
            b'"' if i < self.quote_limit => {
                self.scan_sub_frame(i, i + 1, Frame::DoubleQuote, TAG_DOUBLE)
            }
            b'`' => find_and_unescape_backtick(self.bytes, i, false)
                .map_or(i + 1, |(_, _, close)| close + 1),
            b'$' => self.advance_bracket_dollar(i),
            b'[' => match_posix_class(self.bytes, i).unwrap_or(i + 1),
            _ => i + 1,
        }
    }

    fn scan_closing_bracket(&mut self, start: usize, allow_space: bool) -> Result<(), usize> {
        let mut i = skip_line_conts(self.bytes, start);
        if matches!(self.bytes.get(i), Some(b'^' | b'!')) {
            i = skip_line_conts(self.bytes, i + 1);
        }
        if self.bytes.get(i) == Some(&b']') {
            i += 1;
        }
        while i < self.bytes.len() {
            if is_scan_delim_at(self.bytes, i, allow_space) {
                return Err(i);
            }
            if self.bytes[i] == b']' {
                return Ok(());
            }
            i = self.advance_bracket_atom(i);
        }
        Err(self.bytes.len())
    }

    pub(super) fn has_closing_bracket_from(&mut self, start: usize, allow_space: bool) -> bool {
        if start < self.no_close_bracket_until {
            return false;
        }
        match self.scan_closing_bracket(start, allow_space) {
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
            b'`' => self.scan_backtick(i, false),
            _ => self.open_quote(i, b),
        }
    }

    fn try_open_case_bracket(&mut self, i: usize) -> Option<usize> {
        if self.bytes[i] != b'[' || !self.has_closing_bracket_from(i + 1, false) {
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

    fn reset_case_bracket(&mut self) {
        if let Some(top) = self.cases.last_mut() {
            if let CasePhase::InPattern { bracket, .. } = &mut top.phase {
                *bracket = BracketState::Outside;
            }
        }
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
        let b = self.bytes[i];
        if matches!(b, b' ' | b'\t' | b'\r' | b'\n' | b';') {
            self.reset_case_bracket();
            return None;
        }
        self.at_word_start = false;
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
        let CasePhase::InPattern { bracket, .. } = &mut top.phase else {
            return i + 1;
        };
        step_bracket_fields(bracket, self.bytes, i)
    }
}
