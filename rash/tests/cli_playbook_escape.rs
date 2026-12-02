#![allow(deprecated)]
#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
// Regression test for paiml/bashrs#791: `playbook --format json` and
// `--format junit` interpolated the machine id into hand-written output, so a
// quote or ampersand in the id produced malformed JSON and XML.

use std::fs;
use tempfile::TempDir;

fn run_playbook(format: &str) -> String {
    let dir = TempDir::new().expect("tempdir");
    let playbook = dir.path().join("playbook.yaml");
    fs::write(
        &playbook,
        "version: \"1.0\"\nmachine:\n  id: a\"b&c\n  initial: start\n",
    )
    .expect("write playbook");

    let output = assert_cmd::cargo_bin_cmd!("bashrs")
        .args(["playbook"])
        .arg(&playbook)
        .args(["--format", format])
        .output()
        .expect("run bashrs");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn test_issue_791_playbook_json_escapes_machine_id() {
    let stdout = run_playbook("json");
    let doc: serde_json::Value = serde_json::from_str(stdout.trim())
        .unwrap_or_else(|e| panic!("stdout must be one JSON document ({e}): {stdout}"));
    assert_eq!(
        doc["machine_id"], "a\"b&c",
        "machine_id must round-trip: {stdout}"
    );
}

#[test]
fn test_issue_791_playbook_junit_escapes_machine_id() {
    let stdout = run_playbook("junit");
    assert!(
        stdout.contains("name=\"a&quot;b&amp;c\""),
        "junit testsuite name must be XML-escaped, got: {stdout}"
    );
}
