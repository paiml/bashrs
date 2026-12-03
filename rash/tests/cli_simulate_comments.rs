#![allow(deprecated)]
#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
// Regression test for paiml/bashrs#793: simulate_count_nondet matched patterns on every
// line, comments included, so a script that only names $RANDOM in a comment was reported
// as non-deterministic.

use std::fs;
use tempfile::TempDir;

fn simulate_json(script: &str) -> serde_json::Value {
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join("script.sh");
    fs::write(&path, script).expect("write script");
    let output = assert_cmd::cargo_bin_cmd!("bashrs")
        .args(["simulate"])
        .arg(&path)
        .args(["--format", "json"])
        .output()
        .expect("run bashrs");
    assert!(
        output.status.success(),
        "simulate failed, stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("simulate --format json must be JSON")
}

#[test]
fn test_793_simulate_ignores_patterns_in_full_line_comment() {
    let json = simulate_json("#!/bin/sh\n# never use $RANDOM or mktemp\necho ok\n");
    assert_eq!(json["nondeterministic_patterns"], 0, "got: {json}");
    assert_eq!(json["is_deterministic"], true, "got: {json}");
}

#[test]
fn test_793_simulate_ignores_patterns_in_trailing_comment() {
    let json = simulate_json("#!/bin/sh\necho ok # avoid $RANDOM\n");
    assert_eq!(json["nondeterministic_patterns"], 0, "got: {json}");
}

#[test]
fn test_793_simulate_still_counts_real_random_use() {
    let json = simulate_json("#!/bin/sh\necho $RANDOM\n");
    assert_eq!(json["nondeterministic_patterns"], 1, "got: {json}");
    assert_eq!(json["is_deterministic"], false, "got: {json}");
}

#[test]
fn test_793_simulate_hash_inside_quotes_is_not_a_comment() {
    let json = simulate_json("#!/bin/sh\necho \"# $RANDOM\"\n");
    assert_eq!(json["nondeterministic_patterns"], 1, "got: {json}");
}

#[test]
fn test_793_simulate_escaped_quote_does_not_close_string() {
    // `\"` inside double quotes is a literal quote, so `# $RANDOM` is still inside the string
    let json = simulate_json("#!/bin/sh\necho \"a\\\" # $RANDOM\"\n");
    assert_eq!(json["nondeterministic_patterns"], 1, "got: {json}");
}

#[test]
fn test_793_simulate_hash_line_inside_multiline_string_is_not_a_comment() {
    // a line starting with `#` inside a quoted string that spans lines is string text
    let json = simulate_json("#!/bin/sh\necho \"start\n# $RANDOM\nend\"\n");
    assert_eq!(json["nondeterministic_patterns"], 1, "got: {json}");
}
