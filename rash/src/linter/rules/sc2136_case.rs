//! `case` / `[[ ... ]]` pattern RHS / `coproc` state transitions for the SC2136 scanner.

use super::bracket_state::{step_bracket_fields, BracketMode, BracketState};
use super::{CaseFrame, CasePhase, Frame, ParenScanner};
use crate::linter::rules::sc2136::{is_compound_opener, is_prefix_keyword};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum RegexRhs {
    #[default]
    Off,
    AwaitingPattern,
    InPattern,
}

#[derive(Clone, Copy, Default)]
pub(super) struct RegexState {
    pub(super) rhs: RegexRhs,
    pub(super) bracket: BracketState,
    pub(super) group_base: usize,
    pub(super) is_glob: bool,
}

impl RegexState {
    pub(super) fn reset(&mut self) {
        self.rhs = RegexRhs::Off;
        self.bracket = BracketState::Outside;
        self.group_base = 0;
        self.is_glob = false;
    }

    fn step_bracket(&mut self, bytes: &[u8], i: usize) -> usize {
        step_bracket_fields(&mut self.bracket, bytes, i)
    }
}

impl<'a, 'b> ParenScanner<'a, 'b> {
    fn reset_regex(&mut self) {
        if let Some((_, regex)) = self.scope_db.last_mut() {
            regex.reset();
        }
    }

    fn step_regex_awaiting(&mut self, i: usize, rhs: RegexRhs) -> Option<Option<usize>> {
        if rhs != RegexRhs::AwaitingPattern {
            return None;
        }
        let b = self.bytes[i];
        if matches!(b, b' ' | b'\t' | b'\r' | b'\n') || (b == b'#' && self.at_word_start) {
            return Some(None);
        }
        if self.bytes.get(i..i + 2) == Some(b"\\\n") {
            self.line_num += 1;
            return Some(Some(i + 2));
        }
        if self.bytes.get(i..i + 3) == Some(b"\\\r\n") {
            self.line_num += 1;
            return Some(Some(i + 3));
        }
        if let Some((_, regex)) = self.scope_db.last_mut() {
            regex.rhs = RegexRhs::InPattern;
        }
        None
    }

    pub(super) fn step_regex_rhs(&mut self, i: usize) -> Option<usize> {
        let &(_, regex) = self.scope_db.last()?;
        if regex.rhs == RegexRhs::Off {
            return None;
        }
        if let Some(res) = self.step_regex_awaiting(i, regex.rhs) {
            return res;
        }
        if self.frames.len() == regex.group_base && self.is_regex_term(i) {
            self.reset_regex();
            return None;
        }
        if regex.bracket != BracketState::Outside {
            return Some(self.step_regex_bracket_byte(i));
        }
        self.step_regex_in_pattern(i, regex)
    }

    fn mark_bracket_inside(&mut self) {
        if let Some((_, regex)) = self.scope_db.last_mut() {
            regex.bracket = BracketState::Inside;
        }
    }

    fn step_regex_bracket_plain(&mut self, i: usize) -> usize {
        let next = match self.scope_db.last_mut() {
            Some((_, regex)) => regex.step_bracket(self.bytes, i),
            None => i + 1,
        };
        self.line_num += self.bytes[i..next].iter().filter(|&&b| b == b'\n').count();
        next
    }

    fn step_regex_bracket_byte(&mut self, i: usize) -> usize {
        match self.bytes[i] {
            b'$' => {
                self.mark_bracket_inside();
                self.step_dollar(i)
            }
            b'`' => {
                self.mark_bracket_inside();
                self.scan_backtick(i, false)
            }
            b @ (b'"' | b'\'') if i < self.quote_limit => {
                self.mark_bracket_inside();
                self.open_quote(i, b)
            }
            _ => self.step_regex_bracket_plain(i),
        }
    }

    fn is_regex_term(&self, i: usize) -> bool {
        let b = self.bytes[i];
        matches!(b, b' ' | b'\t' | b'\r' | b'\n' | b';')
            || (matches!(b, b'&' | b'|') && self.bytes.get(i + 1) == Some(&b))
            || (self.at_word_start && self.bytes.get(i..i + 2) == Some(b"]]"))
    }

    fn step_regex_paren(&mut self, i: usize, b: u8, group_base: usize) -> Option<usize> {
        if b == b'(' {
            self.clear_word_prefixes();
            self.push_frame(Frame::Paren(i));
            self.cmd_pos = false;
            self.at_word_start = false;
            return Some(i + 1);
        }
        if self.frames.len() > group_base {
            self.clear_word_prefixes();
            self.pop_frame(i);
            self.at_word_start = false;
            return Some(i + 1);
        }
        self.reset_regex();
        None
    }

