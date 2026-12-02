//! `bashrs score` on a `Dockerfile.<suffix>` name is scored as a Dockerfile,
//! the same classification `safety-check` already applies (paiml/bashrs#797).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use assert_cmd::Command;
use serde_json::Value;

const DOCKERFILE: &str = "FROM alpine:3.19\nRUN apk add --no-cache curl\nCMD [\"sh\"]\n";

fn score_json(file_name: &str) -> Value {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(file_name);
    std::fs::write(&path, DOCKERFILE).unwrap();
    let out = Command::cargo_bin("bashrs")
        .unwrap()
        .args(["score", path.to_str().unwrap(), "--format", "json"])
        .output()
        .unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("not JSON ({e}): {text}"))
}

#[test]
fn test_797_score_dockerfile_suffix_dev_scored_as_dockerfile() {
    let v = score_json("Dockerfile.dev");
    assert!(
        v["dimensions"]["layer_optimization"].is_number(),
        "Dockerfile.dev must get the Dockerfile score (dimensions.layer_optimization), got {v}"
    );
}

#[test]
fn test_797_score_shell_script_not_dockerfile_scored() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("build.sh");
    std::fs::write(&path, "#!/bin/sh\necho hi\n").unwrap();
    let out = Command::cargo_bin("bashrs")
        .unwrap()
        .args(["score", path.to_str().unwrap(), "--format", "json"])
        .output()
        .unwrap();
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        v["dimensions"]["layer_optimization"].is_null(),
        "a .sh script must not get the Dockerfile score, got {v}"
    );
}
