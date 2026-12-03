//! Issue #718: root `bashrs --help` and `bashrs --version` end with one bare `paiml.com` line.

use assert_cmd::Command;

fn run(flag: &str) -> String {
    let out = Command::cargo_bin("bashrs")
        .unwrap()
        .arg(flag)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn assert_ends_with_one_paiml_line(text: &str, flag: &str) {
    let last = text
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("");
    assert_eq!(
        last, "paiml.com",
        "{flag}: last line must be paiml.com, got {last:?}"
    );
    let count = text.lines().filter(|l| *l == "paiml.com").count();
    assert_eq!(count, 1, "{flag}: exactly one paiml.com line, got {count}");
}

#[test]
fn test_root_help_ends_with_paiml_line_718() {
    assert_ends_with_one_paiml_line(&run("--help"), "--help");
}

#[test]
fn test_root_version_ends_with_paiml_line_718() {
    let out = run("--version");
    assert_ends_with_one_paiml_line(&out, "--version");
    let first = out.lines().next().unwrap_or("");
    assert!(
        first.starts_with(&format!("bashrs {}", env!("CARGO_PKG_VERSION"))),
        "version line lost: {first:?}"
    );
}
