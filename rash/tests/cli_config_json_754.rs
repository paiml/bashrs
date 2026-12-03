// Regression test for paiml/bashrs#754: `config lint` and `config analyze --format json`
// interpolated the file path into a quoted JSON string without escaping, so a path with a
// double quote produced invalid JSON.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use tempfile::TempDir;

fn run_json(subcommand: &str) -> serde_json::Value {
    let dir = TempDir::new().expect("tempdir");
    let input = dir.path().join("a\"b.bashrc");
    fs::write(&input, "export EDITOR=vim\n").expect("write rc");

    // lint exits 1 when it finds issues; only the JSON on stdout matters here
    let out = assert_cmd::cargo_bin_cmd!("bashrs")
        .args(["config", subcommand])
        .arg(&input)
        .args(["--format", "json"])
        .output()
        .expect("run bashrs config");
    let stdout = String::from_utf8(out.stdout).expect("utf8 stdout");

    serde_json::from_str(&stdout)
        .unwrap_or_else(|e| panic!("{subcommand} --format json is not valid JSON ({e}):\n{stdout}"))
}

#[test]
fn test_754_config_lint_json_quoted_filename() {
    let json = run_json("lint");
    assert!(
        json["file"]
            .as_str()
            .is_some_and(|f| f.ends_with("a\"b.bashrc")),
        "file must round-trip the quoted name, got {}",
        json["file"]
    );
}

#[test]
fn test_754_config_analyze_json_quoted_filename() {
    let json = run_json("analyze");
    assert!(
        json["file"]
            .as_str()
            .is_some_and(|f| f.ends_with("a\"b.bashrc")),
        "file must round-trip the quoted name, got {}",
        json["file"]
    );
}
