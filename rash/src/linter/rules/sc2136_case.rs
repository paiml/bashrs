//! `case` / `in` / `esac` state transitions for the SC2136 arithmetic scanner.

use super::{CaseFrame, CasePhase, ParenScanner};
use crate::linter::rules::sc2136::is_prefix_keyword;

impl<'a> ParenScanner<'a> {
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
        }
    }

    fn consume_special_word(&mut self, word: &[u8]) -> bool {
        if self.in_double_bracket() {
            if word == b"]]" {
                self.double_bracket_depth = None;
                self.cmd_pos = false;
            }
            return true;
        }
        if self.in_arith() {
            return true;
        }
        if self.after_time && matches!(word, b"-p" | b"--") {
            self.after_time = word == b"-p";
            return true;
        }
        if self.expect_func_name {
            self.expect_func_name = false;
            self.cmd_pos = true;
            return true;
        }
        false
    }

    fn handle_cmd_keyword(&mut self, word: &[u8]) {
        match word {
            b"[[" if self.double_bracket_depth.is_none() => {
                self.double_bracket_depth = Some(self.frames.len());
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
            b"function" | b"coproc" => {
                self.expect_func_name = true;
                self.cmd_pos = false;
                self.after_time = false;
            }
            _ => {
                self.after_time = word == b"time";
                self.cmd_pos = is_prefix_keyword(word);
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
        self.after_time = false;
        self.expect_func_name = false;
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
