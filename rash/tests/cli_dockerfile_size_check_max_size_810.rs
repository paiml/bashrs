#![allow(deprecated)]
#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
// Regression tests for paiml/bashrs#810: a --max-size value that does not parse
// (for example 500KB, which has no unit bashrs knows) was silently dropped, so the
// check ran against the profile default. It must be reported as an error that names
// --max-size. A valid value still runs and prints its limit.

use std::fs;
use tempfile::TempDir;

fn size_check(max_size: &str) -> std::process::Output {
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join("Dockerfile");
    fs::write(&path, "FROM alpine:3.19\n").expect("write Dockerfile");
    assert_cmd::cargo_bin_cmd!("bashrs")
        .args(["dockerfile", "size-check"])
        .arg(&path)
        .args(["--max-size", max_size, "--strict"])
        .output()
        .expect("run bashrs")
}

#[test]
fn size_check_rejects_unknown_max_size_unit() {
    let out = size_check("500KB");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success(),
        "--max-size 500KB must fail, got success; stderr: {stderr}"
    );
    assert!(
        stderr.contains("--max-size"),
        "error must name --max-size, got stderr: {stderr}"
    );
}

#[test]
fn size_check_rejects_non_numeric_max_size() {
    let out = size_check("bigMB");
    assert!(
        !out.status.success(),
        "--max-size bigMB must fail, got success"
    );
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("--max-size"),
        "error must name --max-size"
    );
}

#[test]
fn size_check_accepts_valid_max_size() {
    let out = size_check("500MB");
    assert!(
        out.status.success(),
        "--max-size 500MB must still run, stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("0.50GB"),
        "500MB limit must print as 0.50GB"
    );
}
