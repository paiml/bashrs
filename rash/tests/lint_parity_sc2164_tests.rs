//! SC2164 parity with ShellCheck 0.8.0 (#705): `sudo cd` is not an SC2164
//! finding (ShellCheck reports SC2232); a plain `cd` still is.

#![allow(clippy::unwrap_used)]

use bashrs::linter::rules::lint_shell;

fn sc2164_count(src: &str) -> usize {
    lint_shell(src)
        .diagnostics
        .iter()
        .filter(|d| d.code == "SC2164")
        .count()
}

#[test]
fn test_sudo_cd_is_not_sc2164() {
    assert_eq!(sc2164_count("sudo cd /root\n"), 0);
}

#[test]
fn test_plain_cd_still_reports_sc2164() {
    assert_eq!(sc2164_count("cd /root\n"), 1);
}
