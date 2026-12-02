// Regression test for paiml/bashrs#753: `config purify --dry-run` with `--output` wrote the
// output file. --dry-run must never write a file.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use tempfile::TempDir;

#[test]
fn test_753_config_dry_run_with_output_writes_nothing() {
    let dir = TempDir::new().expect("tempdir");
    let input = dir.path().join("rc");
    let output = dir.path().join("out");
    fs::write(&input, "alias ll='ls -l'\n").expect("write rc");

    let out = assert_cmd::cargo_bin_cmd!("bashrs")
        .args(["config", "purify"])
        .arg(&input)
        .arg("--dry-run")
        .arg("-o")
        .arg(&output)
        .output()
        .expect("run bashrs config purify");
    let stdout = String::from_utf8(out.stdout).expect("utf8 stdout");

    assert!(!output.exists(), "--dry-run must not write the output file");
    assert!(
        stdout.contains("Preview of changes"),
        "--dry-run must print the preview:\n{stdout}"
    );
}
