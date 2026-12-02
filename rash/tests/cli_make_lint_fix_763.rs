// Regression test for paiml/bashrs#763: `make lint --fix -o FILE` wrote no file when no
// diagnostic had a fix. FILE must always be created with the input text.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use tempfile::TempDir;

#[test]
fn test_763_make_lint_fix_output_written_without_fixes() {
    let dir = TempDir::new().expect("tempdir");
    let input = dir.path().join("Makefile");
    let out = dir.path().join("out.mk");
    // Zero lint findings, so nothing is fixable and the no-fix branch runs.
    let clean = ".PHONY: all\nall:\n\t@echo ok\n";
    fs::write(&input, clean).expect("write makefile");

    // The exit status depends on lint findings; only the output file is asserted.
    let _ = assert_cmd::cargo_bin_cmd!("bashrs")
        .args(["make", "lint"])
        .arg(&input)
        .args(["--fix", "-o"])
        .arg(&out)
        .output()
        .expect("run bashrs");

    assert!(
        out.exists(),
        "make lint --fix -o must create the output file"
    );
    assert_eq!(fs::read_to_string(&out).expect("read output"), clean);
}
