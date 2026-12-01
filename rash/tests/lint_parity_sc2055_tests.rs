//! SC2055 parity with ShellCheck 0.8.0 (#701): `[ a -a b ]` is reported by
//! SC2166 only, so bashrs must not also report SC2055 on the same line.

#![allow(clippy::unwrap_used)]

use bashrs::linter::rules::lint_shell;

#[test]
fn test_sc2055_not_reported_on_and_in_single_bracket() {
    let result = lint_shell("[ $a -eq 1 -a $b -eq 2 ]\n");
    assert!(
        result.diagnostics.iter().all(|d| d.code != "SC2055"),
        "SC2055 must not fire on [ a -a b ]: {:?}",
        result.diagnostics
    );
}

#[test]
fn test_sc2166_fires_once_on_and_in_single_bracket() {
    let src = "[ $a -eq 1 -a $b -eq 2 ]\n";
    let shell = lint_shell(src);
    assert_eq!(
        shell
            .diagnostics
            .iter()
            .filter(|d| d.code == "SC2166")
            .count(),
        1,
        "lint_shell: {:?}",
        shell.diagnostics
    );
    let path = std::path::Path::new("script.sh");
    let with_path = bashrs::linter::lint_shell_with_path(path, src);
    assert_eq!(
        with_path
            .diagnostics
            .iter()
            .filter(|d| d.code == "SC2166")
            .count(),
        1,
        "lint_shell_with_path: {:?}",
        with_path.diagnostics
    );
}
