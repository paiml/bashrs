//! SC2161 parity (#699, master #526): a plain `cd` is reported as SC2164 only.
//! ShellCheck 0.8.0 reports SC2164 for `cd /tmp/x`; bashrs also reported SC2161.

#![allow(clippy::unwrap_used)]

use bashrs::linter::rules::lint_shell;

#[test]
fn test_plain_cd_reports_sc2164_not_sc2161() {
    let result = lint_shell("cd /tmp/x\ntouch a\n");
    assert!(
        result.diagnostics.iter().any(|d| d.code == "SC2164"),
        "SC2164 must fire: {:?}",
        result.diagnostics
    );
    assert!(
        result.diagnostics.iter().all(|d| d.code != "SC2161"),
        "SC2161 must not fire on a plain cd: {:?}",
        result.diagnostics
    );
}
