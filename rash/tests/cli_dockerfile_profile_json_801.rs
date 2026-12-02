#![allow(deprecated)]
#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
// Regression test for paiml/bashrs#801: with no Docker daemon, the two
// "Docker daemon not available" notices were printed to stdout before the
// JSON report, so stdout was not one JSON document. The notices belong on
// stderr; the report alone belongs on stdout.

use std::fs;
use tempfile::TempDir;

#[test]
fn test_issue_801_profile_json_stdout_is_one_document_without_docker() {
    let dir = TempDir::new().expect("tempdir");
    let dockerfile = dir.path().join("Dockerfile");
    fs::write(&dockerfile, "FROM alpine:3.19\nRUN echo hi\n").expect("write Dockerfile");
    // An empty PATH makes the docker daemon unavailable for the child process.
    let empty_path = TempDir::new().expect("empty path dir");

    let output = assert_cmd::cargo_bin_cmd!("bashrs")
        .args(["dockerfile", "profile"])
        .arg(&dockerfile)
        .args(["--format", "json"])
        .env("PATH", empty_path.path())
        .output()
        .expect("run bashrs");

    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();

    assert!(
        serde_json::from_str::<serde_json::Value>(stdout.trim()).is_ok(),
        "stdout must be exactly one JSON document, got: {stdout}"
    );
    assert!(
        !stdout.contains("Docker daemon not available"),
        "Docker notice leaked to stdout: {stdout}"
    );
    assert!(
        stderr.contains("Docker daemon not available"),
        "Docker notice must be on stderr, got stderr: {stderr}"
    );
}
