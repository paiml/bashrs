// SC2136: Unexpected 'do' in 'if' statement
//
// The 'do' keyword is for loops (for, while, until, select), not 'if' statements.
// 'if' and 'elif' statements use 'then', not 'do'.

use std::cmp::Reverse;
use std::collections::HashMap;

use crate::linter::quoting::{heredoc_body_lines, mask_literals};
use crate::linter::shell_words::{Script, ScriptCommand, ShellWord, WordRole};
use crate::linter::{Diagnostic, LintResult, Severity, Span};

#[path = "sc2136_arith.rs"]
mod arith;

pub(super) fn is_shell_delim(b: u8) -> bool {
    matches!(
        b,
        b' ' | b'\t' | b'\r' | b'\n' | b';' | b'|' | b'&' | b'(' | b')'
    )
}

pub(super) fn is_prefix_keyword(word: &[u8]) -> bool {
    matches!(
        word,
        b"if" | b"then" | b"elif" | b"else" | b"while" | b"until" | b"do" | b"!" | b"{" | b"time"
    )
}

pub(super) fn word_at(bytes: &[u8], i: usize) -> Option<(&[u8], usize)> {
    let mut end = i;
    while end < bytes.len()
        && !is_shell_delim(bytes[end])
        && !matches!(bytes[end], b'$' | b'\\' | b'`' | b'<' | b'>')
    {
        end += 1;
    }
    (end > i).then_some((&bytes[i..end], end))
}

pub(super) fn is_compound_opener(word: &[u8]) -> bool {
    matches!(
        word,
        b"{" | b"if" | b"while" | b"until" | b"for" | b"select" | b"case" | b"[["
    )
}

pub(super) fn skip_comment(bytes: &[u8], start: usize, in_backtick: bool) -> usize {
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Clause {
    IfCond(usize),
    ElifCond(usize),
    IfBody,
    LoopCond,
    LoopBody,
}

#[derive(Default)]
struct ScopeState {
    clauses: Vec<Clause>,
    double_bracket_depth: Option<usize>,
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

fn in_arith_span(cmd_start: usize, intervals: &[(usize, usize)]) -> bool {
    let idx = intervals.partition_point(|&(open, _)| open <= cmd_start);
    idx > 0 && cmd_start < intervals[idx - 1].1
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
        if depth < open_depth {
            state.double_bracket_depth = None;
        } else {
            if word.raw == "]]" && depth == open_depth {
                state.double_bracket_depth = None;
            }
            return;
        }
    }
    if word.role == WordRole::Reserved {
        let offset = word.col.saturating_sub(1);
        handle_reserved(&word.raw, offset, depth, state, script, result);
    }
}

fn process_command(
    cmd: &ScriptCommand,
    state: &mut ScopeState,
    arith_intervals: &[(usize, usize)],
    script: &Script<'_>,
    result: &mut LintResult,
) {
    let depth = cmd.blocks.len();
    if state.double_bracket_depth.is_some_and(|open| depth < open) {
        state.double_bracket_depth = None;
    }
    if state.double_bracket_depth.is_none() && in_arith_span(cmd.start(), arith_intervals) {
        return;
    }
    for word in cmd.words() {
        process_word(word, depth, state, script, result);
    }
}

fn flush_proc_segments(
    target: usize,
    cursor: &mut usize,
    active: &mut Vec<(usize, usize)>,
    out: &mut Vec<(usize, usize, usize)>,
) {
    while let Some(&(end, id)) = active.last() {
        if end > target {
            break;
        }
        if end > *cursor {
            out.push((*cursor, end, id));
        }
        *cursor = (*cursor).max(end);
        active.pop();
    }
    if let Some(&(_, id)) = active.last() {
        if target > *cursor {
            out.push((*cursor, target, id));
        }
    }
    *cursor = (*cursor).max(target);
}

fn build_proc_segments(proc_substs: &[(usize, usize)]) -> Vec<(usize, usize, usize)> {
    let mut indexed: Vec<(usize, usize, usize)> = proc_substs
        .iter()
        .enumerate()
        .map(|(id, &(s, e))| (s + 1, e, id))
        .collect();
    indexed.sort_by_key(|&(start, end, _)| (start, Reverse(end)));
    let mut active: Vec<(usize, usize)> = Vec::new();
    let mut out = Vec::new();
    let mut cursor = 0usize;
    for (start, end, id) in indexed {
        flush_proc_segments(start, &mut cursor, &mut active, &mut out);
        active.push((end, id));
    }
    flush_proc_segments(usize::MAX, &mut cursor, &mut active, &mut out);
    out
}

fn proc_subst_scope(cmd_start: usize, segments: &[(usize, usize, usize)]) -> Option<usize> {
    let idx = segments.partition_point(|&(start, _, _)| start <= cmd_start);
    (idx > 0 && cmd_start < segments[idx - 1].1).then(|| segments[idx - 1].2)
}

pub fn check(source: &str) -> LintResult {
    let script = Script::new(source);
    let masked = masked_bytes(source);
    let scanned = arith::collect_arith_regions(&masked);
    let arith_intervals = build_arith_intervals(scanned.arith_regions);
    let proc_segments = build_proc_segments(&scanned.proc_substs);
    let mut scopes: HashMap<(Option<usize>, Option<usize>), ScopeState> = HashMap::new();
    let mut result = LintResult::new();

    for cmd in script.code() {
        let key = (cmd.parent, proc_subst_scope(cmd.start(), &proc_segments));
        let state = scopes.entry(key).or_default();
        process_command(cmd, state, &arith_intervals, &script, &mut result);
    }

    result
}

#[cfg(test)]
#[path = "sc2136_tests.rs"]
mod tests;
