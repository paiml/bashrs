//! SC2155 parity (#697, master #526): a declaration on a one-line function body
//! is reported. The function header `f()` (or `function f`) must not hide the
//! `local` keyword from the declaration check.

#![allow(clippy::unwrap_used)]

use bashrs::linter::rules::lint_shell;

fn sc2155_count(src: &str) -> usize {
    lint_shell(src)
        .diagnostics
        .iter()
        .filter(|d| d.code == "SC2155")
        .count()
}

#[test]
fn test_sc2155_reports_local_in_one_line_function_body() {
    let src = "f() { local y=$(date); echo \"$y\"; }\n";
    assert_eq!(sc2155_count(src), 1, "one SC2155 expected for {src:?}");
}

#[test]
fn test_sc2155_reports_local_after_function_keyword_header() {
    let src = "function f { local y=$(date); echo \"$y\"; }\n";
    assert_eq!(sc2155_count(src), 1, "one SC2155 expected for {src:?}");
}

#[test]
fn test_sc2155_quiet_when_declared_and_assigned_separately() {
    let src = "f() { local y; y=$(date); echo \"$y\"; }\n";
    assert_eq!(sc2155_count(src), 0, "no SC2155 expected for {src:?}");
}
