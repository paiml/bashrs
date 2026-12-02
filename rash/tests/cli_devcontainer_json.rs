//! `bashrs devcontainer validate --format json --lint-dockerfile` must never
//! print two concatenated JSON documents (paiml/bashrs#798).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use assert_cmd::Command;
use serde_json::Value;

const DEVCONTAINER: &str =
    r#"{"name":"t","image":"ubuntu:22.04","build":{"dockerfile":"Dockerfile"}}"#;

#[test]
fn test_798_devcontainer_json_never_prints_two_documents() {
    let dir = tempfile::tempdir().unwrap();
    let dc_dir = dir.path().join(".devcontainer");
    std::fs::create_dir_all(&dc_dir).unwrap();
    std::fs::write(dc_dir.join("devcontainer.json"), DEVCONTAINER).unwrap();
    std::fs::write(dc_dir.join("Dockerfile"), "FROM alpine:3.19\n").unwrap();

    let out = Command::cargo_bin("bashrs")
        .unwrap()
        .args([
            "devcontainer",
            "validate",
            dir.path().to_str().unwrap(),
            "--format",
            "json",
            "--lint-dockerfile",
        ])
        .output()
        .unwrap();

    // Either exactly one JSON document, or a refusal on stderr with no stdout.
    // An empty stdout with no refusal means the command never validated anything.
    let docs = serde_json::Deserializer::from_slice(&out.stdout)
        .into_iter::<Value>()
        .map(|r| {
            r.unwrap_or_else(|e| {
                panic!(
                    "stdout not JSON ({e}): {}",
                    String::from_utf8_lossy(&out.stdout)
                )
            })
        })
        .count();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        docs == 1
            || (docs == 0 && stderr.contains("--lint-dockerfile supports only --format human")),
        "stdout must be one JSON document or a refusal: docs={docs}, stdout={}, stderr={stderr}",
        String::from_utf8_lossy(&out.stdout)
    );
}
