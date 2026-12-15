//! SC2120 parity (#1105): a function that reads positional parameters but is
//! only ever called with none is reported. A call that passes arguments, a
//! function that is never called, and a use the rule cannot see are silent.

#![allow(clippy::unwrap_used)]

use bashrs::linter::rules::lint_shell;

fn has_sc2120(script: &str) -> bool {
    lint_shell(script)
        .diagnostics
        .iter()
        .any(|d| d.code == "SC2120")
}

#[test]
fn sc2120_fires_on_uncalled_argument_use() {
    assert!(
        has_sc2120("f() { echo \"$1\"; }\nf\n"),
        "bare call of a function that reads $1 must emit SC2120"
    );
}

#[test]
fn sc2120_silent_when_arguments_passed() {
    assert!(
        !has_sc2120("f() { echo \"$1\"; }\nf \"x\"\n"),
        "a call that passes an argument must not emit SC2120"
    );
}

#[test]
fn sc2120_silent_when_never_called() {
    assert!(!has_sc2120("f() { echo \"$1\"; }\n"));
}

#[test]
fn sc2120_silent_for_single_quoted_reference() {
    assert!(!has_sc2120("f() { echo '$1'; }\nf\n"));
}

#[test]
fn sc2120_silent_when_call_is_hidden_in_double_quotes() {
    // The argument-passing call is inside a double-quoted command substitution,
    // so the rule cannot see it; it must not report the bare call beside it.
    assert!(!has_sc2120("f() { echo \"$1\"; }\nf\nx=\"$(f \"a\")\"\n"));
}
