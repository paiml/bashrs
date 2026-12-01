#![allow(deprecated)]
#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
// Regression tests for paiml/bashrs#802: size limits were printed with {:.0},
// so a 500MB limit showed as "0GB" and Coursera's 10.74GB as "11GB".
// Limit values and comparisons are unchanged; only the printed precision moves.

use std::fs;
use tempfile::TempDir;

fn size_check_stdout(max_size: &str) -> String {
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join("Dockerfile");
    fs::write(&path, "FROM alpine:3.19\n").expect("write Dockerfile");
    let output = assert_cmd::cargo_bin_cmd!("bashrs")
        .args(["dockerfile", "size-check"])
        .arg(&path)
        .args(["--max-size", max_size])
        .output()
        .expect("run bashrs");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn test_issue_802_size_check_prints_half_gb_limit() {
    let out = size_check_stdout("500MB");
    assert!(
        out.contains("0.50GB"),
        "500MB limit must print as 0.50GB, got: {out}"
    );
    assert!(
        !out.contains("(limit: 0GB)") && !out.contains("/ 0GB"),
        "limit printed as whole GB: {out}"
    );
}

#[test]
fn test_issue_802_size_check_prints_two_decimals_for_whole_gb_limit() {
    let out = size_check_stdout("4GB");
    assert!(
        out.contains("4.00GB"),
        "4GB limit must print with two decimals, got: {out}"
    );
}
