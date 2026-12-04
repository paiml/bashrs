//! SC2238 parity (#696, master #526): a redirect is reported only when its
//! target is a command name (grep, cat, ...), as ShellCheck 0.8.0 does. A
//! target that is an ordinary file name is not reported.

#![allow(clippy::unwrap_used)]

use bashrs::linter::rules::lint_shell;

fn sc2238_count(src: &str) -> usize {
    lint_shell(src)
        .diagnostics
        .iter()
        .filter(|d| d.code == "SC2238")
        .count()
}

#[test]
fn test_sc2238_quiet_for_file_named_targets() {
    for src in ["echo x > output\n", "cat < input\n", "cmd 2> errors\n"] {
        assert_eq!(sc2238_count(src), 0, "no SC2238 expected for {src:?}");
    }
}

#[test]
fn test_sc2238_reports_command_name_target() {
    let src = "echo x > grep\n";
    assert_eq!(sc2238_count(src), 1, "one SC2238 expected for {src:?}");
}
