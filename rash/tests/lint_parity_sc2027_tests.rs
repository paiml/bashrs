//! SC2027 parity with ShellCheck 0.8.0 (#703): a printf with a variable
//! format is reported as SC2059 only, not as SC2027.

#![allow(clippy::unwrap_used)]

use bashrs::linter::rules::lint_shell;

#[test]
fn test_printf_variable_format_reports_sc2059_not_sc2027() {
    let result = lint_shell("printf \"Hello $name\\n\"\n");
    assert!(
        result.diagnostics.iter().any(|d| d.code == "SC2059"),
        "SC2059 must fire: {:?}",
        result.diagnostics
    );
    assert!(
        result.diagnostics.iter().all(|d| d.code != "SC2027"),
        "SC2027 must not fire: {:?}",
        result.diagnostics
    );
}