    fn is_extglob_open(&self, i: usize, is_glob: bool) -> bool {
        !is_glob || (i > 0 && matches!(self.bytes[i - 1], b'?' | b'*' | b'+' | b'@' | b'!'))
    }

    fn is_regex_delegate(&self, i: usize, b: u8) -> bool {
        matches!(b, b'$' | b'`' | b'"' | b'\'')
            || (matches!(b, b'<' | b'>')
                && self.at_word_start
                && self.bytes.get(i + 1) == Some(&b'('))
    }

    fn step_regex_in_pattern(&mut self, i: usize, regex: RegexState) -> Option<usize> {
        let b = self.bytes[i];
        if self.is_regex_delegate(i, b) {
            return None;
        }
        if b == b')' || (b == b'(' && self.is_extglob_open(i, regex.is_glob)) {
            return self.step_regex_paren(i, b, regex.group_base);
        }
        self.step_regex_pattern_char(i, b, regex)
    }

    fn step_regex_pattern_char(&mut self, i: usize, b: u8, regex: RegexState) -> Option<usize> {
        self.at_word_start = false;
        let mode = if regex.is_glob {
            BracketMode::Glob
        } else if self.frames.len() > regex.group_base {
            BracketMode::RegexAllowSpace
        } else {
            BracketMode::RegexNoSpace
        };
        match b {
            b'[' if self.has_closing_bracket_from(i + 1, mode) => {
                if let Some((_, r)) = self.scope_db.last_mut() {
                    r.bracket = BracketState::First;
                }
                Some(i + 1)
            }
            b'\n' => {
                self.line_num += 1;
                Some(i + 1)
            }
            b'\\' => Some(self.step_quoted_escape(i)),
            _ => Some(i + 1),
        }
    }
    pub(super) fn in_active_pattern(&self) -> bool {
        matches!(
            self.cases.last(),
            Some(CaseFrame {
                frame_depth,
                phase: CasePhase::InPattern { .. }
            }) if *frame_depth == self.frames.len()
        )
    }

    pub(super) fn handle_case_word(&mut self, word: &[u8], start: usize, end: usize) {
        self.at_word_start = false;
        if self.consume_special_word(word, end) {
            return;
        }
        if self.advance_case_word(word, end) {
            self.after_time = false;
            return;
        }
        if self.cmd_pos {
            self.handle_cmd_keyword(word, start, end);
        } else {
            self.after_fn_name = false;
        }
    }

    fn consume_double_bracket_word(&mut self, word: &[u8], end: usize) -> bool {
        let depth = self.frames.len();
        let Some((open, regex)) = self.scope_db.last_mut() else {
            return false;
        };
        let Some((open_depth, db_start)) = *open else {
            return false;
        };
        if matches!(word, b"=~" | b"==" | b"=" | b"!=") {
            regex.rhs = RegexRhs::AwaitingPattern;
            regex.group_base = depth;
            regex.is_glob = word != b"=~";
        } else if word == b"]]" && depth == open_depth {
            *open = None;
            regex.reset();
            self.regions.push((db_start, end, true));
            self.cmd_pos = false;
        }
        true
    }

    fn consume_coproc_word(&mut self, word: &[u8]) -> Option<bool> {
        let opener = is_compound_opener(word);
        if self.after_coproc {
            self.after_coproc = false;
            self.after_coproc_name = !opener && !word.contains(&b'=');
            self.cmd_pos = opener;
            return Some(!opener);
        }
        if self.after_coproc_name {
            self.after_coproc_name = false;
            self.cmd_pos = opener;
            return Some(!opener);
        }
        None
    }

    fn consume_special_word(&mut self, word: &[u8], end: usize) -> bool {
        if self.consume_double_bracket_word(word, end) {
            return true;
        }
        if let Some(consumed) = self.consume_coproc_word(word) {
            return consumed;
        }
        self.consume_time_or_func_word(word)
    }

    fn consume_time_or_func_word(&mut self, word: &[u8]) -> bool {
        if self.after_time && matches!(word, b"-p" | b"--") {
            self.after_time = word == b"-p";
            return true;
        }
        if self.expect_func_name {
            self.expect_func_name = false;
            self.cmd_pos = true;
            self.after_fn_name = !word.contains(&b'=');
            return true;
        }
        false
    }

