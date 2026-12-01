//! SC2063 parity with ShellCheck 0.8.0 (#695): a quoted pattern that starts
//! with `*` is flagged; a dot-only pattern is not.

#![allow(clippy::unwrap_used)]

use bashrs::linter::rules::lint_shell;

fn sc2063_count(src: &str) -> usize {
    lint_shell(src)
        .diagnostics
        .iter()
        .filter(|d| d.code == "SC2063")
        .count()
}

#[test]
fn test_sc2063_leading_star_pattern_is_flagged() {
    assert_eq!(sc2063_count("grep \"*foo\" file\n"), 1);
}

#[test]
fn test_sc2063_dot_only_pattern_is_not_flagged() {
    assert_eq!(sc2063_count("grep \"file.txt\" notes\n"), 0);
}
