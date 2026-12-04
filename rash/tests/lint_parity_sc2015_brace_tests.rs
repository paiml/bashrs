//! SC2015 parity (#716, master #636): a `{ ...; }` group is one command for
//! the outer `&&` / `||` chain. ShellCheck 0.8.0 reports `a && { b; } || c`
//! and stays silent on `a && { b || c; }`.

#![allow(clippy::unwrap_used)]

use bashrs::linter::rules::lint_shell;

fn sc2015_count(src: &str) -> usize {
    lint_shell(src)
        .diagnostics
        .iter()
        .filter(|d| d.code == "SC2015")
        .count()
}

#[test]
fn test_sc2015_reports_brace_group_as_one_command() {
    let src = "a && { b; } || c\n";
    assert_eq!(sc2015_count(src), 1, "one SC2015 expected for {src:?}");
}

#[test]
fn test_sc2015_quiet_for_chain_inside_brace_group() {
    let src = "a && { b || c; }\n";
    assert_eq!(sc2015_count(src), 0, "no SC2015 expected for {src:?}");
}

#[test]
fn test_sc2015_still_reports_chain_before_brace_fallback() {
    let src = "a && b || { c; }\n";
    assert_eq!(sc2015_count(src), 1, "one SC2015 expected for {src:?}");
}

#[test]
fn test_sc2015_reports_chain_in_brace_group_starting_with_if() {
    let src = "f() { if x; then a && b || c; fi; }\n";
    assert_eq!(sc2015_count(src), 1, "one SC2015 expected for {src:?}");
}

#[test]
fn test_sc2015_reports_chain_in_brace_group_starting_with_while() {
    let src = "{ while x; do a && b || c; done; }\n";
    assert_eq!(sc2015_count(src), 1, "one SC2015 expected for {src:?}");
}
