#![allow(deprecated)]
#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
// Regression test for paiml/bashrs#776: format dropped the final newline, and --check
// compared trimmed text, so a file differing only in surrounding blank lines passed.

use std::fs;
use tempfile::TempDir;

fn write_script(dir: &TempDir, body: &str) -> std::path::PathBuf {
    let path = dir.path().join("script.sh");
    fs::write(&path, body).expect("write script");
    path
}

#[test]
fn test_776_format_writes_final_newline() {
    let dir = TempDir::new().expect("tempdir");
    let input = write_script(&dir, "x=1\n");
    let out = dir.path().join("out.sh");
    assert_cmd::cargo_bin_cmd!("bashrs")
        .args(["format"])
        .arg(&input)
        .arg("-o")
        .arg(&out)
        .assert()
        .success();
    let written = fs::read_to_string(&out).expect("read output");
    assert_eq!(
        written, "x=1\n",
        "formatted file must end in exactly one newline"
    );
}

#[test]
fn test_776_format_check_fails_on_surrounding_blank_lines() {
    let dir = TempDir::new().expect("tempdir");
    let input = write_script(&dir, "\n\nx=1\n\n\n");
    assert_cmd::cargo_bin_cmd!("bashrs")
        .args(["format", "--check"])
        .arg(&input)
        .assert()
        .failure();
}
