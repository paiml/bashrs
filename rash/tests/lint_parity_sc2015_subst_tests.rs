//! SC2015 parity (#717, master #636): a `&& ... ||` chain inside `$( )` is a
//! command list of its own. ShellCheck 0.8.0 reports `x=$(a && b || c)` and the
//! same inside double quotes. Arithmetic `$(( ))` is not a command list.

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
fn test_sc2015_reports_chain_inside_command_substitution() {
    let src = "x=$(a && b || c)\n";
    assert_eq!(sc2015_count(src), 1, "one SC2015 expected for {src:?}");
}

#[test]
fn test_sc2015_reports_chain_inside_double_quoted_substitution() {
    let src = "x=\"$(a && b || c)\"\n";
    assert_eq!(sc2015_count(src), 1, "one SC2015 expected for {src:?}");
}

#[test]
fn test_sc2015_quiet_for_chain_without_fallback_in_substitution() {
    let src = "x=$(a && b)\n";
    assert_eq!(sc2015_count(src), 0, "no SC2015 expected for {src:?}");
}

#[test]
fn test_sc2015_quiet_for_arithmetic_substitution() {
    let src = "x=$((a && b || c))\n";
    assert_eq!(sc2015_count(src), 0, "no SC2015 expected for {src:?}");
}
