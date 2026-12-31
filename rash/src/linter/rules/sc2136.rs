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

#[derive(Default)]
struct ScopeState {
    clauses: Vec<Clause>,
    in_double_bracket: bool,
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

fn skip_escaped_quote(bytes: &[u8], start: usize, quote: u8) -> usize {
    let mut i = start;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i = (i + 2).min(bytes.len());
            continue;
        }
        if bytes[i] == quote {
            return i + 1;
        }
        i += 1;
    }
    bytes.len()
}

fn skip_quoted_bytes(bytes: &[u8], i: usize) -> Option<usize> {
    match bytes[i] {
        b'\\' => Some((i + 2).min(bytes.len())),
        b'\'' => Some(
            bytes[i + 1..]
                .iter()
                .position(|&b| b == b'\'')
                .map_or(bytes.len(), |off| i + 2 + off),
        ),
        b'"' => Some(skip_escaped_quote(bytes, i + 1, b'"')),
        b'$' if bytes.get(i + 1) == Some(&b'\'') => Some(skip_escaped_quote(bytes, i + 2, b'\'')),
        _ => None,
    }
}

fn closes_as_double_paren(bytes: &[u8], open: usize) -> bool {
    let mut i = open + 2;
    let mut depth = 1usize;
    while i < bytes.len() {
        if let Some(next) = skip_quoted_bytes(bytes, i) {
            i = next;
            continue;
        }
        match bytes[i] {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return bytes.get(i + 1) == Some(&b')');
                }
            }
            _ => {}
        }
        i += 1;
    }
    false
}

fn has_dollar_prefix(source: &[u8], pos: usize) -> bool {
    pos > 0 && source[pos - 1] == b'$'
}

fn match_arith_run(
    source: &[u8],
    run_start: usize,
    k: usize,
    total_parens: usize,
) -> Option<usize> {
    if k - run_start < 2 {
        return None;
    }
    let first = run_start + usize::from(has_dollar_prefix(source, run_start));
    (first..=k - 2)
        .find(|&off| closes_as_double_paren(source, off))
        .map(|off| total_parens + (k - 2 - off))
}

fn find_arith_extra_parens(source: &[u8], cmd_start: usize) -> Option<usize> {
    let mut k = trim_ws_semi(source, cmd_start);
    let mut total_parens = 0usize;
    let mut found = None;
    while k > 0 && source[k - 1] == b'(' {
        let run_start = source[..k]
            .iter()
            .rposition(|&b| b != b'(')
            .map_or(0, |p| p + 1);
        found = match_arith_run(source, run_start, k, total_parens).or(found);
        if k - run_start >= 2 && has_dollar_prefix(source, run_start) {
            break;
        }
        total_parens += k - run_start;
        k = trim_ws_semi(source, run_start);
    }
    found
}

fn arith_block_id(source: &str, cmd: &ScriptCommand) -> Option<u32> {
    let cmd_start = cmd.start().min(source.len());
    let extra_parens = find_arith_extra_parens(source.as_bytes(), cmd_start)?;
    let min_depth = 2usize.checked_add(extra_parens)?;
    if cmd.blocks.len() < min_depth {
        return None;
    }
    cmd.blocks.get(cmd.blocks.len() - 2 - extra_parens).copied()
}

