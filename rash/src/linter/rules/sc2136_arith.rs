//! Single-pass unified quote + arithmetic/scope region collector for SC2136.

use std::collections::{HashMap, HashSet};

use super::{is_shell_delim, word_at};
use crate::linter::quoting::heredoc_body_lines;

#[path = "sc2136_bracket.rs"]
mod bracket_state;
#[path = "sc2136_case.rs"]
mod case_state;
#[path = "sc2136_mask.rs"]
mod mask_state;

use bracket_state::BracketState;
use case_state::RegexState;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Frame {
    Paren(usize),
    Brace { in_double: bool },
    CmdSubst(usize),
    ProcSubst { start: usize, in_arith: bool },
    DoubleQuote,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct StackFrame {
    frame: Frame,
    in_arith: bool,
    is_fn_cand: bool,
    opened_at_word_start: bool,
    saved_no_close_bracket_until: [usize; 4],
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CasePhase {
    ExpectWord,
    ExpectIn,
    InPattern {
        pat_parens: usize,
        at_pat_start: bool,
        bracket: BracketState,
    },
    InBody,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct CaseFrame {
    frame_depth: usize,
    phase: CasePhase,
}

struct ParenScanner<'a, 'b> {
    bytes: &'a [u8],
    heredocs: &'a HashSet<usize>,
    quote_limit: usize,
    quote_depth: usize,
    first_open_quote: Option<usize>,
    line_num: usize,
    frames: Vec<StackFrame>,
    cases: Vec<CaseFrame>,
    regions: Vec<(usize, usize, bool)>,
    proc_substs: Vec<(usize, usize)>,
    backticks: Vec<(Vec<u8>, Vec<usize>)>,
    cmd_pos: bool,
    at_word_start: bool,
    after_time: bool,
    expect_func_name: bool,
    after_fn_name: bool,
    after_coproc: bool,
    after_coproc_name: bool,
    scope_db: Vec<(Option<(usize, usize)>, RegexState)>,
    no_close_bracket_until: [usize; 4],
    atom_end: &'b mut HashMap<(usize, u8), (usize, usize)>,
    is_sub_scan: bool,
    sub_depth: usize,
}

fn is_mid_word_glue(bytes: &[u8], mut end: usize) -> bool {
    let mut saw_cont = false;
    while bytes.get(end) == Some(&b'\\') {
        if bytes.get(end + 1) == Some(&b'\n') {
            end += 2;
            saw_cont = true;
        } else if bytes.get(end + 1..end + 3) == Some(b"\r\n") {
            end += 3;
            saw_cont = true;
        } else {
            return true;
        }
    }
    match bytes.get(end) {
        Some(b'$' | b'`' | b'"' | b'\'') => true,
        Some(&b) if saw_cont => !is_shell_delim(b) && !matches!(b, b'<' | b'>'),
        _ => false,
    }
}

impl<'a, 'b> ParenScanner<'a, 'b> {
    pub(super) fn in_arith(&self) -> bool {
        self.frames.last().is_some_and(|f| f.in_arith)
    }

    pub(super) fn in_double_bracket(&self) -> bool {
        self.scope_db.last().is_some_and(|(d, _)| d.is_some())
    }

    pub(super) fn clear_word_prefixes(&mut self) {
        self.after_time = false;
        self.expect_func_name = false;
        self.after_fn_name = false;
        self.after_coproc = false;
        self.after_coproc_name = false;
    }

    pub(super) fn top_frame(&self) -> Option<Frame> {
        self.frames.last().map(|f| f.frame)
    }

    pub(super) fn push_frame(&mut self, frame: Frame) {
        let saved_no_close_bracket_until = self.no_close_bracket_until;
        if matches!(
            frame,
            Frame::CmdSubst(_) | Frame::ProcSubst { .. } | Frame::Brace { .. } | Frame::DoubleQuote
        ) {
            self.no_close_bracket_until = [0; 4];
        }
        let in_arith = match frame {
            Frame::Paren(i) => self.paren_opens_arith(i),
            Frame::Brace { .. } | Frame::DoubleQuote => self.in_arith(),
            Frame::CmdSubst(_) => {
                self.scope_db.push((None, RegexState::default()));
                false
            }
            Frame::ProcSubst { in_arith, .. } => {
                self.scope_db.push((None, RegexState::default()));
                in_arith
            }
        };
        let is_fn_cand =
            matches!(frame, Frame::Paren(_)) && self.after_fn_name && !self.in_double_bracket();
        let opened_at_word_start = self.at_word_start;
        self.after_fn_name = false;
        if matches!(frame, Frame::DoubleQuote) {
            self.quote_depth += 1;
        }
        self.frames.push(StackFrame {
            frame,
            in_arith,
            is_fn_cand,
            opened_at_word_start,
            saved_no_close_bracket_until,
        });
    }

    pub(super) fn pop_frame(&mut self, close_pos: usize) -> Option<Frame> {
        let popped = self.frames.pop()?;
        if matches!(
            popped.frame,
            Frame::CmdSubst(_) | Frame::ProcSubst { .. } | Frame::Brace { .. } | Frame::DoubleQuote
        ) {
            self.no_close_bracket_until = popped.saved_no_close_bracket_until;
        }
        if matches!(popped.frame, Frame::CmdSubst(_) | Frame::ProcSubst { .. })
            && self.scope_db.len() > 1
        {
            if let Some((Some((_, db_start)), _)) = self.scope_db.pop() {
                self.regions.push((db_start, close_pos, true));
            }
        }
        if matches!(popped.frame, Frame::DoubleQuote) {
            self.quote_depth = self.quote_depth.saturating_sub(1);
            if self.quote_depth == 0 {
                self.first_open_quote = None;
            }
        }
        let depth = self.frames.len();
        while self.cases.last().is_some_and(|c| c.frame_depth > depth) {
            self.cases.pop();
        }
        let unwound = self.scope_db.last_mut().and_then(|(open, regex)| {
            let (d, db_start) = (*open)?;
            (d > depth).then(|| {
                *open = None;
                regex.reset();
                db_start
            })
        });
        if let Some(db_start) = unwound {
            self.regions.push((db_start, close_pos, true));
        }
        Some(popped.frame)
    }

    pub(super) fn mark_word_token(&mut self) {
        self.cmd_pos = false;
        self.at_word_start = false;
        self.clear_word_prefixes();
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

    fn handle_open_paren(&mut self, i: usize) {
        let keep_fn_name = self.after_fn_name;
        self.clear_word_prefixes();
        let depth = self.frames.len();
        if let Some(top) = self.cases.last_mut().filter(|c| c.frame_depth == depth) {
            if let CasePhase::InPattern {
                pat_parens,
                at_pat_start,
                ..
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
        self.after_fn_name = keep_fn_name;
        self.push_frame(Frame::Paren(i));
        self.cmd_pos = true;
        self.at_word_start = true;
    }

    fn handle_close_paren(&mut self, i: usize) {
        self.clear_word_prefixes();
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

    fn close_arith_paren(&mut self, open: usize, i: usize, popped_in_arith: bool) {
        let matches_outer = (open > 0 && self.top_frame() == Some(Frame::Paren(open - 1)))
            || (open > 1 && self.top_frame() == Some(Frame::CmdSubst(open - 2)));
        if popped_in_arith && matches_outer && self.bytes.get(i + 1) == Some(&b')') {
            self.regions.push((open + 1, i + 2, true));
        }
    }

    fn pop_paren_or_subst(&mut self, i: usize) {
        match self.top_frame() {
            Some(Frame::Paren(open)) => {
                let (popped_in_arith, is_fn_cand, opened_at_word_start) =
                    self.frames.last().map_or((false, false, false), |f| {
                        (f.in_arith, f.is_fn_cand, f.opened_at_word_start)
                    });
                self.pop_frame(i);
                self.close_arith_paren(open, i, popped_in_arith);
                let empty_fn_parens = is_fn_cand
                    && self.bytes[open + 1..i]
                        .iter()
                        .all(|b| matches!(b, b' ' | b'\t'));
                self.cmd_pos = empty_fn_parens;
                self.at_word_start =
                    empty_fn_parens || opened_at_word_start || self.in_double_bracket();
            }
            Some(Frame::CmdSubst(start)) => {
                self.pop_frame(i);
                self.regions.push((start, i + 1, false));
                self.mark_word_token();
            }
            Some(Frame::ProcSubst { start, in_arith }) => {
                self.pop_frame(i);
                if !in_arith {
                    self.regions.push((start, i + 1, false));
                }
                self.proc_substs.push((start, i + 1));
                self.mark_word_token();
            }
            _ => {}
        }
    }

    fn step_sep(&mut self, b: u8) {
        self.at_word_start = true;
        self.clear_word_prefixes();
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

    fn step_ws(&mut self) {
        self.at_word_start = true;
    }

    fn step_code(&mut self, i: usize) -> usize {
        if let Some(next) = self.step_regex_rhs(i) {
            return next;
        }
        if let Some(next) = self.step_case_pattern_bracket(i) {
            return next;
        }
        if let Some(next) = self.step_case_semi(i) {
            return next;
        }
        match self.bytes[i] {
            b'\\' => self.step_backslash(i),
            b'#' if self.at_word_start && !self.in_case_extglob() => self.step_comment(i),
            b @ (b'"' | b'\'') => self.open_quote(i, b),
            b'$' => self.step_dollar(i),
            b'<' | b'>' => self.step_redir(i),
            b'`' => self.scan_backtick(i, false),
            b'(' => {
                self.handle_open_paren(i);
                i + 1
            }
            b')' => {
                self.handle_close_paren(i);
                i + 1
            }
            b'\n' => {
                self.step_sep(b'\n');
                self.line_num += 1;
                i + 1
            }
            b @ (b';' | b'|' | b'&') => {
                self.step_sep(b);
                i + 1
            }
            b' ' | b'\t' | b'\r' => {
                self.step_ws();
                i + 1
            }
            _ => self.step_word(i),
        }
    }

    fn step_word(&mut self, i: usize) -> usize {
        if !self.at_word_start {
            return i + 1;
        }
        let Some((word, end)) = word_at(self.bytes, i) else {
            return i + 1;
        };
        if let Some(next) = self.split_pattern_bracket(word, i) {
            return next;
        }
        if is_mid_word_glue(self.bytes, end) {
            self.mark_word_token();
        } else {
            self.handle_case_word(word, i, end);
        }
        end
    }
    pub(super) fn try_cached_atom(&mut self, i: usize, tag: u8) -> Option<usize> {
        let &(end, nl) = self.atom_end.get(&(i, tag))?;
        self.line_num += nl;
        Some(end)
    }

    pub(super) fn scan_sub_frame(
        &mut self,
        open_pos: usize,
        body_start: usize,
        start_line_num: usize,
        frame: Frame,
        tag: u8,
    ) -> (usize, usize) {
        if let Some(&hit) = self.atom_end.get(&(open_pos, tag)) {
            return hit;
        }
        if self.sub_depth >= 128 {
            self.atom_end.insert((open_pos, tag), (self.bytes.len(), 0));
            return (self.bytes.len(), 0);
        }
        let mut sub = ParenScanner::new(
            self.bytes,
            self.heredocs,
            self.quote_limit,
            start_line_num,
            &mut *self.atom_end,
            true,
            self.sub_depth + 1,
        );
        sub.push_frame(frame);
        let mut i = body_start;
        while i < sub.bytes.len() && !sub.frames.is_empty() {
            if sub.heredocs.contains(&sub.line_num) {
                i = sub.skip_heredoc_line(i);
                continue;
            }
            i = match sub.top_frame() {
                Some(Frame::DoubleQuote) => sub.step_double_quote(i),
                Some(Frame::Brace { in_double }) => sub.step_brace(i, in_double),
                _ => sub.step_code(i),
            };
        }
        let nl = sub.line_num.saturating_sub(start_line_num);
        sub.atom_end.insert((open_pos, tag), (i, nl));
        (i, nl)
    }

    fn new(
        bytes: &'a [u8],
        heredocs: &'a HashSet<usize>,
        quote_limit: usize,
        line_num: usize,
        atom_end: &'b mut HashMap<(usize, u8), (usize, usize)>,
        is_sub_scan: bool,
        sub_depth: usize,
    ) -> Self {
        Self {
            bytes,
            heredocs,
            quote_limit,
            quote_depth: 0,
            first_open_quote: None,
            line_num,
            frames: Vec::new(),
            cases: Vec::new(),
            regions: Vec::new(),
            proc_substs: Vec::new(),
            backticks: Vec::new(),
            cmd_pos: true,
            at_word_start: true,
            after_time: false,
            expect_func_name: false,
            after_fn_name: false,
            after_coproc: false,
            after_coproc_name: false,
            scope_db: vec![(None, RegexState::default())],
            no_close_bracket_until: [0; 4],
            atom_end,
            is_sub_scan,
            sub_depth,
        }
    }
}

pub(super) struct ScanRegions {
    pub(super) skip_regions: Vec<(usize, usize, bool)>,
    pub(super) proc_substs: Vec<(usize, usize)>,
    pub(super) backticks: Vec<(Vec<u8>, Vec<usize>)>,
}

fn run_scan(
    bytes: &[u8],
    heredocs: &HashSet<usize>,
    quote_limit: usize,
) -> (ScanRegions, Option<usize>) {
    let mut atom_end = HashMap::new();
    let mut scanner = ParenScanner::new(bytes, heredocs, quote_limit, 1, &mut atom_end, false, 0);
    let mut i = 0;
    while i < scanner.bytes.len() {
        if scanner.heredocs.contains(&scanner.line_num) {
            i = scanner.skip_heredoc_line(i);
            continue;
        }
        i = match scanner.top_frame() {
            Some(Frame::DoubleQuote) => scanner.step_double_quote(i),
            Some(Frame::Brace { in_double }) => scanner.step_brace(i, in_double),
            _ => scanner.step_code(i),
        };
    }
    for (open, _) in scanner.scope_db {
        if let Some((_, db_start)) = open {
            scanner.regions.push((db_start, bytes.len(), true));
        }
    }
    (
        ScanRegions {
            skip_regions: scanner.regions,
            proc_substs: scanner.proc_substs,
            backticks: scanner.backticks,
        },
        scanner.first_open_quote,
    )
}

pub(super) fn collect_skip_regions(source: &str) -> ScanRegions {
    let bytes = source.as_bytes();
    let heredocs = heredoc_body_lines(source);
    let (regions, unclosed) = run_scan(bytes, &heredocs, bytes.len());
    if let Some(limit) = unclosed {
        return run_scan(bytes, &heredocs, limit).0;
    }
    regions
}
