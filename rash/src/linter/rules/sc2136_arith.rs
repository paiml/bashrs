//! Single-pass arithmetic `(( ... ))` region collector for SC2136.

#[derive(Clone, Copy, PartialEq, Eq)]
enum Frame {
    Paren(usize),
    Brace,
    CmdSubst(usize),
    ProcSubst,
    Backtick(usize),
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
    frames: Vec<Frame>,
    cases: Vec<CaseFrame>,
    regions: Vec<(usize, usize, bool)>,
    cmd_pos: bool,
    at_word_start: bool,
    after_time: bool,
}

fn is_shell_delim(b: u8) -> bool {
    matches!(
        b,
        b' ' | b'\t' | b'\r' | b'\n' | b';' | b'|' | b'&' | b'(' | b')'
    )
}

fn is_prefix_keyword(word: &[u8]) -> bool {
    matches!(
        word,
        b"if"
            | b"then"
            | b"elif"
            | b"else"
            | b"while"
            | b"until"
            | b"do"
            | b"!"
            | b"{"
            | b"time"
            | b"coproc"
    )
}

fn is_word_stop(b: u8) -> bool {
    is_shell_delim(b) || matches!(b, b'$' | b'\\' | b'`' | b'<' | b'>')
}

fn word_at(bytes: &[u8], i: usize) -> Option<(&[u8], usize)> {
    let mut end = i;
    while end < bytes.len() && !is_word_stop(bytes[end]) {
        end += 1;
    }
    (end > i).then_some((&bytes[i..end], end))
}

fn skip_comment(bytes: &[u8], start: usize, in_backtick: bool) -> usize {
    if !in_backtick {
        return bytes[start..]
            .iter()
            .position(|&b| b == b'\n')
            .map_or(bytes.len(), |off| start + off);
    }
    let mut i = start + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i = (i + 2).min(bytes.len()),
            b'\n' | b'`' => return i,
            _ => i += 1,
        }
    }
    bytes.len()
}

impl<'a> ParenScanner<'a> {
    fn in_active_pattern(&self) -> bool {
        matches!(
            self.cases.last(),
            Some(CaseFrame {
                frame_depth,
                phase: CasePhase::InPattern { .. }
            }) if *frame_depth == self.frames.len()
        )
    }

    fn in_backtick(&self) -> bool {
        self.frames.iter().any(|f| matches!(f, Frame::Backtick(_)))
    }

    fn pop_frame(&mut self) -> Option<Frame> {
        let popped = self.frames.pop();
        while self
            .cases
            .last()
            .is_some_and(|c| c.frame_depth > self.frames.len())
        {
            self.cases.pop();
        }
        popped
    }

    fn mark_word_token(&mut self) {
        self.cmd_pos = false;
        self.at_word_start = false;
        self.after_time = false;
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
        if let Some(Frame::Backtick(start)) = self.frames.last().copied() {
            self.pop_frame();
            self.regions.push((start, i + 1, false));
            self.mark_word_token();
        } else {
            self.frames.push(Frame::Backtick(i));
            self.cmd_pos = true;
            self.at_word_start = true;
            self.after_time = false;
        }
    }

    fn step_dollar(&mut self, i: usize) -> usize {
        match self.bytes.get(i + 1) {
            Some(b'{') => {
                self.frames.push(Frame::Brace);
                self.after_time = false;
                i + 2
            }
            Some(b'(') => {
                self.frames.push(Frame::CmdSubst(i));
                self.cmd_pos = true;
                self.at_word_start = true;
                self.after_time = false;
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

    fn consume_time_flag(&mut self, word: &[u8]) -> bool {
        if self.after_time && matches!(word, b"-p" | b"--") {
            self.after_time = word == b"-p";
            return true;
        }
        false
    }

    fn handle_case_word(&mut self, word: &[u8]) {
        self.at_word_start = false;
        if self.consume_time_flag(word) {
            return;
        }
        if self.advance_case_word(word) {
            self.after_time = false;
            return;
        }
        if self.cmd_pos && word == b"case" {
            self.cases.push(CaseFrame {
                frame_depth: self.frames.len(),
                phase: CasePhase::ExpectWord,
            });
            self.cmd_pos = false;
            self.after_time = false;
            return;
        }
        self.after_time = self.cmd_pos && word == b"time";
        self.cmd_pos = self.cmd_pos && is_prefix_keyword(word);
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

    fn set_case_phase(&mut self, phase: CasePhase) {
        if let Some(top) = self.cases.last_mut() {
            top.phase = phase;
        }
    }

    fn handle_open_paren(&mut self, i: usize) {
        self.after_time = false;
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
        self.frames.push(Frame::Paren(i));
        self.cmd_pos = true;
        self.at_word_start = true;
    }

    fn handle_close_paren(&mut self, i: usize) {
        self.after_time = false;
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
        match self.frames.last().copied() {
            Some(Frame::Paren(open)) => {
                self.pop_frame();
                if open > 0
                    && self.frames.last() == Some(&Frame::Paren(open - 1))
                    && self.bytes.get(i + 1) == Some(&b')')
                {
                    self.regions.push((open + 1, i + 2, true));
                }
                self.cmd_pos = false;
                self.at_word_start = false;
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

    fn step_case_semi(&mut self, i: usize) -> Option<usize> {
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
        Some(i + adv)
    }

    fn abort_pending_case_on_sep(&mut self, b: u8) {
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

    fn step_sep(&mut self, b: u8) {
        self.at_word_start = true;
        self.after_time = false;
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
            self.frames.push(Frame::ProcSubst);
            self.cmd_pos = true;
            self.at_word_start = true;
            return i + 2;
        }
        self.cmd_pos = false;
        self.at_word_start = true;
        self.after_time = false;
        i + 1
    }

    fn step_code(&mut self, i: usize) -> usize {
        if let Some(next) = self.step_case_semi(i) {
            return next;
        }
        match self.bytes[i] {
            b'\\' => self.step_backslash(i),
            b'#' if self.at_word_start => skip_comment(self.bytes, i, self.in_backtick()),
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
    };
    let mut i = 0;
    while i < scanner.bytes.len() {
        i = if scanner.frames.last() == Some(&Frame::Brace) {
            scanner.step_brace(i)
        } else {
            scanner.step_code(i)
        };
    }
    scanner.regions
}
