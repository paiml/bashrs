// SC2136: Unexpected 'do' in 'if' statement
//
// The 'do' keyword is for loops (for, while, until, select), not 'if' statements.
// 'if' and 'elif' statements use 'then', not 'do'.

use std::collections::{HashMap, HashSet};

use crate::linter::shell_words::{Script, ScriptCommand, WordRole};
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
    DoubleQuote,
    Brace,
    CmdSubst,
    Backtick,
}

#[derive(Default)]
struct ScopeState {
    clauses: Vec<Clause>,
    double_bracket_depth: Option<usize>,
    arith_blocks: HashSet<u32>,
}

fn ws_semi_step(bytes: &[u8], k: usize) -> usize {
    if k >= 3 && &bytes[k - 3..k] == b"\\\r\n" {
        return 3;
    }
    if k >= 2 && &bytes[k - 2..k] == b"\\\n" {
        return 2;
    }
    usize::from(matches!(bytes[k - 1], b' ' | b'\t' | b'\r' | b'\n' | b';'))
}

fn trim_ws_semi(bytes: &[u8], mut k: usize) -> usize {
    while k > 0 {
        let step = ws_semi_step(bytes, k);
        if step == 0 {
            break;
        }
        k -= step;
    }
    k
}

fn skip_single_quote(bytes: &[u8], start: usize) -> usize {
    bytes[start..]
        .iter()
        .position(|&b| b == b'\'')
        .map_or(bytes.len(), |off| start + off + 1)
}

fn skip_ansi_quote(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i = (i + 2).min(bytes.len()),
            b'\'' => return i + 1,
            _ => i += 1,
        }
    }
    bytes.len()
}

fn is_comment_start(bytes: &[u8], i: usize) -> bool {
    i == 0
        || matches!(
            bytes[i - 1],
            b' ' | b'\t' | b'\r' | b'\n' | b';' | b'&' | b'|' | b'(' | b')'
        )
}

fn skip_comment(bytes: &[u8], start: usize) -> usize {
    bytes[start..]
        .iter()
        .position(|&b| b == b'\n')
        .map_or(bytes.len(), |off| start + off + 1)
}

fn step_dollar(bytes: &[u8], i: usize, allow_ansi: bool, frames: &mut Vec<Frame>) -> usize {
    match bytes.get(i + 1) {
        Some(b'\'') if allow_ansi => skip_ansi_quote(bytes, i + 2),
        Some(b'{') => {
            frames.push(Frame::Brace);
            i + 2
        }
        Some(b'(') => {
            frames.push(Frame::CmdSubst);
            i + 2
        }
        _ => i + 1,
    }
}

fn step_backtick(bytes: &[u8], i: usize, frames: &mut Vec<Frame>) -> usize {
    match bytes[i] {
        b'\\' => (i + 2).min(bytes.len()),
        b'`' => {
            frames.pop();
            i + 1
        }
        _ => i + 1,
    }
}

fn step_double_quote(bytes: &[u8], i: usize, frames: &mut Vec<Frame>) -> usize {
    match bytes[i] {
        b'\\' => (i + 2).min(bytes.len()),
        b'"' => {
            frames.pop();
            i + 1
        }
        b'`' => {
            frames.push(Frame::Backtick);
            i + 1
        }
        b'$' => step_dollar(bytes, i, false, frames),
        _ => i + 1,
    }
}

fn step_brace(bytes: &[u8], i: usize, frames: &mut Vec<Frame>) -> usize {
    match bytes[i] {
        b'\\' => (i + 2).min(bytes.len()),
        b'}' => {
            frames.pop();
            i + 1
        }
        b'\'' => skip_single_quote(bytes, i + 1),
        b'"' => {
            frames.push(Frame::DoubleQuote);
            i + 1
        }
        b'`' => {
            frames.push(Frame::Backtick);
            i + 1
        }
        b'$' => step_dollar(bytes, i, true, frames),
        _ => i + 1,
    }
}

fn handle_close_paren(bytes: &[u8], i: usize, frames: &mut Vec<Frame>, opens: &mut HashSet<usize>) {
    match frames.last().copied() {
        Some(Frame::Paren(open)) => {
            frames.pop();
            if frames.last() == Some(&Frame::Paren(open.saturating_sub(1)))
                && open > 0
                && bytes.get(i + 1) == Some(&b')')
            {
                opens.insert(open - 1);
            }
        }
        Some(Frame::CmdSubst) => {
            frames.pop();
        }
        _ => {}
    }
}