    fn handle_cmd_keyword(&mut self, word: &[u8], start: usize, end: usize) {
        self.after_fn_name = false;
        match word {
            b"[["
                if !self.in_double_bracket()
                    && (!self.in_arith()
                        || super::mask_state::skip_ws_and_cont(self.bytes, end) > end) =>
            {
                if let Some((open, _)) = self.scope_db.last_mut() {
                    *open = Some((self.frames.len(), start));
                }
                self.cmd_pos = false;
                self.after_time = false;
            }
            b"case" if !self.in_arith() || self.is_case_keyword_ahead(end) => {
                self.cases.push(CaseFrame {
                    frame_depth: self.frames.len(),
                    phase: CasePhase::ExpectWord,
                });
                self.cmd_pos = false;
                self.after_time = false;
            }
            b"function" if !self.in_arith() || self.is_case_keyword_ahead(end) => {
                self.expect_func_name = true;
                self.cmd_pos = false;
                self.after_time = false;
            }
            b"coproc" if !self.in_arith() || self.is_case_keyword_ahead(end) => {
                self.after_coproc = true;
                self.cmd_pos = true;
                self.after_time = false;
            }
            _ => {
                let is_prefix = is_prefix_keyword(word);
                self.after_time = word == b"time";
                self.cmd_pos = is_prefix;
                self.after_fn_name = !is_prefix && !word.contains(&b'=');
            }
        }
    }

    fn advance_case_word(&mut self, word: &[u8], end: usize) -> bool {
        let depth = self.frames.len();
        let Some(phase) = self
            .cases
            .last()
            .filter(|c| c.frame_depth == depth)
            .map(|c| c.phase)
        else {
            return false;
        };
        match phase {
            CasePhase::ExpectWord => {
                self.set_case_phase(CasePhase::ExpectIn);
                self.cmd_pos = false;
                true
            }
            CasePhase::ExpectIn if word == b"in" => {
                if self.in_arith() && is_in_arith_case_abort(self.bytes, end) {
                    self.cases.pop();
                    return false;
                }
                self.set_case_phase(CasePhase::InPattern {
                    pat_parens: 0,
                    at_pat_start: true,
                    bracket: BracketState::Outside,
                });
                self.cmd_pos = false;
                true
            }
            CasePhase::ExpectIn => {
                self.cases.pop();
                false
            }
            CasePhase::InPattern {
                pat_parens,
                at_pat_start,
                ..
            } => {
                self.advance_pattern_word(word, pat_parens, at_pat_start);
                true
            }
            CasePhase::InBody if self.cmd_pos && word == b"esac" => {
                self.cases.pop();
                self.cmd_pos = false;
                true
            }
            _ => false,
        }
    }

    fn advance_pattern_word(&mut self, word: &[u8], pat_parens: usize, at_pat_start: bool) {
        if word == b"esac" && at_pat_start && pat_parens == 0 {
            self.cases.pop();
            self.cmd_pos = false;
        } else {
            self.set_case_phase(CasePhase::InPattern {
                pat_parens,
                at_pat_start: false,
                bracket: BracketState::Outside,
            });
        }
    }

    pub(super) fn set_case_phase(&mut self, phase: CasePhase) {
        if let Some(top) = self.cases.last_mut() {
            top.phase = phase;
        }
    }

    pub(super) fn step_case_semi(&mut self, i: usize) -> Option<usize> {
        let in_body = matches!(
            self.cases.last(),
            Some(CaseFrame {
                frame_depth,
                phase: CasePhase::InBody
            }) if *frame_depth == self.frames.len()
        );
        if !in_body || self.bytes[i] != b';' {
            return None;
        }
        let adv = match self.bytes.get(i..i + 3) {
            Some(b";;&") => 3,
            _ if matches!(self.bytes.get(i..i + 2), Some(b";;" | b";&")) => 2,
            _ => return None,
        };
        self.set_case_phase(CasePhase::InPattern {
            pat_parens: 0,
            at_pat_start: true,
            bracket: BracketState::Outside,
        });
        self.cmd_pos = true;
        self.at_word_start = true;
        self.clear_word_prefixes();
        Some(i + adv)
    }

    pub(super) fn abort_pending_case_on_sep(&mut self, b: u8) {
        let depth = self.frames.len();
        let Some(CaseFrame { frame_depth, phase }) = self.cases.last().copied() else {
            return;
        };
        if frame_depth != depth {
            return;
        }
        let abort = matches!(phase, CasePhase::ExpectWord)
            || (matches!(phase, CasePhase::ExpectIn) && b != b'\n')
            || (matches!(phase, CasePhase::InPattern { pat_parens: 0, .. })
                && matches!(b, b';' | b'&'));
        if abort {
            self.cases.pop();
        }
    }
}

fn is_in_arith_case_abort(bytes: &[u8], end: usize) -> bool {
    let next = super::mask_state::skip_ws_and_cont(bytes, end);
    matches!(
        bytes.get(next),
        Some(b')' | b';' | b'&' | b'=' | b',' | b'<' | b'>' | b'^' | b':' | b'%')
    ) || bytes.get(next..next + 2) == Some(b"||")
        || (matches!(bytes.get(next), Some(b'+' | b'-' | b'*' | b'/'))
            && matches!(bytes.get(next + 1), Some(b' ' | b'\t' | b'=')))
}
