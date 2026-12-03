//! Issue #718: subcommand `--help` also ends with one bare `paiml.com` line.

use assert_cmd::Command;

fn help_of(args: &[&str]) -> String {
    let out = Command::cargo_bin("bashrs")
        .unwrap()
        .args(args)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn assert_ends_with_one_paiml_line(text: &str, what: &str) {
    let last = text
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("");
    assert_eq!(
        last, "paiml.com",
        "{what}: last line must be paiml.com, got {last:?}"
    );
    let count = text.lines().filter(|l| *l == "paiml.com").count();
    assert_eq!(count, 1, "{what}: exactly one paiml.com line, got {count}");
}

#[test]
fn test_lint_help_ends_with_paiml_line_718() {
    assert_ends_with_one_paiml_line(&help_of(&["lint", "--help"]), "lint --help");
}

#[test]
fn test_coverage_help_ends_with_paiml_line_718() {
    assert_ends_with_one_paiml_line(&help_of(&["coverage", "--help"]), "coverage --help");
}

#[test]
fn test_nested_subcommand_help_ends_with_paiml_line_718() {
    assert_ends_with_one_paiml_line(
        &help_of(&["script", "comply", "--help"]),
        "script comply --help",
    );
}
