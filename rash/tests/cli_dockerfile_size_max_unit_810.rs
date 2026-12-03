#![allow(deprecated)]
#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
// Regression test for paiml/bashrs#810: a --max-size value with an unknown unit (500KB)
// was silently dropped by parse_size_limit, so the standard profile skipped the limit
// check and the run passed. A mistyped limit must be reported, naming --max-size.

use std::fs;
use tempfile::TempDir;

fn size_check_run(max_size: &str, extra: &[&str]) -> std::process::Output {
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join("Dockerfile");
    fs::write(&path, "FROM alpine:3.19\n").expect("write Dockerfile");
    assert_cmd::cargo_bin_cmd!("bashrs")
        .args(["dockerfile", "size-check"])
        .arg(&path)
        .args(["--max-size", max_size])
        .args(extra)
        .output()
        .expect("run bashrs")
}

#[test]
fn test_issue_810_size_check_rejects_unknown_max_size_unit() {
    let output = size_check_run("500KB", &["--strict"]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success(),
        "a --max-size with an unknown unit must fail the run, stdout+stderr: {}{}",
        String::from_utf8_lossy(&output.stdout),
        stderr
    );
    assert!(
        stderr.contains("--max-size"),
        "the error must name --max-size, got stderr: {stderr}"
    );
}

#[test]
fn test_issue_810_size_check_rejects_non_numeric_max_size() {
    let output = size_check_run("bigMB", &["--strict"]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success() && stderr.contains("--max-size"),
        "a non-numeric --max-size must be reported, stderr: {stderr}"
    );
}

#[test]
fn test_issue_810_size_check_accepts_valid_max_size() {
    let output = size_check_run("500MB", &[]);
    assert!(
        output.status.success(),
        "a valid 500MB limit must not be refused, stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn test_issue_810_size_check_rejects_limit_that_saturates_u64() {
    let output = size_check_run("1e30GB", &["--strict"]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success() && stderr.contains("--max-size"),
        "a --max-size beyond u64 bytes must be refused, not saturated, stderr: {stderr}"
    );
}
