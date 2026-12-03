#![allow(deprecated)]
#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
// Regression tests for paiml/bashrs#799: `dockerfile full-validate --format json`
// printed a constant "passed": true, even when its own size check was over the
// platform limit. The JSON must agree with the human and markdown reports.

use std::fs;
use tempfile::TempDir;

fn full_validate_json(dockerfile: &str) -> String {
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join("Dockerfile");
    fs::write(&path, dockerfile).expect("write Dockerfile");
    let output = assert_cmd::cargo_bin_cmd!("bashrs")
        .args(["dockerfile", "full-validate"])
        .arg(&path)
        .args(["--profile", "coursera", "--size-check", "--format", "json"])
        .output()
        .expect("run bashrs");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn test_issue_799_full_validate_json_passed_false_over_size() {
    // 8.5GB base plus three pip installs of torch: far over the Coursera limit.
    let out = full_validate_json(
        "FROM nvidia/cuda:12.0-devel-ubuntu22.04\n\
         RUN pip install torch\n\
         RUN pip install torch\n\
         RUN pip install torch\n",
    );
    assert!(
        out.contains("\"within_limit\": false"),
        "fixture must be over the limit, got: {out}"
    );
    assert!(
        out.contains("\"passed\": false"),
        "over-limit size must make passed false, got: {out}"
    );
}

#[test]
fn test_issue_799_full_validate_json_passed_true_within_size() {
    let out = full_validate_json("FROM alpine:3.19\n");
    assert!(
        out.contains("\"within_limit\": true"),
        "fixture must be within the limit, got: {out}"
    );
    assert!(
        out.contains("\"passed\": true"),
        "a clean, within-limit report must stay passed, got: {out}"
    );
}
