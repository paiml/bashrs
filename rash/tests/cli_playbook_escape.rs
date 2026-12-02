// Regression test for paiml/bashrs#791: `playbook --format json|junit` interpolated the
// machine id and path into hand-written output, so quotes and ampersands broke both formats.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use tempfile::TempDir;

const PLAYBOOK: &str = "version: \"1.0\"\nmachine:\n  id: a\"b&c\n  initial: start\n";

fn write_playbook() -> (TempDir, std::path::PathBuf) {
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join("pb.yaml");
    fs::write(&path, PLAYBOOK).expect("write playbook");
    (dir, path)
}

#[test]
fn test_791_playbook_json_and_junit_escape_the_machine_id() {
    let (_dir, path) = write_playbook();

    let json_out = assert_cmd::cargo_bin_cmd!("bashrs")
        .args(["playbook"])
        .arg(&path)
        .args(["--format", "json"])
        .output()
        .expect("run bashrs playbook json");
    let stdout = String::from_utf8(json_out.stdout).expect("utf8");
    let parsed: serde_json::Value =
        serde_json::from_str(&stdout).expect("playbook --format json must be valid JSON");
    assert_eq!(parsed["machine_id"], "a\"b&c");

    let junit_out = assert_cmd::cargo_bin_cmd!("bashrs")
        .args(["playbook"])
        .arg(&path)
        .args(["--format", "junit"])
        .output()
        .expect("run bashrs playbook junit");
    let xml = String::from_utf8(junit_out.stdout).expect("utf8");
    assert!(
        xml.contains("name=\"a&quot;b&amp;c\""),
        "junit testsuite name must be XML-escaped, got:\n{xml}"
    );
}
