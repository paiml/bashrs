// Regression test for the #758 review: an all-empty `--rules` filter such as "" or "," made
// parse_rule_filter return no codes, so `make lint` dropped every finding and reported clean.
// An empty filter must not hide findings.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use tempfile::TempDir;

const MAKEFILE: &str = "SOURCES = $(wildcard src/*.c)\n\nbuild:\n\techo hi\n";

fn lint_stdout_with_rules(rules: &str) -> String {
    let dir = TempDir::new().expect("tempdir");
    let input = dir.path().join("Makefile");
    fs::write(&input, MAKEFILE).expect("write makefile");

    let out = assert_cmd::cargo_bin_cmd!("bashrs")
        .args(["make", "lint"])
        .arg(&input)
        .args(["--rules", rules])
        .output()
        .expect("run bashrs make lint");
    String::from_utf8(out.stdout).expect("utf8 stdout")
}

#[test]
fn test_758_empty_rules_filter_keeps_findings() {
    let stdout = lint_stdout_with_rules("");
    assert!(
        stdout.contains("MAKE001"),
        "--rules \"\" must not hide findings:\n{stdout}"
    );
}

#[test]
fn test_758_comma_only_rules_filter_keeps_findings() {
    let stdout = lint_stdout_with_rules(",");
    assert!(
        stdout.contains("MAKE001"),
        "--rules \",\" must not hide findings:\n{stdout}"
    );
}
