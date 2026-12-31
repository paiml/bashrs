//! `case` / `[[ ... =~ ... ]]` / `coproc` state transitions for the SC2136 arithmetic scanner.

use super::{CaseFrame, CasePhase, ParenScanner};
use crate::linter::rules::sc2136::{is_compound_opener, is_prefix_keyword};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum RegexRhs {
    #[default]
    Off,
    AwaitingPattern,
    InPattern,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum BracketState {
    #[default]
    Outside,
    First,
    Inside,
}

#[derive(Clone, Copy, Default)]
pub(super) struct RegexState {
    pub(super) rhs: RegexRhs,
    pub(super) bracket: BracketState,
    pub(super) posix: u8,
}

impl RegexState {
    pub(super) fn reset(&mut self) {
        self.rhs = RegexRhs::Off;
        self.bracket = BracketState::Outside;
        self.posix = 0;
    }

    fn step_posix(&mut self, bytes: &[u8], i: usize) -> usize {
        if bytes[i] == self.posix && bytes.get(i + 1) == Some(&b']') {
            self.posix = 0;
            return i + 2;
        }
        i + 1
    }

    fn step_bracket(&mut self, bytes: &[u8], i: usize) -> usize {
        if self.posix != 0 {
            return self.step_posix(bytes, i);
        }
        match bytes[i] {
            b'\\' => {
                self.bracket = BracketState::Inside;
                (i + 2).min(bytes.len())
            }
            b'[' if matches!(bytes.get(i + 1), Some(b':' | b'.' | b'=')) => {
                self.posix = bytes[i + 1];
                self.bracket = BracketState::Inside;
                i + 2
            }
            b'^' if self.bracket == BracketState::First && i > 0 && bytes[i - 1] == b'[' => i + 1,
            b']' => {
                self.bracket = if self.bracket == BracketState::First {
                    BracketState::Inside
                } else {
                    BracketState::Outside
                };
                i + 1
            }
            _ => {
                self.bracket = BracketState::Inside;
                i + 1
            }
        }
    }
}

impl<'a> ParenScanner<'a> {
    pub(super) fn step_regex_rhs(&mut self, i: usize) -> Option<usize> {
        let (_, regex) = self.scope_db.last_mut()?;
        if regex.rhs == RegexRhs::Off {
            return None;
        }
        if regex.rhs == RegexRhs::AwaitingPattern {
            if matches!(self.bytes[i], b' ' | b'\t' | b'\r' | b'\n') {
                return None;
            }
            regex.rhs = RegexRhs::InPattern;
        }
        if regex.bracket != BracketState::Outside {
            return Some(regex.step_bracket(self.bytes, i));
        }
        self.step_regex_in_pattern(i)
    }

    fn is_regex_term(&self, i: usize) -> bool {
        let b = self.bytes[i];
        matches!(b, b' ' | b'\t' | b'\r' | b'\n' | b';')
            || (matches!(b, b'&' | b'|') && self.bytes.get(i + 1) == Some(&b))
            || (self.at_word_start && self.bytes.get(i..i + 2) == Some(b"]]"))
    }

    fn step_regex_in_pattern(&mut self, i: usize) -> Option<usize> {
        if self.is_regex_term(i) {
            if let Some((_, regex)) = self.scope_db.last_mut() {
                regex.reset();
            }
            return None;
        }
        let b = self.bytes[i];
        if matches!(b, b'$' | b'`' | b'(' | b')' | b'<' | b'>') {
            return None;
        }
        self.at_word_start = false;
        match b {
            b'[' => {
                if let Some((_, regex)) = self.scope_db.last_mut() {
                    regex.bracket = BracketState::First;
                }
                Some(i + 1)
            }
            b'\\' => Some(if self.bytes.get(i + 1..i + 3) == Some(b"\r\n") {
                i + 3
            } else {
                (i + 2).min(self.bytes.len())
            }),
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

    pub(super) fn handle_case_word(&mut self, word: &[u8]) {
        self.at_word_start = false;
        if self.consume_special_word(word) {
            return;
        }
        if self.advance_case_word(word) {
            self.after_time = false;
            return;
        }
        if self.cmd_pos {
            self.handle_cmd_keyword(word);
        } else {
            self.after_fn_name = false;
        }
    }

    fn consume_double_bracket_word(&mut self, word: &[u8]) -> bool {
        let depth = self.frames.len();
        let Some((open, regex)) = self.scope_db.last_mut() else {
            return false;
        };
        let Some(open_depth) = *open else {
            return false;
        };
        if word == b"=~" {
            regex.rhs = RegexRhs::AwaitingPattern;
        } else if word == b"]]" && depth == open_depth {
            *open = None;
            regex.reset();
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

    fn consume_special_word(&mut self, word: &[u8]) -> bool {
        if self.consume_double_bracket_word(word) || self.in_arith() {
            return true;
        }
        if let Some(consumed) = self.consume_coproc_word(word) {
            return consumed;
        }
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

    fn handle_cmd_keyword(&mut self, word: &[u8]) {
        self.after_fn_name = false;
        match word {
            b"[[" if !self.in_double_bracket() => {
                if let Some((open, _)) = self.scope_db.last_mut() {
                    *open = Some(self.frames.len());
                }
                self.cmd_pos = false;
                self.after_time = false;
            }
            b"case" => {
                self.cases.push(CaseFrame {
                    frame_depth: self.frames.len(),
                    phase: CasePhase::ExpectWord,
                });
                self.cmd_pos = false;
                self.after_time = false;
            }
            b"function" => {
                self.expect_func_name = true;
                self.cmd_pos = false;
                self.after_time = false;
            }
            b"coproc" => {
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

    fn advance_case_word(&mut self, word: &[u8]) -> bool {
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
                self.set_case_phase(CasePhase::InPattern {
                    pat_parens: 0,
                    at_pat_start: true,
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
            || (matches!(phase, CasePhase::ExpectIn) && b != b'\n');
        if abort {
            self.cases.pop();
        }
    }
}
