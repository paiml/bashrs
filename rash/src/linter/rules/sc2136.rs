// SC2136: Unexpected 'do' in 'if' statement
//
// The 'do' keyword is for loops (for, while, until, select), not 'if' statements.
// 'if' and 'elif' statements use 'then', not 'do'.

use std::collections::HashMap;

use crate::linter::shell_words::{Script, ScriptCommand, ShellWord, WordRole};
use crate::linter::{Diagnostic, LintResult, Severity, Span};

#[path = "sc2136_arith.rs"]
mod arith;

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
    arith_intervals: &[(usize, usize)],
    script: &Script<'_>,
    result: &mut LintResult,
) {
    if state.double_bracket_depth.is_none() && arith::in_arith_span(cmd.start(), arith_intervals) {
        return;
    }
    let depth = cmd.blocks.len();
    for word in cmd.words() {
        process_word(word, depth, state, script, result);
    }
}

pub fn check(source: &str) -> LintResult {
    let script = Script::new(source);
    let arith_intervals = arith::find_arith_intervals(source);
    let mut scopes: HashMap<Option<usize>, ScopeState> = HashMap::new();
    let mut result = LintResult::new();

    for cmd in script.code() {
        let state = scopes.entry(cmd.parent).or_default();
        process_command(cmd, state, &arith_intervals, &script, &mut result);
    }

    result
}

#[cfg(test)]
#[path = "sc2136_tests.rs"]
mod tests;
