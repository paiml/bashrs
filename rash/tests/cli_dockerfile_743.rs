// Regression test for paiml/bashrs#743: `dockerfile purify --dry-run` printed the fixed text
// "Would add USER directive" for every input, whatever it would change.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use tempfile::TempDir;

fn dry_run_stdout(source: &str) -> String {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("Dockerfile");
    std::fs::write(&file, source).unwrap();
    let out = assert_cmd::cargo_bin_cmd!("bashrs")
        .args(["dockerfile", "purify"])
        .arg(&file)
        .arg("--dry-run")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "dry-run must succeed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn test_743_dry_run_clean_file_reports_no_changes() {
    let stdout = dry_run_stdout("FROM scratch\nUSER appuser\nCOPY a /a\n");
    assert!(
        stdout.contains("No changes"),
        "a file purify leaves alone must say so, stdout:\n{stdout}"
    );
    assert!(
        !stdout.contains("Would add USER directive"),
        "dry-run must not print the fixed text, stdout:\n{stdout}"
    );
}

#[test]
fn test_743_dry_run_lists_the_added_user_line() {
    let stdout = dry_run_stdout("FROM debian:12-slim\nCOPY a /a\nCMD [\"sh\"]\n");
    assert!(
        stdout
            .lines()
            .any(|l| l.starts_with("+ ") && l.contains("USER")),
        "dry-run must list the added USER line with a + prefix, stdout:\n{stdout}"
    );
    assert!(
        !stdout.contains("Would add USER directive"),
        "dry-run must not print the fixed text, stdout:\n{stdout}"
    );
}
