//! Bracket-expression (`[...]`) scanning and case-pattern bracket stepping for SC2136.

use std::collections::HashMap;

use super::super::{is_prefix_keyword, word_at};
use super::{CaseFrame, CasePhase, ParenScanner};

const TAG_SINGLE: u8 = 0;
const TAG_ANSI: u8 = 1;
const TAG_DOUBLE: u8 = 2;
const TAG_BRACE_PLAIN: u8 = 3;
const TAG_BRACE_DOUBLE: u8 = 4;
const TAG_BACKTICK: u8 = 5;
const TAG_CMDSUB: u8 = 6;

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

fn step_escape(bytes: &[u8], i: usize) -> usize {
    if bytes.get(i + 1..i + 3) == Some(b"\r\n") {
        return i + 3;
    }
    (i + 2).min(bytes.len())
}

fn step_bt_double_bs(bytes: &[u8], i: usize) -> usize {
    let j = skip_line_conts(bytes, i + 2);
    if matches!(
        bytes.get(j..j + 2),
        Some(b"\\\\" | b"\\\"" | b"\\$" | b"\\`" | b"\r\n")
    ) {
        return j + 2;
    }
    if bytes.get(j) == Some(&b'`') {
        return j;
    }
    (j + 1).min(bytes.len())
}

