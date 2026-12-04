//! SC2298 parity (#700, master #526): a useless cat is reported as SC2002 only.
//! ShellCheck 0.8.0 reports SC2002 for `cat file | grep pattern`; bashrs also
//! reported SC2298 for the same line.

#![allow(clippy::unwrap_used)]

use bashrs::linter::rules::lint_shell;

#[test]
fn test_useless_cat_reports_sc2002_not_sc2298() {
    let result = lint_shell("#!/bin/bash\ncat file.txt | grep pattern\n");
    assert!(
        result.diagnostics.iter().any(|d| d.code == "SC2002"),
        "SC2002 must fire: {:?}",
        result.diagnostics
    );
    assert!(
        result.diagnostics.iter().all(|d| d.code != "SC2298"),
        "SC2298 must not fire on a useless cat: {:?}",
        result.diagnostics
    );
}
