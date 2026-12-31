//! Single-pass arithmetic `(( ... ))` region collector for SC2136.

use super::{skip_comment, word_at};

#[path = "sc2136_case.rs"]
mod case_state;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Frame {
    Paren(usize),
    Brace,
    CmdSubst(usize),
    ProcSubst,
    Backtick(usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct StackFrame {
    frame: Frame,
    in_arith: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CasePhase {
    ExpectWord,
    ExpectIn,
    InPattern {
        pat_parens: usize,
        at_pat_start: bool,
    },
    InBody,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct CaseFrame {
    frame_depth: usize,
    phase: CasePhase,
}

struct ParenScanner<'a> {
    bytes: &'a [u8],
    frames: Vec<StackFrame>,
    cases: Vec<CaseFrame>,
    regions: Vec<(usize, usize, bool)>,
    cmd_pos: bool,
    at_word_start: bool,
    after_time: bool,
    expect_func_name: bool,
    double_bracket_depth: Option<usize>,
    backtick_depth: usize,
}

impl<'a> ParenScanner<'a> {
    fn in_arith(&self) -> bool {
        self.frames.last().is_some_and(|f| f.in_arith)
    }

    fn in_double_bracket(&self) -> bool {
        self.double_bracket_depth == Some(self.frames.len())
    }

    fn top_frame(&self) -> Option<Frame> {
        self.frames.last().map(|f| f.frame)
    }

    fn push_frame(&mut self, frame: Frame) {
        let in_arith = match frame {
            Frame::Paren(i) => self.paren_opens_arith(i),
            Frame::Brace => self.in_arith(),
            Frame::CmdSubst(_) | Frame::ProcSubst | Frame::Backtick(_) => false,
        };
        if matches!(frame, Frame::Backtick(_)) {
            self.backtick_depth += 1;
        }
        self.frames.push(StackFrame { frame, in_arith });
    }

    fn paren_opens_arith(&self, i: usize) -> bool {
        let Some(top) = self.frames.last() else {
            return false;
        };
        top.in_arith
            || matches!(top.frame, Frame::Paren(p) if p + 1 == i)
            || matches!(top.frame, Frame::CmdSubst(s) if s + 2 == i)
    }

    fn pop_frame(&mut self) -> Option<Frame> {
        let popped = self.frames.pop()?;
        if matches!(popped.frame, Frame::Backtick(_)) {
            self.backtick_depth = self.backtick_depth.saturating_sub(1);
        }
        let depth = self.frames.len();
        while self.cases.last().is_some_and(|c| c.frame_depth > depth) {
            self.cases.pop();
        }
        if self.double_bracket_depth.is_some_and(|d| d > depth) {
            self.double_bracket_depth = None;
        }
        Some(popped.frame)
    }

    fn mark_word_token(&mut self) {
        self.cmd_pos = false;
        self.at_word_start = false;
        self.after_time = false;
        self.expect_func_name = false;
        let depth = self.frames.len();
        let Some(top) = self.cases.last_mut().filter(|c| c.frame_depth == depth) else {
            return;
        };
        match &mut top.phase {
            CasePhase::ExpectWord => top.phase = CasePhase::ExpectIn,
            CasePhase::InPattern { at_pat_start, .. } => *at_pat_start = false,
            _ => {}
        }
    }

    fn toggle_backtick(&mut self, i: usize) {
        if let Some(Frame::Backtick(start)) = self.top_frame() {
            self.pop_frame();
            self.regions.push((start, i + 1, false));
            self.mark_word_token();
        } else {
            self.push_frame(Frame::Backtick(i));
            self.cmd_pos = true;
            self.at_word_start = true;
            self.after_time = false;
            self.expect_func_name = false;
        }
    }

    fn step_dollar(&mut self, i: usize) -> usize {
        match self.bytes.get(i + 1) {
            Some(b'{') => {
                self.push_frame(Frame::Brace);
                self.after_time = false;
                self.expect_func_name = false;
                i + 2
            }
            Some(b'(') => {
                self.push_frame(Frame::CmdSubst(i));
                self.cmd_pos = true;
                self.at_word_start = true;
                self.after_time = false;
                self.expect_func_name = false;
                i + 2
            }
            _ => {
                self.mark_word_token();
                i + 1
            }
        }
    }

    fn step_brace(&mut self, i: usize) -> usize {
        match self.bytes[i] {
            b'\\' => (i + 2).min(self.bytes.len()),
            b'}' => {
                self.pop_frame();
                self.mark_word_token();
                i + 1
            }
            b'$' => self.step_dollar(i),
            b'`' => {
                self.toggle_backtick(i);
                i + 1
            }
            _ => i + 1,
        }
    }

    fn handle_open_paren(&mut self, i: usize) {
        self.after_time = false;
        self.expect_func_name = false;
        let depth = self.frames.len();
        if let Some(top) = self.cases.last_mut().filter(|c| c.frame_depth == depth) {
            if let CasePhase::InPattern {
                pat_parens,
                at_pat_start,
            } = &mut top.phase
            {
                if *at_pat_start {
                    *at_pat_start = false;
                } else {
                    *pat_parens += 1;
                }
                self.at_word_start = true;
                return;
            }
        }
        self.push_frame(Frame::Paren(i));
        self.cmd_pos = true;
        self.at_word_start = true;
    }

    fn handle_close_paren(&mut self, i: usize) {
        self.after_time = false;
        self.expect_func_name = false;
        let depth = self.frames.len();
        if let Some(top) = self.cases.last_mut().filter(|c| c.frame_depth == depth) {
            if let CasePhase::InPattern { pat_parens, .. } = &mut top.phase {
                if *pat_parens > 0 {
                    *pat_parens -= 1;
                } else {
                    top.phase = CasePhase::InBody;
                    self.cmd_pos = true;
                    self.at_word_start = true;
                }
                return;
            }
        }
        self.pop_paren_or_subst(i);
    }

    fn pop_paren_or_subst(&mut self, i: usize) {
        match self.top_frame() {
            Some(Frame::Paren(open)) => {
                let was_arith = self.in_arith();
                self.pop_frame();
                if open > 0
                    && self.top_frame() == Some(Frame::Paren(open - 1))
                    && self.bytes.get(i + 1) == Some(&b')')
                {
                    self.regions.push((open + 1, i + 2, true));
                }
                let empty_fn_parens = !was_arith
                    && !self.in_double_bracket()
                    && self.bytes[open + 1..i]
                        .iter()
                        .all(|b| matches!(b, b' ' | b'\t'));
                self.cmd_pos = empty_fn_parens;
                self.at_word_start = empty_fn_parens;
            }
            Some(Frame::CmdSubst(start)) => {
                self.pop_frame();
                self.regions.push((start, i + 1, false));
                self.mark_word_token();
            }
            Some(Frame::ProcSubst) => {
                self.pop_frame();
                self.mark_word_token();
            }
            _ => {}
        }
    }

    fn step_sep(&mut self, b: u8) {
        self.at_word_start = true;
        self.after_time = false;
        self.expect_func_name = false;
        self.abort_pending_case_on_sep(b);
        if b == b'|' {
            let depth = self.frames.len();
            if let Some(top) = self.cases.last_mut().filter(|c| c.frame_depth == depth) {
                if let CasePhase::InPattern { at_pat_start, .. } = &mut top.phase {
                    *at_pat_start = false;
                    return;
                }
            }
        }
        if !self.in_active_pattern() {
            self.cmd_pos = true;
        }
    }

    fn step_backslash(&mut self, i: usize) -> usize {
        if self.bytes.get(i + 1) == Some(&b'\n') {
            return i + 2;
        }
        if self.bytes.get(i + 1..i + 3) == Some(b"\r\n") {
            return i + 3;
        }
        self.mark_word_token();
        (i + 2).min(self.bytes.len())
    }

    fn step_redir(&mut self, i: usize) -> usize {
        if self.bytes.get(i + 1) == Some(&b'(') {
            self.mark_word_token();
            self.push_frame(Frame::ProcSubst);
            self.cmd_pos = true;
            self.at_word_start = true;
            return i + 2;
        }
        self.cmd_pos = false;
        self.at_word_start = true;
        self.after_time = false;
        self.expect_func_name = false;
        i + 1
    }

    fn step_code(&mut self, i: usize) -> usize {
        if let Some(next) = self.step_case_semi(i) {
            return next;
        }
        match self.bytes[i] {
            b'\\' => self.step_backslash(i),
            b'#' if self.at_word_start => skip_comment(self.bytes, i, self.backtick_depth > 0),
            b'$' => self.step_dollar(i),
            b'<' | b'>' => self.step_redir(i),
            b'`' => {
                self.toggle_backtick(i);
                i + 1
            }
            b'(' => {
                self.handle_open_paren(i);
                i + 1
            }
            b')' => {
                self.handle_close_paren(i);
                i + 1
            }
            b @ (b'\n' | b';' | b'|' | b'&') => {
                self.step_sep(b);
                i + 1
            }
            b' ' | b'\t' | b'\r' => {
                self.at_word_start = true;
                i + 1
            }
            _ => self.step_word(i),
        }
    }

    fn step_word(&mut self, i: usize) -> usize {
        if !self.at_word_start {
            return i + 1;
        }
        if let Some((word, end)) = word_at(self.bytes, i) {
            if end < self.bytes.len() && matches!(self.bytes[end], b'$' | b'\\' | b'`') {
                self.mark_word_token();
            } else {
                self.handle_case_word(word);
            }
            return end;
        }
        i + 1
    }
}

pub(super) fn collect_arith_regions(bytes: &[u8]) -> Vec<(usize, usize, bool)> {
    let mut scanner = ParenScanner {
        bytes,
        frames: Vec::new(),
        cases: Vec::new(),
        regions: Vec::new(),
        cmd_pos: true,
        at_word_start: true,
        after_time: false,
        expect_func_name: false,
        double_bracket_depth: None,
        backtick_depth: 0,
    };
    let mut i = 0;
    while i < scanner.bytes.len() {
        i = if scanner.top_frame() == Some(Frame::Brace) {
            scanner.step_brace(i)
        } else {
            scanner.step_code(i)
        };
    }
    scanner.regions
}