fn step_ansi_bt_bs(bytes: &[u8], i: usize) -> usize {
    if bytes.get(i..i + 2) != Some(b"\\\\") {
        return step_escape(bytes, i);
    }
    let j = skip_line_conts(bytes, i + 2);
    if matches!(bytes.get(j..j + 2), Some(b"\\\\" | b"\r\n")) {
        return j + 2;
    }
    if bytes.get(j) == Some(&b'`') {
        return j;
    }
    (j + 1).min(bytes.len())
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
        if matches!(
            bytes[j],
            b' ' | b'\t' | b'\r' | b'\n' | b';' | b']' | b'[' | b')' | b'(' | b'|' | b'&'
        ) {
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

fn is_scan_delim_at(bytes: &[u8], i: usize) -> bool {
    matches!(bytes[i], b' ' | b'\t' | b'\r' | b'\n' | b';')
        || (matches!(bytes[i], b'&' | b'|') && bytes.get(i + 1) == Some(&bytes[i]))
        || (bytes[i] == b')' && bytes.get(i + 1) != Some(&b']'))
}

struct BracketScanCtx<'a> {
    bytes: &'a [u8],
    quote_limit: usize,
    in_double_backtick: bool,
    atom_end: &'a mut HashMap<(usize, u8), usize>,
}

#[derive(Clone, Copy)]
struct MiniCase {
    depth: usize,
    phase: u8,
    pat_parens: usize,
    at_pat_start: bool,
}

impl<'a> BracketScanCtx<'a> {
    fn memo_tag(&self, tag: u8) -> u8 {
        if self.in_double_backtick {
            tag | 0x80
        } else {
            tag
        }
    }

    fn skip_single(&mut self, start: usize, ansi: bool) -> usize {
        let tag = self.memo_tag(if ansi { TAG_ANSI } else { TAG_SINGLE });
        if let Some(&end) = self.atom_end.get(&(start, tag)) {
            return end;
        }
        let mut i = start + 1;
        while i < self.bytes.len() {
            match self.bytes[i] {
                b'\\' if ansi && self.in_double_backtick => i = step_ansi_bt_bs(self.bytes, i),
                b'\\' if ansi => i = step_escape(self.bytes, i),
                b'`' if self.in_double_backtick => break,
                b'\'' => {
                    i += 1;
                    break;
                }
                _ => i += 1,
            }
        }
        self.atom_end.insert((start, tag), i);
        i
    }

    fn step_double_byte(&mut self, i: usize) -> Result<usize, usize> {
        match self.bytes[i] {
            b'\\' if self.in_double_backtick && self.bytes.get(i..i + 2) == Some(b"\\\\") => {
                Ok(step_bt_double_bs(self.bytes, i))
            }
            b'\\' if self.in_double_backtick && self.bytes.get(i..i + 2) == Some(b"\\\"") => {
                Err(i + 2)
            }
            b'\\' => Ok(step_escape(self.bytes, i)),
            b'"' => Err(i + 1),
            b'`' if self.in_double_backtick => Err(i),
            b'`' => Ok(self.skip_backtick(i)),
            b'$' if self.bytes.get(i + 1) == Some(&b'(') => Ok(self.skip_cmdsub(i)),
            b'$' if self.bytes.get(i + 1) == Some(&b'{') => Ok(self.skip_brace(i, true)),
            _ => Ok(i + 1),
        }
    }

    fn skip_double(&mut self, start: usize, body_start: usize) -> usize {
        let tag = self.memo_tag(TAG_DOUBLE);
        if let Some(&end) = self.atom_end.get(&(start, tag)) {
            return end;
        }
        let mut i = body_start;
        while i < self.bytes.len() {
            match self.step_double_byte(i) {
                Ok(next) => i = next,
                Err(end) => {
                    i = end;
                    break;
                }
            }
        }
        self.atom_end.insert((start, tag), i);
        i
    }

    fn skip_backtick(&mut self, start: usize) -> usize {
        let tag = self.memo_tag(TAG_BACKTICK);
        if let Some(&end) = self.atom_end.get(&(start, tag)) {
            return end;
        }
        let mut i = start + 1;
        while i < self.bytes.len() {
            match self.bytes[i] {
                b'\\' => i = step_escape(self.bytes, i),
                b'`' => {
                    i += 1;
                    break;
                }
                _ => i += 1,
            }
        }
        self.atom_end.insert((start, tag), i);
        i
    }

    fn step_code_bs(&mut self, i: usize) -> usize {
        if self.in_double_backtick {
            if self.bytes.get(i..i + 2) == Some(b"\\\\") {
                return step_bt_double_bs(self.bytes, i);
            }
            if self.bytes.get(i..i + 2) == Some(b"\\\"") && i < self.quote_limit {
                return self.skip_double(i, i + 2);
            }
        }
        step_escape(self.bytes, i)
    }

    fn step_dollar_atom(&mut self, i: usize, allow_ansi: bool, in_double: bool) -> usize {
        match self.bytes.get(i + 1) {
            Some(b'\'') if allow_ansi && i + 1 < self.quote_limit => self.skip_single(i + 1, true),
            Some(b'{') => self.skip_brace(i, in_double),
            Some(b'(') => self.skip_cmdsub(i),
            _ => i + 1,
        }
    }

    fn skip_brace(&mut self, start: usize, in_double: bool) -> usize {
        let tag = self.memo_tag(if in_double {
            TAG_BRACE_DOUBLE
        } else {
            TAG_BRACE_PLAIN
        });
        if let Some(&end) = self.atom_end.get(&(start, tag)) {
            return end;
        }
        let mut i = start + 2;
        while i < self.bytes.len() {
            match self.bytes[i] {
                b'\\' => i = self.step_code_bs(i),
                b'}' => {
                    i += 1;
                    break;
                }
                b'"' if i < self.quote_limit => i = self.skip_double(i, i + 1),
                b'\'' if !in_double && i < self.quote_limit => i = self.skip_single(i, false),
                b'`' if self.in_double_backtick => break,
                b'`' => i = self.skip_backtick(i),
                b'$' => i = self.step_dollar_atom(i, !in_double, in_double),
                _ => i += 1,
            }
        }
        self.atom_end.insert((start, tag), i);
        i
    }

    fn advance_mini_case_word(
        word: &[u8],
        depth: usize,
        cmd_pos: &mut bool,
        case_stack: &mut Vec<MiniCase>,
    ) -> bool {
        let Some(top) = case_stack.last_mut().filter(|c| c.depth == depth) else {
            return false;
        };
        match top.phase {
            0 => top.phase = 1,
            1 if word == b"in" => {
                top.phase = 2;
                top.pat_parens = 0;
                top.at_pat_start = true;
            }
            1 => {
                case_stack.pop();
            }
            2 if word == b"esac" && top.at_pat_start && top.pat_parens == 0 => {
                case_stack.pop();
            }
            2 => top.at_pat_start = false,
            3 if *cmd_pos && word == b"esac" => {
                case_stack.pop();
            }
            _ => return false,
        }
        *cmd_pos = false;
        true
    }

    fn step_cmdsub_word(
        &self,
        i: usize,
        depth: usize,
        cmd_pos: &mut bool,
        case_stack: &mut Vec<MiniCase>,
    ) -> usize {
        let Some((word, end)) = word_at(self.bytes, i) else {
            return i + 1;
        };
        if Self::advance_mini_case_word(word, depth, cmd_pos, case_stack) {
            return end;
        }
        if *cmd_pos && word == b"case" {
            case_stack.push(MiniCase {
                depth,
                phase: 0,
                pat_parens: 0,
                at_pat_start: false,
            });
            *cmd_pos = false;
        } else {
            *cmd_pos = *cmd_pos && is_prefix_keyword(word);
        }
        end
    }

    fn skip_cmdsub_comment(&self, mut i: usize) -> usize {
        while i < self.bytes.len() && self.bytes[i] != b'\n' {
            if self.in_double_backtick && self.bytes[i] == b'`' {
                break;
            }
            i += 1;
        }
        i
    }

    fn step_cmdsub_open_paren(
        &self,
        depth: &mut usize,
        cmd_pos: &mut bool,
        case_stack: &mut [MiniCase],
    ) {
        if let Some(m) = case_stack.last_mut() {
            if m.depth == *depth && m.phase == 2 {
                if m.at_pat_start {
                    m.at_pat_start = false;
                } else {
                    m.pat_parens += 1;
                }
                return;
            }
        }
        *depth += 1;
        *cmd_pos = true;
    }

    fn step_cmdsub_close_paren(
        &self,
        depth: &mut usize,
        cmd_pos: &mut bool,
        case_stack: &mut Vec<MiniCase>,
    ) {
        if let Some(m) = case_stack.last_mut() {
            if m.depth == *depth && m.phase == 2 {
                if m.pat_parens > 0 {
                    m.pat_parens -= 1;
                } else {
                    m.phase = 3;
                    *cmd_pos = true;
                }
                return;
            }
        }
        while case_stack.last().is_some_and(|c| c.depth >= *depth) {
            case_stack.pop();
        }
        *depth -= 1;
        *cmd_pos = false;
    }

    fn try_step_case_semi(
        &self,
        i: usize,
        depth: usize,
        cmd_pos: &mut bool,
        case_stack: &mut [MiniCase],
    ) -> Option<usize> {
        let m = case_stack
            .last_mut()
            .filter(|c| c.depth == depth && c.phase == 3)?;
        if !matches!(self.bytes.get(i..i + 2), Some(b";;" | b";&")) {
            return None;
        }
        m.phase = 2;
        m.pat_parens = 0;
        m.at_pat_start = true;
        *cmd_pos = true;
        Some(if self.bytes.get(i..i + 3) == Some(b";;&") {
            i + 3
        } else {
            i + 2
        })
    }

    fn abort_or_pipe_mini_case(b: u8, depth: usize, case_stack: &mut Vec<MiniCase>) -> bool {
        let Some(c) = case_stack.last_mut().filter(|c| c.depth == depth) else {
            return false;
        };
        if c.phase == 0 || (c.phase == 1 && b != b'\n') {
            case_stack.pop();
            return false;
        }
        if b == b'|' && c.phase == 2 {
            c.at_pat_start = false;
            return true;
        }
        false
    }

    fn step_cmdsub_sep(
        &self,
        i: usize,
        b: u8,
        depth: usize,
        cmd_pos: &mut bool,
        case_stack: &mut Vec<MiniCase>,
    ) -> usize {
        if b == b';' {
            if let Some(next) = self.try_step_case_semi(i, depth, cmd_pos, case_stack) {
                return next;
            }
        }
        if Self::abort_or_pipe_mini_case(b, depth, case_stack) {
            return i + 1;
        }
        let in_pat = case_stack
            .last()
            .is_some_and(|c| c.depth == depth && c.phase == 2);
        if !in_pat {
            *cmd_pos = true;
        }
        i + 1
    }

    fn step_cmdsub_atom(&mut self, i: usize, depth: usize, case_stack: &mut [MiniCase]) -> usize {
        if let Some(m) = case_stack.last_mut() {
            if m.depth == depth {
                if m.phase == 0 {
                    m.phase = 1;
                } else if m.phase == 2 {
                    m.at_pat_start = false;
                }
            }
        }
        self.advance_bracket_atom(i)
    }

    fn skip_cmdsub(&mut self, start: usize) -> usize {
        let tag = self.memo_tag(TAG_CMDSUB);
        if let Some(&end) = self.atom_end.get(&(start, tag)) {
            return end;
        }
        let mut i = start + 2;
        let mut depth = 1usize;
        let mut cmd_pos = true;
        let mut at_word_start = true;
        let mut case_stack: Vec<MiniCase> = Vec::new();
        while i < self.bytes.len() && depth > 0 {
            let b = self.bytes[i];
            match b {
                b'`' if self.in_double_backtick => break,
                b'#' if at_word_start
                    && !case_stack
                        .last()
                        .is_some_and(|c| c.depth == depth && c.phase == 2 && c.pat_parens > 0) =>
                {
                    i = self.skip_cmdsub_comment(i);
                }
                b'\\' | b'\'' | b'"' | b'`' | b'$' => {
                    i = self.step_cmdsub_atom(i, depth, &mut case_stack);
                    cmd_pos = false;
                    at_word_start = false;
                }
                b'(' => {
                    self.step_cmdsub_open_paren(&mut depth, &mut cmd_pos, &mut case_stack);
                    at_word_start = true;
                    i += 1;
                }
                b')' => {
                    self.step_cmdsub_close_paren(&mut depth, &mut cmd_pos, &mut case_stack);
                    at_word_start = true;
                    i += 1;
                }
                b';' | b'|' | b'&' | b'\n' => {
                    i = self.step_cmdsub_sep(i, b, depth, &mut cmd_pos, &mut case_stack);
                    at_word_start = true;
                }
                b' ' | b'\t' | b'\r' => {
                    at_word_start = true;
                    i += 1;
                }
                _ if at_word_start => {
                    i = self.step_cmdsub_word(i, depth, &mut cmd_pos, &mut case_stack);
                    at_word_start = false;
                }
                _ => i += 1,
            }
        }
        self.atom_end.insert((start, tag), i);
        i
    }

    fn advance_bracket_atom(&mut self, i: usize) -> usize {
        match self.bytes[i] {
            b'\\' => self.step_code_bs(i),
            b'\'' if i < self.quote_limit => self.skip_single(i, false),
            b'"' if i < self.quote_limit => self.skip_double(i, i + 1),
            b'`' => self.skip_backtick(i),
            b'$' => self.step_dollar_atom(i, true, false),
            b'[' => match_posix_class(self.bytes, i).unwrap_or(i + 1),
            _ => i + 1,
        }
    }

    fn scan_closing_bracket(&mut self, start: usize) -> Result<(), usize> {
        let mut i = skip_line_conts(self.bytes, start);
        if matches!(self.bytes.get(i), Some(b'^' | b'!')) {
            i = skip_line_conts(self.bytes, i + 1);
        }
        if self.bytes.get(i) == Some(&b']') {
            i += 1;
        }
        while i < self.bytes.len() {
            if self.in_double_backtick && self.bytes[i] == b'`' {
                return Err(i);
            }
            if is_scan_delim_at(self.bytes, i) {
                return Err(i);
            }
            if self.bytes[i] == b']' {
                return Ok(());
            }
            i = self.advance_bracket_atom(i);
        }
        Err(self.bytes.len())
    }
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
        let mut ctx = BracketScanCtx {
            bytes: self.bytes,
            quote_limit: self.quote_limit,
            in_double_backtick: self.in_double_backtick(),
            atom_end: &mut self.atom_end,
        };
        match ctx.scan_closing_bracket(start) {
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
        if b == b'\\' && self.in_double_backtick() {
            if let Some((next, _)) = self.step_backtick_bs(i, false) {
                self.set_case_bracket_inside();
                return Some(next);
            }
        }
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
