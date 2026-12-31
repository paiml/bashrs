// SC2136: Unexpected 'do' in 'if' statement
//
// The 'do' keyword is for loops (for, while, until, select), not 'if' statements.
// 'if' and 'elif' statements use 'then', not 'do'.

use std::collections::HashMap;

use crate::linter::quoting::{heredoc_body_lines, mask_literals};
use crate::linter::shell_words::{Script, ScriptCommand, ShellWord, WordRole};
use crate::linter::{Diagnostic, LintResult, Severity, Span};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Clause {
    IfCond(usize),
    ElifCond(usize),
    IfBody,
    LoopCond,
    LoopBody,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Frame {
    Paren(usize),
    Brace,
    CmdSubst,
    Backtick,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CasePhase {
    ExpectIn,
    InPattern,
    InBody,
}

#[derive(Default)]
struct ScopeState {
    clauses: Vec<Clause>,
    double_bracket_depth: Option<usize>,
}

struct ParenScanner<'a> {
    bytes: &'a [u8],
    frames: Vec<Frame>,
    cases: Vec<CasePhase>,
    spans: Vec<(usize, usize)>,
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

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn word_at(bytes: &[u8], i: usize) -> Option<(&[u8], usize)> {
    if i > 0 && is_word_byte(bytes[i - 1]) {
        return None;
    }
    let mut end = i;
    while end < bytes.len() && is_word_byte(bytes[end]) {
        end += 1;
    }
    (end > i).then_some((&bytes[i..end], end))
}

impl<'a> ParenScanner<'a> {
    fn toggle_backtick(&mut self) {
        if self.frames.last() == Some(&Frame::Backtick) {
            self.frames.pop();
        } else {
            self.frames.push(Frame::Backtick);
        }
    }

    fn step_dollar(&mut self, i: usize) -> usize {
        match self.bytes.get(i + 1) {
            Some(b'{') => {
                self.frames.push(Frame::Brace);
                i + 2
            }
            Some(b'(') => {
                self.frames.push(Frame::CmdSubst);
                i + 2
            }
            _ => i + 1,
        }
    }

    fn step_brace(&mut self, i: usize) -> usize {
        match self.bytes[i] {
            b'\\' => (i + 2).min(self.bytes.len()),
            b'{' => {
                self.frames.push(Frame::Brace);
                i + 1
            }
            b'}' => {
                self.frames.pop();
                i + 1
            }
            b'$' if self.bytes.get(i + 1) == Some(&b'(') => {
                self.frames.push(Frame::CmdSubst);
                i + 2
            }
            b'`' => {
                self.toggle_backtick();
                i + 1
            }
            _ => i + 1,
        }
    }

    fn handle_case_word(&mut self, word: &[u8]) {
        match word {
            b"case" if self.cases.last() != Some(&CasePhase::InPattern) => {
                self.cases.push(CasePhase::ExpectIn);
            }
            b"in" if self.cases.last() == Some(&CasePhase::ExpectIn) => {
                if let Some(top) = self.cases.last_mut() {
                    *top = CasePhase::InPattern;
                }
            }
            b"esac" => {
                self.cases.pop();
            }
            _ => {}
        }
    }

    fn handle_close_paren(&mut self, i: usize) {
        if self.cases.last() == Some(&CasePhase::InPattern) {
            if let Some(top) = self.cases.last_mut() {
                *top = CasePhase::InBody;
            }
            return;
        }
        match self.frames.last().copied() {
            Some(Frame::Paren(open)) => {
                self.frames.pop();
                if open > 0
                    && self.frames.last() == Some(&Frame::Paren(open - 1))
                    && self.bytes.get(i + 1) == Some(&b')')
                {
                    self.spans.push((open - 1, i + 2));
                }
            }
            Some(Frame::CmdSubst) => {
                self.frames.pop();
            }
            _ => {}
        }
    }

    fn step_case_semi(&mut self, i: usize) -> Option<usize> {
        if self.cases.last() != Some(&CasePhase::InBody) || self.bytes[i] != b';' {
            return None;
        }
        let adv = match self.bytes.get(i..i + 3) {
            Some(b";;&") => 3,
            _ if matches!(self.bytes.get(i..i + 2), Some(b";;" | b";&")) => 2,
            _ => return None,
        };
        if let Some(top) = self.cases.last_mut() {
            *top = CasePhase::InPattern;
        }
        Some(i + adv)
    }

    fn step_code(&mut self, i: usize) -> usize {
        if let Some(next) = self.step_case_semi(i) {
            return next;
        }
        match self.bytes[i] {
            b'\\' => (i + 2).min(self.bytes.len()),
            b'$' => self.step_dollar(i),
            b'`' => {
                self.toggle_backtick();
                i + 1
            }
            b'(' if self.cases.last() != Some(&CasePhase::InPattern) => {
                self.frames.push(Frame::Paren(i));
                i + 1
            }
            b')' => {
                self.handle_close_paren(i);
                i + 1
            }
            b if is_word_byte(b) => self.step_word(i),
            _ => i + 1,
        }
    }

    fn step_word(&mut self, i: usize) -> usize {
        if let Some((word, end)) = word_at(self.bytes, i) {
            self.handle_case_word(word);
            return end;
        }
        i + 1
    }
}

fn find_double_paren_spans(source: &str) -> Vec<(usize, usize)> {
    let bytes = masked_bytes(source);
    let mut scanner = ParenScanner {
        bytes: &bytes,
        frames: Vec::new(),
        cases: Vec::new(),
        spans: Vec::new(),
    };
    let mut i = 0;
    while i < scanner.bytes.len() {
        i = if scanner.frames.last() == Some(&Frame::Brace) {
            scanner.step_brace(i)
        } else {
            scanner.step_code(i)
        };
    }
    scanner.spans
}

fn in_arith_span(cmd_start: usize, arith_spans: &[(usize, usize)]) -> bool {
    arith_spans
        .iter()
        .any(|&(open, close)| cmd_start > open && cmd_start < close)
}

fn emit_wrong_do(
    is_elif: bool,
    open_off: usize,
    do_end_off: usize,
    script: &Script<'_>,
    result: &mut LintResult,
) {
    let message = if is_elif {
        "'elif' uses 'then', not 'do'. Change 'do' to 'then'"
    } else {
        "'if' statements use 'then', not 'do'. Change 'do' to 'then'"
    };
    let (start_line, start_col) = script.position(open_off);
    let (end_line, end_col) = script.position(do_end_off);
    result.add(Diagnostic::new(
        "SC2136",
        Severity::Error,
        message.to_string(),
        Span::new(start_line, start_col, end_line, end_col),
    ));
}

fn handle_elif(offset: usize, state: &mut ScopeState) {
    match state.clauses.last_mut() {
        Some(top @ (Clause::IfBody | Clause::IfCond(_) | Clause::ElifCond(_))) => {
            *top = Clause::ElifCond(offset);
        }
        _ => state.clauses.push(Clause::ElifCond(offset)),
    }
}

fn handle_do(
    do_end_off: usize,
    state: &mut ScopeState,
    script: &Script<'_>,
    result: &mut LintResult,
) {
    let Some(top) = state.clauses.last_mut() else {
        return;
    };
    match *top {
        Clause::LoopCond => *top = Clause::LoopBody,
        Clause::IfCond(open_off) => {
            *top = Clause::IfBody;
            emit_wrong_do(false, open_off, do_end_off, script, result);
        }
        Clause::ElifCond(open_off) => {
            *top = Clause::IfBody;
            emit_wrong_do(true, open_off, do_end_off, script, result);
        }
        Clause::IfBody | Clause::LoopBody => {}
    }
}

fn handle_reserved(
    raw: &str,
    offset: usize,
    block_depth: usize,
    state: &mut ScopeState,
    script: &Script<'_>,
    result: &mut LintResult,
) {
    match raw {
        "[[" if state.double_bracket_depth.is_none() => {
            state.double_bracket_depth = Some(block_depth);
        }
        "if" => state.clauses.push(Clause::IfCond(offset)),
        "elif" => handle_elif(offset, state),
        "for" | "while" | "until" | "select" => state.clauses.push(Clause::LoopCond),
        "then" | "else" => {
            if let Some(top @ (Clause::IfCond(_) | Clause::ElifCond(_))) = state.clauses.last_mut()
            {
                *top = Clause::IfBody;
            }
        }
        "fi" => {
            if matches!(
                state.clauses.last(),
                Some(Clause::IfBody | Clause::IfCond(_) | Clause::ElifCond(_))
            ) {
                state.clauses.pop();
            }
        }
        "done" => {
            if matches!(
                state.clauses.last(),
                Some(Clause::LoopBody | Clause::LoopCond)
            ) {
                state.clauses.pop();
            }
        }
        "do" => handle_do(offset + raw.len(), state, script, result),
        _ => {}
    }
}

fn process_word(
    word: &ShellWord,
    depth: usize,
    state: &mut ScopeState,
    script: &Script<'_>,
    result: &mut LintResult,
) {
    if let Some(open_depth) = state.double_bracket_depth {
        if word.raw == "]]" && depth == open_depth {
            state.double_bracket_depth = None;
        }
        return;
    }
    if word.role == WordRole::Reserved {
        let offset = word.col.saturating_sub(1);
        handle_reserved(&word.raw, offset, depth, state, script, result);
    }
}

fn process_command(
    cmd: &ScriptCommand,
    state: &mut ScopeState,
    arith_spans: &[(usize, usize)],
    script: &Script<'_>,
    result: &mut LintResult,
) {
    if state.double_bracket_depth.is_none() && in_arith_span(cmd.start(), arith_spans) {
        return;
    }
    let depth = cmd.blocks.len();
    for word in cmd.words() {
        process_word(word, depth, state, script, result);
    }
}

pub fn check(source: &str) -> LintResult {
    let script = Script::new(source);
    let arith_spans = find_double_paren_spans(source);
    let mut scopes: HashMap<Option<usize>, ScopeState> = HashMap::new();
    let mut result = LintResult::new();

    for cmd in script.code() {
        let state = scopes.entry(cmd.parent).or_default();
        process_command(cmd, state, &arith_spans, &script, &mut result);
    }

    result
}

#[cfg(test)]
#[path = "sc2136_tests.rs"]
mod tests;
