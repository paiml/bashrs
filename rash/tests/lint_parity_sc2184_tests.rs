//! SC2184 parity with ShellCheck 0.8.0 (#704): an unquoted `unset` argument
//! containing `[` is reported; quoted and plain names are not.

#![allow(clippy::unwrap_used)]

use bashrs::linter::rules::lint_shell;

fn sc2184_count(src: &str) -> usize {
    lint_shell(src)
        .diagnostics
        .iter()
        .filter(|d| d.code == "SC2184")
        .count()
}

#[test]
fn test_unquoted_unset_array_element_reports_sc2184() {
    assert_eq!(sc2184_count("unset arr[i]\n"), 1);
}

#[test]
fn test_quoted_unset_array_element_is_clean() {
    assert_eq!(sc2184_count("unset \"arr[0]\"\n"), 0);
}

#[test]
fn test_plain_unset_is_clean() {
    assert_eq!(sc2184_count("unset name\n"), 0);
}