fn step_code(bytes: &[u8], i: usize, frames: &mut Vec<Frame>, opens: &mut HashSet<usize>) -> usize {
    match bytes[i] {
        b'\\' => (i + 2).min(bytes.len()),
        b'\'' => skip_single_quote(bytes, i + 1),
        b'"' => {
            frames.push(Frame::DoubleQuote);
            i + 1
        }
        b'`' => {
            frames.push(Frame::Backtick);
            i + 1
        }
        b'#' if is_comment_start(bytes, i) => skip_comment(bytes, i),
        b'$' => step_dollar(bytes, i, true, frames),
        b'(' => {
            frames.push(Frame::Paren(i));
            i + 1
        }
        b')' => {
            handle_close_paren(bytes, i, frames, opens);
            i + 1
        }
        _ => i + 1,
    }
}

fn find_double_paren_opens(bytes: &[u8]) -> HashSet<usize> {
    let mut frames = Vec::new();
    let mut opens = HashSet::new();
    let mut i = 0;
    while i < bytes.len() {
        i = match frames.last().copied() {
            Some(Frame::Backtick) => step_backtick(bytes, i, &mut frames),
            Some(Frame::DoubleQuote) => step_double_quote(bytes, i, &mut frames),
            Some(Frame::Brace) => step_brace(bytes, i, &mut frames),
            None | Some(Frame::Paren(_) | Frame::CmdSubst) => {
                step_code(bytes, i, &mut frames, &mut opens)
            }
        };
    }
    opens
}

fn has_dollar_prefix(source: &[u8], pos: usize) -> bool {
    pos > 0 && source[pos - 1] == b'$'
}

fn match_arith_run(
    source: &[u8],
    run_start: usize,
    k: usize,
    total_parens: usize,
    double_paren_opens: &HashSet<usize>,
) -> Option<usize> {
    if k - run_start < 2 {
        return None;
    }
    let first = run_start + usize::from(has_dollar_prefix(source, run_start));
    (first..=k - 2)
        .find(|off| double_paren_opens.contains(off))
        .map(|off| total_parens + (k - 2 - off))
}

fn find_arith_extra_parens(
    source: &[u8],
    cmd_start: usize,
    double_paren_opens: &HashSet<usize>,
) -> Option<usize> {
    let mut k = trim_ws_semi(source, cmd_start);
    let mut total_parens = 0usize;
    let mut found = None;
    while k > 0 && source[k - 1] == b'(' {
        let run_start = source[..k]
            .iter()
            .rposition(|&b| b != b'(')
            .map_or(0, |p| p + 1);
        found = match_arith_run(source, run_start, k, total_parens, double_paren_opens).or(found);
        if k - run_start >= 2 && has_dollar_prefix(source, run_start) {
            break;
        }
        total_parens += k - run_start;
        k = trim_ws_semi(source, run_start);
    }
    found
}

fn arith_block_id(
    source: &str,
    cmd: &ScriptCommand,
    double_paren_opens: &HashSet<usize>,
) -> Option<u32> {
    let cmd_start = cmd.start().min(source.len());
    let extra_parens = find_arith_extra_parens(source.as_bytes(), cmd_start, double_paren_opens)?;
    let min_depth = 2usize.checked_add(extra_parens)?;
    if cmd.blocks.len() < min_depth {
        return None;
    }
    cmd.blocks.get(cmd.blocks.len() - 2 - extra_parens).copied()
}

fn is_arith_cmd(
    cmd: &ScriptCommand,
    source: &str,
    state: &mut ScopeState,
    double_paren_opens: &HashSet<usize>,
) -> bool {
    if !state.arith_blocks.is_empty() && cmd.blocks.iter().any(|b| state.arith_blocks.contains(b)) {
        return true;
    }
    if let Some(block_id) = arith_block_id(source, cmd, double_paren_opens) {
        state.arith_blocks.insert(block_id);
        return true;
    }
    false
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
    word: &crate::linter::shell_words::ShellWord,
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
    source: &str,
    state: &mut ScopeState,
    double_paren_opens: &HashSet<usize>,
    script: &Script<'_>,
    result: &mut LintResult,
) {
    if state.double_bracket_depth.is_none() && is_arith_cmd(cmd, source, state, double_paren_opens)
    {
        return;
    }
    let depth = cmd.blocks.len();
    for word in cmd.words() {
        process_word(word, depth, state, script, result);
    }
}

pub fn check(source: &str) -> LintResult {
    let script = Script::new(source);
    let double_paren_opens = find_double_paren_opens(source.as_bytes());
    let mut scopes: HashMap<Option<usize>, ScopeState> = HashMap::new();
    let mut result = LintResult::new();

    for cmd in script.code() {
        let state = scopes.entry(cmd.parent).or_default();
        process_command(
            cmd,
            source,
            state,
            &double_paren_opens,
            &script,
            &mut result,
        );
    }

    result
}

#[cfg(test)]
#[path = "sc2136_tests.rs"]
mod tests;
