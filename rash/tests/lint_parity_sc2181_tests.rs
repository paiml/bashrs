//! SC2181 parity (#698, master #526): a `$?` test that follows `&&` or `||`
//! inside an `if` or `while` condition is reported, as ShellCheck 0.8.0 does.

#![allow(clippy::unwrap_used)]

use bashrs::linter::rules::lint_shell;

fn sc2181_count(src: &str) -> usize {
    lint_shell(src)
        .diagnostics
        .iter()
        .filter(|d| d.code == "SC2181")
        .count()
}

#[test]
fn test_sc2181_reports_dbl_bracket_after_and_in_if() {
    let src = "if grep -q x f && [[ $? == 0 ]]; then :; fi\n";
    assert_eq!(sc2181_count(src), 1, "one SC2181 expected for {src:?}");
}

#[test]
fn test_sc2181_reports_single_bracket_after_and_in_while() {
    let src = "while grep -q x f && [ $? -eq 0 ]; do :; done\n";
    assert_eq!(sc2181_count(src), 1, "one SC2181 expected for {src:?}");
}

#[test]
fn test_sc2181_reports_single_bracket_after_or_in_if() {
    let src = "if grep -q x f || [ $? -ne 0 ]; then :; fi\n";
    assert_eq!(sc2181_count(src), 1, "one SC2181 expected for {src:?}");
}

#[test]
fn test_sc2181_quiet_when_and_operands_are_not_a_status_test() {
    let src = "if grep -q x f && other_cmd; then :; fi\n";
    assert_eq!(sc2181_count(src), 0, "no SC2181 expected for {src:?}");
}
