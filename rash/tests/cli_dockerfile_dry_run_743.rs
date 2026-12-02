#![allow(deprecated)]
#![allow(clippy::unwrap_used)] // Tests can use unwrap() for simplicity
#![allow(clippy::expect_used)] // Tests can use expect() for simplicity
//! #743: `dockerfile purify --dry-run` reports what would change, not a fixed line.

use assert_cmd::Command;
use std::fs;
use tempfile::TempDir;

#[allow(deprecated)]
fn bashrs_cmd() -> Command {
    assert_cmd::cargo_bin_cmd!("bashrs")
}

#[test]
fn purify_dry_run_clean_file() {
    let dir = TempDir::new().unwrap();
    let input = dir.path().join("Dockerfile");
    let source = "FROM scratch\nCOPY a /a\n";
    fs::write(&input, source).unwrap();

    let out = bashrs_cmd()
        .arg("dockerfile")
        .arg("purify")
        .arg(&input)
        .arg("--dry-run")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let stdout = String::from_utf8_lossy(&out);

    assert!(
        !stdout.contains("Would add USER directive"),
        "dry-run must not print the fixed text: {stdout}"
    );
    assert_eq!(
        fs::read_to_string(&input).unwrap(),
        source,
        "dry-run must not change the input"
    );
}

#[test]
fn purify_dry_run_lists_the_changed_lines() {
    let dir = TempDir::new().unwrap();
    let input = dir.path().join("Dockerfile");
    fs::write(
        &input,
        "FROM debian:12-slim\nWORKDIR /app\nCOPY app.py /app/\nCMD [\"python3\", \"app.py\"]\n",
    )
    .unwrap();

    let out = bashrs_cmd()
        .arg("dockerfile")
        .arg("purify")
        .arg(&input)
        .arg("--dry-run")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let stdout = String::from_utf8_lossy(&out);

    assert!(
        stdout.contains("+ USER appuser"),
        "dry-run must show the added USER line: {stdout}"
    );
    assert!(
        !stdout.contains("No changes"),
        "a file that changes must not report no changes: {stdout}"
    );
}