fn is_arith_cmd(cmd: &ScriptCommand, source: &str, state: &mut ScopeState) -> bool {
    if !state.arith_blocks.is_empty() && cmd.blocks.iter().any(|b| state.arith_blocks.contains(b)) {
        return true;
    }
    if let Some(block_id) = arith_block_id(source, cmd) {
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
    state: &mut ScopeState,
    script: &Script<'_>,
    result: &mut LintResult,
) {
    match raw {
        "[[" => state.in_double_bracket = true,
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

fn process_command(
    cmd: &ScriptCommand,
    source: &str,
    state: &mut ScopeState,
    script: &Script<'_>,
    result: &mut LintResult,
) {
    if is_arith_cmd(cmd, source, state) {
        return;
    }
    for word in cmd.words() {
        if state.in_double_bracket {
            if word.raw == "]]" {
                state.in_double_bracket = false;
            }
            continue;
        }
        if word.role == WordRole::Reserved {
            let offset = word.col.saturating_sub(1);
            handle_reserved(&word.raw, offset, state, script, result);
        }
    }
}

pub fn check(source: &str) -> LintResult {
    let script = Script::new(source);
    let mut scopes: HashMap<Option<usize>, ScopeState> = HashMap::new();
    let mut result = LintResult::new();

    for cmd in script.code() {
        let state = scopes.entry(cmd.parent).or_default();
        process_command(cmd, source, state, &script, &mut result);
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_clean(cases: &[&str]) {
        for code in cases {
            let result = check(code);
            assert_eq!(
                result.diagnostics.len(),
                0,
                "unexpected SC2136 diagnostic for `{code}`: {:?}",
                result.diagnostics
            );
        }
    }

    fn assert_flagged(cases: &[&str]) {
        for code in cases {
            let result = check(code);
            assert_eq!(
                result.diagnostics.len(),
                1,
                "expected 1 SC2136 diagnostic for `{code}`, got {:?}",
                result.diagnostics
            );
            assert_eq!(result.diagnostics[0].code, "SC2136");
            assert!(result.diagnostics[0].message.contains("'then'"));
        }
    }

    #[test]
    fn test_sc2136_basic_if_elif_and_loops() {
        assert_flagged(&[
            "if [ -f file ]; do echo \"exists\"; done",
            "if [ -f file1 ]; then\n    echo \"1\"\nelif [ -f file2 ]; do\n    echo \"2\"\nfi",
            "if [ -f outer ]; then\n    if [ -f inner ]; do\n        echo \"nested\"\n    fi\nfi",
        ]);
        assert_clean(&[
            "if [ -f file ]; then echo \"exists\"; fi",
            "while [ -f file ]; do echo \"exists\"; done",
            "for i in 1 2 3; do echo $i; done",
            "if [ -f file1 ]; then\n    echo \"1\"\nelif [ -f file2 ]; then\n    echo \"2\"\nfi",
            "# if [ -f file ]; do echo \"test\"",
            "case $var in\n    pattern) do_something ;;\nesac",
        ]);
        let multi = "if [ -f file1 ]; do echo \"1\"; fi\nif [ -f file2 ]; do echo \"2\"; fi\n";
        assert_eq!(check(multi).diagnostics.len(), 2);
    }

    #[test]
    fn test_sc2136_issue_1515_loops_after_if_and_elif_then() {
        assert_clean(&[
            "#!/bin/bash\nn=1\nif [ \"${n}\" -gt 0 ]; then for l in a b; do echo \"${l}\"; done; fi\n",
            "if [ \"$n\" -gt 0 ]; then while read -r l; do echo \"$l\"; done; fi",
            "if true; then until false; do break; done; fi",
            "if true; then select opt in a b; do echo \"$opt\"; break; done; fi",
            "if false; then echo no; elif [ \"$n\" -gt 0 ]; then for l in a b; do echo \"$l\"; done; fi",
        ]);
        assert_flagged(&[
            "if [ \"$x\" = 1 ]; do echo hi; fi",
            "if true; do echo hi; done",
            "if [ \"$x\" -gt 0 ]; do for i in a b; do echo \"$i\"; done; fi",
        ]);
    }

    #[test]
    fn test_sc2136_nested_conditions_and_two_phase_clauses() {
        assert_clean(&[
            "if while for x in a; do echo \"$x\"; done; do true; done; then echo ok; fi",
            "while if true; then true; fi; do echo ok; done",
            "if cat <<EOF; then\nif true; do echo x\nEOF\nfi",
        ]);
        assert_flagged(&[
            "if if true; then true; fi; do echo bad; fi",
            "if if true; then false; else true; fi; do echo bad; fi",
            "if false; then echo 1; elif if true; then true; fi; do echo bad; fi",
            "echo \"$(if true; do echo bad; fi)\"",
        ]);
    }

    #[test]
    fn test_sc2136_braces_case_and_redirections() {
        assert_clean(&[
            "if [[ ${do} == 1 ]]; then echo ok; fi",
            "echo ${if} ${do}",
            "if grep -q {do} file; then echo ok; fi",
            "case \"$x\" in if) echo 2;; do) echo 3;; esac",
            "case \"$x\" in (if) echo 2;; (do) echo 3;; esac",
            "if case \"$x\" in a|do) true;; esac; then echo ok; fi",
            "case \"$x\" in\n  if|do)\n    echo kw\n    ;;\nesac",
            "case \"$x\" in\n  a|esac)\n    echo kw\n    ;;\nesac",
            "if cmd >| do; then echo ok; fi",
            "if cmd >&do; then echo ok; fi",
            "if cmd <&do; then echo ok; fi",
            "if cmd &>do; then echo ok; fi",
            "if time -p for x in a b; do echo \"$x\"; done; then echo ok; fi",
        ]);
        assert_flagged(&[
            "if [ ${#arr[@]} -gt 0 ]; do echo bad; fi",
            "{ if true; do echo bad; fi; }",
            "foo() { if true; do echo bad; fi; }",
            "case \"$x\" in a) if true; do echo bad; fi;; esac",
            "if cmd >| out; do echo bad; fi",
            "if true; do>&2 echo bad; fi",
            "time -p if true; do echo bad; fi",
        ]);
    }

    #[test]
    fn test_sc2136_double_bracket_and_arithmetic() {
        assert_clean(&[
            "if [[ $x =~ (do|done) ]]; then echo ok; fi",
            "if [[ $x == @(a|do) ]]; then echo ok; fi",
            "if [[ $x == a || do == $x ]]; then echo ok; fi",
            "if [[ $a == 1 ]]>/dev/null; then while [[ $b == 1 ]]; do echo ok; done; fi",
            "for (( if = 0; if < 1; if++ )); do echo $if; done",
            "if (( do > 0 )); then echo ok; fi",
            "if ((\n    do > 0\n)); then echo ok; fi",
            "for ((\n    if = 0; if < 1; if++\n)); do echo \"$if\"; done",
            "for (( ; if < 10; if++ )); do echo \"$if\"; done",
            "if (((a) && do)); then echo ok; fi",
            "if (( (a) && do )); then echo ok; fi",
            "if (( a && do )); then echo ok; fi",
            "if (( ((a + b) * c) && do )); then echo ok; fi",
            "for (( ((i = 0)); if < 10; if++ )); do echo \"$if\"; done",
            "for (( ; ((if < 10)); if++ )); do echo \"$if\"; done",
            "x=$(( (( if = 0 && do )); true ); echo x)",
            "if (( \\\n    do > 0\n)); then echo ok; fi",
            "for (( \\\n    if = 0; if < 1; if++\n)); do echo \"$if\"; done",
            "if [ $(( do + 1 )) -gt 0 ]; then echo ok; fi",
        ]);
        assert_flagged(&[
            "if (( ${x:-\")\"} )); do echo bad; fi",
            "if (( x > 0 )); do echo bad; fi",
            "if ( (( a > 0 )); if true; do echo bad; fi ); then echo ok; fi",
            "((echo hi); if true; do echo bad; fi)",
            "((( a > 0 )); if true; do echo bad; fi )",
            "if [[ $x == 1 ]]>/dev/null; do echo bad; fi",
            "if [[ $x == 1 ]]; do echo bad; fi",
        ]);
    }

    #[test]
    fn test_sc2136_nested_quotes_substitutions_and_depth() {
        assert_clean(&[
            "if [ \"${x:-\"a; do\"}\" = y ]; then echo ok; fi",
            "if [ \"$(case $x in a) echo \"hi; do\";; esac)\" = x ]; then echo ok; fi",
            "if [ \"$(echo \"a; do something\")\" = x ]; then echo ok; fi",
            "if [ `for x in a; do echo $x; done` = a ]; then echo ok; fi",
            "if [ \"$x\" = $'it\\'s; do ' ]; then echo ok; fi",
            "if echo \"a; do\"; then echo ok; fi",
            "if grep -q do file; then echo ok; fi",
        ]);
        assert_flagged(&[
            "if [ \"${x:-\"a # b\"}\" = bar ]; do echo bad; fi",
            "if [ \"$(echo \"a # b\")\" = x ]; do echo bad; fi",
            "if [ \"$x\" = $'it\\'s' ]; do echo bad; fi",
        ]);
        let deep = format!(
            "if [ {}x{} = x ]; then echo ok; fi",
            "\"$(".repeat(200),
            ")\"".repeat(200)
        );
        assert_eq!(check(&deep).diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2136_spans_messages_utf8_and_eof() {
        let single = check("if true; do echo hi; fi");
        assert_eq!(single.diagnostics.len(), 1);
        assert_eq!(single.diagnostics[0].span, Span::new(1, 1, 1, 12));
        assert!(single.diagnostics[0].message.contains("'if'"));

        let multi_elif = check("if false; then\n  echo 1\nelif true\ndo\n  echo 2\nfi");
        assert_eq!(multi_elif.diagnostics.len(), 1);
        assert_eq!(multi_elif.diagnostics[0].span, Span::new(3, 1, 4, 3));
        assert!(multi_elif.diagnostics[0].message.contains("'elif'"));

        // Non-ASCII UTF-8 prefix (`é` = 2 bytes; `echo "é"; ` = 11 bytes -> `if` at byte col 12)
        let utf8 = check("echo \"é\"; if true; do echo x; fi");
        assert_eq!(utf8.diagnostics.len(), 1);
        assert_eq!(utf8.diagnostics[0].span, Span::new(1, 12, 1, 23));

        // EOF without trailing newline
        let eof = check("if true; do");
        assert_eq!(eof.diagnostics.len(), 1);
        assert_eq!(eof.diagnostics[0].span, Span::new(1, 1, 1, 12));
    }
}
