//! Single-pass arithmetic `(( ... ))` interval finder for SC2136.

use std::cmp::Reverse;

use crate::linter::quoting::{heredoc_body_lines, mask_literals};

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
}

fn masked_bytes(source: &str) -> Vec<u8> {
    let mut bytes = mask_literals(source).into_bytes();
    let heredocs = heredoc_body_lines(source);
    if heredocs.is_empty() {
        return bytes;
    }
    let mut line_num = 1usize;
    for b in &mut bytes {
        if *b == b'\n' {
            line_num += 1;
        } else if heredocs.contains(&line_num) {
            *b = b' ';
        }
    }
    bytes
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
    if i > 0 && !is_shell_delim(bytes[i - 1]) {
        return None;
    }
    let mut end = i;
    while end < bytes.len() && !is_word_stop(bytes[end]) {
        end += 1;
    }
    (end > i).then_some((&bytes[i..end], end))
}

fn skip_comment(bytes: &[u8], start: usize) -> usize {
    bytes[start..]
        .iter()
        .position(|&b| b == b'\n')
        .map_or(bytes.len(), |off| start + off)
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
        }
    }

    fn step_dollar(&mut self, i: usize) -> usize {
        match self.bytes.get(i + 1) {
            Some(b'{') => {
                self.frames.push(Frame::Brace);
                i + 2
            }
            Some(b'(') => {
                self.frames.push(Frame::CmdSubst(i));
                self.cmd_pos = true;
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

    fn handle_case_word(&mut self, word: &[u8]) {
        let depth = self.frames.len();
        if self.cases.last().is_some_and(|c| c.frame_depth == depth) && self.advance_case_word(word)
        {
            return;
        }
        if self.cmd_pos && word == b"case" {
            self.cases.push(CaseFrame {
                frame_depth: depth,
                phase: CasePhase::ExpectWord,
            });
            self.cmd_pos = false;
            return;
        }
        if self.cmd_pos {
            self.cmd_pos = is_prefix_keyword(word);
        }
    }

    fn advance_case_word(&mut self, word: &[u8]) -> bool {
        let Some(phase) = self.cases.last().map(|c| c.phase) else {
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
        let depth = self.frames.len();
        if let Some(CaseFrame {
            frame_depth,
            phase:
                CasePhase::InPattern {
                    pat_parens,
                    at_pat_start,
                },
        }) = self.cases.last_mut()
        {
            if *frame_depth == depth {
                if *at_pat_start {
                    *at_pat_start = false;
                } else {
                    *pat_parens += 1;
                }
                return;
            }
        }
        self.frames.push(Frame::Paren(i));
        self.cmd_pos = true;
    }

    fn handle_close_paren(&mut self, i: usize) {
        let depth = self.frames.len();
        if let Some(top) = self.cases.last_mut().filter(|c| c.frame_depth == depth) {
            if let CasePhase::InPattern { pat_parens, .. } = &mut top.phase {
                if *pat_parens > 0 {
                    *pat_parens -= 1;
                } else {
                    top.phase = CasePhase::InBody;
                    self.cmd_pos = true;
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
        Some(i + adv)
    }

    fn step_sep(&mut self, b: u8) {
        if b == b'|' {
            if let Some(CaseFrame {
                frame_depth,
                phase: CasePhase::InPattern { at_pat_start, .. },
            }) = self.cases.last_mut()
            {
                if *frame_depth == self.frames.len() {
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

    fn step_code(&mut self, i: usize) -> usize {
        if let Some(next) = self.step_case_semi(i) {
            return next;
        }
        match self.bytes[i] {
            b'\\' => self.step_backslash(i),
            b'#' if i == 0 || is_shell_delim(self.bytes[i - 1]) || self.bytes[i - 1] == b'`' => {
                skip_comment(self.bytes, i)
            }
            b'$' => self.step_dollar(i),
            b'<' | b'>' if self.bytes.get(i + 1) == Some(&b'(') => {
                self.mark_word_token();
                self.frames.push(Frame::ProcSubst);
                self.cmd_pos = true;
                i + 2
            }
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
            b' ' | b'\t' | b'\r' => i + 1,
            _ => self.step_word(i),
        }
    }

    fn step_word(&mut self, i: usize) -> usize {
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

fn flush_intervals(
    target: usize,
    cursor: &mut usize,
    active: &mut Vec<(usize, bool)>,
    out: &mut Vec<(usize, usize)>,
) {
    while let Some(&(end, is_arith)) = active.last() {
        if end > target {
            break;
        }
        if is_arith && end > *cursor {
            out.push((*cursor, end));
        }
        *cursor = (*cursor).max(end);
        active.pop();
    }
    if active.last().is_some_and(|&(_, is_arith)| is_arith) && target > *cursor {
        out.push((*cursor, target));
    }
    *cursor = (*cursor).max(target);
}

fn build_arith_intervals(mut regions: Vec<(usize, usize, bool)>) -> Vec<(usize, usize)> {
    regions.sort_by_key(|&(start, end, _)| (start, Reverse(end)));
    let mut active: Vec<(usize, bool)> = Vec::new();
    let mut out = Vec::new();
    let mut cursor = 0usize;
    for (start, end, is_arith) in regions {
        flush_intervals(start, &mut cursor, &mut active, &mut out);
        active.push((end, is_arith));
    }
    flush_intervals(usize::MAX, &mut cursor, &mut active, &mut out);
    out
}

pub(super) fn find_arith_intervals(source: &str) -> Vec<(usize, usize)> {
    let bytes = masked_bytes(source);
    let mut scanner = ParenScanner {
        bytes: &bytes,
        frames: Vec::new(),
        cases: Vec::new(),
        regions: Vec::new(),
        cmd_pos: true,
    };
    let mut i = 0;
    while i < scanner.bytes.len() {
        i = if scanner.frames.last() == Some(&Frame::Brace) {
            scanner.step_brace(i)
        } else {
            scanner.step_code(i)
        };
    }
    build_arith_intervals(scanner.regions)
}

pub(super) fn in_arith_span(cmd_start: usize, intervals: &[(usize, usize)]) -> bool {
    let idx = intervals.partition_point(|&(open, _)| open <= cmd_start);
    idx > 0 && cmd_start < intervals[idx - 1].1
}
