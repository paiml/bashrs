#![allow(deprecated)]
#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
// Regression test for paiml/bashrs#798: `devcontainer validate --format json
// --lint-dockerfile` wrote the devcontainer report and then a second, Dockerfile
// report, so stdout was two concatenated JSON documents. The combination must be
// refused before any output, so stdout is empty and never two documents.

use std::fs;
use tempfile::TempDir;

#[test]
fn devcontainer_json_never_prints_two_documents() {
    let dir = TempDir::new().expect("tempdir");
    let dc = dir.path().join(".devcontainer");
    fs::create_dir_all(&dc).expect("mkdir .devcontainer");
    fs::write(
        dc.join("devcontainer.json"),
        "{\n  \"name\": \"t\",\n  \"build\": { \"dockerfile\": \"Dockerfile\" }\n}\n",
    )
    .expect("write devcontainer.json");
    fs::write(dc.join("Dockerfile"), "FROM alpine:3.19\nRUN echo hi\n").expect("write Dockerfile");

    let run = assert_cmd::cargo_bin_cmd!("bashrs")
        .args(["devcontainer", "validate"])
        .arg(dir.path())
        .args(["--format", "json", "--lint-dockerfile"])
        .output()
        .expect("run bashrs devcontainer validate");

    let stdout = String::from_utf8_lossy(&run.stdout);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(
        !run.status.success(),
        "json with --lint-dockerfile must be refused, got success"
    );
    assert!(
        stderr.contains("--lint-dockerfile supports only --format human"),
        "stderr must name the refusal, got: {stderr}"
    );
    assert!(
        stdout.trim().is_empty(),
        "refusal must come before any output, got stdout: {stdout}"
    );
}
