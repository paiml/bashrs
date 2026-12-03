#![allow(deprecated)]
#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
// Regression test for paiml/bashrs#801: with no Docker daemon, `dockerfile profile
// --format json` printed its two notice lines to stdout ahead of the JSON document,
// so stdout was not parseable JSON. The notice belongs on stderr.

use std::fs;
use tempfile::TempDir;

#[test]
fn test_issue_801_profile_json_stdout_parses_without_docker() {
    let dir = TempDir::new().expect("tempdir");
    let dockerfile = dir.path().join("Dockerfile");
    fs::write(&dockerfile, "FROM alpine:3.19\nRUN echo hi\n").expect("write Dockerfile");
    // An empty PATH makes the docker binary unfindable, so the daemon check fails.
    let empty_bin = TempDir::new().expect("empty bin dir");

    let output = assert_cmd::cargo_bin_cmd!("bashrs")
        .env("PATH", empty_bin.path())
        .args(["dockerfile", "profile"])
        .arg(&dockerfile)
        .args(["--format", "json"])
        .output()
        .expect("run bashrs");

    let stdout = String::from_utf8_lossy(&output.stdout);
    let parsed: Result<serde_json::Value, _> = serde_json::from_str(&stdout);
    assert!(
        parsed.is_ok(),
        "stdout must be one JSON document, got: {stdout}"
    );
    assert!(
        !stdout.contains("Docker daemon not available"),
        "daemon notice leaked to stdout: {stdout}"
    );
}
