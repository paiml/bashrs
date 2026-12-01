#![allow(deprecated)]
#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
// Regression tests for paiml/bashrs#803: `dockerfile lint --rules` must trim
// whitespace around comma-separated rule IDs. Before the fix, "A, B" dropped B.

use std::fs;
use tempfile::TempDir;

/// Dockerfile that trips DOCKER002 (`:latest` tag) and DOCKER003 (apt without cleanup).
const TRIGGERING_DOCKERFILE: &str = "FROM ubuntu:latest\nRUN apt-get install -y curl\n";

fn lint_with_rules(rules: &str) -> String {
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join("Dockerfile");
    fs::write(&path, TRIGGERING_DOCKERFILE).expect("write Dockerfile");
    let output = assert_cmd::cargo_bin_cmd!("bashrs")
        .args(["dockerfile", "lint", "--rules", rules])
        .arg(&path)
        .output()
        .expect("run bashrs");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn test_issue_803_rules_filter_space_after_comma_keeps_second_rule() {
    let out = lint_with_rules("DOCKER002, DOCKER003");
    assert!(out.contains("[DOCKER002]"), "first rule dropped: {out}");
    assert!(
        out.contains("[DOCKER003]"),
        "rule after ', ' was dropped: {out}"
    );
}

#[test]
fn test_issue_803_rules_filter_no_space_still_works() {
    let out = lint_with_rules("DOCKER002,DOCKER003");
    assert!(out.contains("[DOCKER002]"), "{out}");
    assert!(out.contains("[DOCKER003]"), "{out}");
}

#[test]
fn test_issue_803_rules_filter_still_excludes_unlisted_rules() {
    let out = lint_with_rules("DOCKER003,  ");
    assert!(out.contains("[DOCKER003]"), "{out}");
    assert!(
        !out.contains("[DOCKER002]"),
        "unlisted rule leaked through the filter: {out}"
    );
}
