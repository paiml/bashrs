// Regression test for paiml/bashrs#757: `make parse --format json` printed the Rust Debug form,
// not JSON. The output must parse as JSON and name the parsed targets.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use tempfile::TempDir;

#[test]
fn test_757_make_parse_format_json_is_json() {
    let dir = TempDir::new().expect("tempdir");
    let input = dir.path().join("Makefile");
    fs::write(&input, "build:\n\techo hi\n").expect("write makefile");

    let out = assert_cmd::cargo_bin_cmd!("bashrs")
        .args(["make", "parse"])
        .arg(&input)
        .args(["--format", "json"])
        .output()
        .expect("run bashrs make parse");
    let stdout = String::from_utf8(out.stdout).expect("utf8 stdout");

    let parsed: serde_json::Value =
        serde_json::from_str(&stdout).expect("make parse --format json must be valid JSON");
    assert!(
        stdout.contains("build"),
        "JSON must contain the target name:\n{stdout}"
    );
    assert!(parsed.get("items").is_some(), "top level must carry items");
}
