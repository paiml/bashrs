// SC2136: Unexpected 'do' in 'if' statement
//
// The 'do' keyword is for loops (for, while, until, select), not 'if' statements.
// 'if' and 'elif' statements use 'then', not 'do'.

use std::collections::{HashMap, HashSet};

use crate::linter::shell_words::{Script, ScriptCommand, WordRole};
use crate::linter::{Diagnostic, LintResult, Severity, Span};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Clause {
    If,
    Elif,
    Loop,
}

#[derive(Default)]
struct ScopeState {
    clauses: Vec<(Clause, usize)>,
    in_double_bracket: bool,
    arith_blocks: HashSet<u32>,
}

fn is_arith_cmd(cmd: &ScriptCommand, source: &str, state: &mut ScopeState) -> bool {
    if cmd.blocks.iter().any(|b| state.arith_blocks.contains(b)) {
        return true;
    }
    let Some(&block_id) = cmd.blocks.last() else {
        return false;
    };
    let opens_arith = cmd.blocks.len() >= 2
        && source
            .get(..cmd.start())
            .is_some_and(|s| s.trim_end_matches([' ', '\t']).ends_with("(("));
    if opens_arith {
        state.arith_blocks.insert(block_id);
        return true;
    }
    false
}

fn emit_wrong_do(
    clause: Clause,
    open_off: usize,
    do_end_off: usize,
    script: &Script<'_>,
    result: &mut LintResult,
) {
    let message = match clause {
        Clause::If => "'if' statements use 'then', not 'do'. Change 'do' to 'then'",
        Clause::Elif => "'elif' uses 'then', not 'do'. Change 'do' to 'then'",
        Clause::Loop => return,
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

fn handle_reserved(
    raw: &str,
    offset: usize,
    state: &mut ScopeState,
    script: &Script<'_>,
    result: &mut LintResult,
) {
    match raw {
        "[[" => state.in_double_bracket = true,
        "if" => state.clauses.push((Clause::If, offset)),
        "elif" => state.clauses.push((Clause::Elif, offset)),
        "for" | "while" | "until" | "select" => state.clauses.push((Clause::Loop, offset)),
        "then" | "else" | "fi" => {
            if matches!(state.clauses.last(), Some((Clause::If | Clause::Elif, _))) {
                state.clauses.pop();
            }
        }
        "done" => {
            if matches!(state.clauses.last(), Some((Clause::Loop, _))) {
                state.clauses.pop();
            }
        }
        "do" => handle_do(offset + raw.len(), state, script, result),
        _ => {}
    }
}

fn handle_do(
    do_end_off: usize,
    state: &mut ScopeState,
    script: &Script<'_>,
    result: &mut LintResult,
) {
    match state.clauses.last().copied() {
        Some((Clause::Loop, _)) => {
            state.clauses.pop();
        }
        Some((clause @ (Clause::If | Clause::Elif), open_off)) => {
            state.clauses.pop();
            emit_wrong_do(clause, open_off, do_end_off, script, result);
        }
        None => {}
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
            handle_reserved(&word.raw, word.col - 1, state, script, result);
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
    fn test_sc2136_braces_and_parameter_expansion() {
        assert_clean(&[
            "if [[ ${do} == 1 ]]; then echo ok; fi",
            "echo ${if} ${do}",
            "if grep -q {do} file; then echo ok; fi",
        ]);
        assert_flagged(&[
            "if [ ${#arr[@]} -gt 0 ]; do echo bad; fi",
            "{ if true; do echo bad; fi; }",
            "foo() { if true; do echo bad; fi; }",
        ]);
    }

    #[test]
    fn test_sc2136_case_patterns_single_and_multiline() {
        assert_clean(&[
            "case \"$x\" in if) echo 2;; do) echo 3;; esac",
            "case \"$x\" in (if) echo 2;; (do) echo 3;; esac",
            "if case \"$x\" in a|do) true;; esac; then echo ok; fi",
            "case \"$x\" in\n  if|do)\n    echo kw\n    ;;\nesac",
            "case \"$x\" in\n  a|esac)\n    echo kw\n    ;;\nesac",
        ]);
        assert_flagged(&["case \"$x\" in a) if true; do echo bad; fi;; esac"]);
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
            "if [ $(( do + 1 )) -gt 0 ]; then echo ok; fi",
        ]);
        assert_flagged(&[
            "if (( ${x:-\")\"} )); do echo bad; fi",
            "if (( x > 0 )); do echo bad; fi",
            "if [[ $x == 1 ]]>/dev/null; do echo bad; fi",
            "if [[ $x == 1 ]]; do echo bad; fi",
        ]);
    }

    #[test]
    fn test_sc2136_redirections_and_prefixes() {
        assert_clean(&[
            "if cmd >| do; then echo ok; fi",
            "if cmd >&do; then echo ok; fi",
            "if cmd <&do; then echo ok; fi",
            "if cmd &>do; then echo ok; fi",
            "if time -p for x in a b; do echo \"$x\"; done; then echo ok; fi",
            "if time for x in a b; do echo \"$x\"; done; then echo ok; fi",
        ]);
        assert_flagged(&[
            "if cmd >| out; do echo bad; fi",
            "if true; do>&2 echo bad; fi",
            "time -p if true; do echo bad; fi",
            "time if true; do echo bad; fi",
        ]);
    }

    #[test]
    fn test_sc2136_nested_quotes_substitutions_and_backticks() {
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
    }

    #[test]
    fn test_sc2136_deeply_nested_substitutions_do_not_overflow() {
        let depth = 200;
        let deep = format!(
            "if [ {}x{} = x ]; then echo ok; fi",
            "\"$(".repeat(depth),
            ")\"".repeat(depth)
        );
        assert_eq!(check(&deep).diagnostics.len(), 0);
    }
}
