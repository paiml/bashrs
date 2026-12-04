//! SC2238 parity (#696, master #526): ShellCheck 0.8.0 reports a redirect whose
//! target is any of its command names, not only the first eleven. Names it does
//! not list stay silent, so the list must not grow past ShellCheck's.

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
fn test_sc2238_reports_command_names_beyond_the_first_eleven() {
    for name in [
        "tee", "cp", "mv", "rm", "make", "echo", "date", "tail", "sh", "chmod", "cd", "printf",
    ] {
        let src = format!("echo x > {name}\n");
        assert_eq!(sc2238_count(&src), 1, "one SC2238 expected for {src:?}");
    }
}

#[test]
fn test_sc2238_quiet_for_names_shellcheck_does_not_list() {
    for name in [
        "tar", "git", "bash", "less", "true", "yes", "stat", "seq", "python3",
    ] {
        let src = format!("echo x > {name}\n");
        assert_eq!(sc2238_count(&src), 0, "no SC2238 expected for {src:?}");
    }
}
