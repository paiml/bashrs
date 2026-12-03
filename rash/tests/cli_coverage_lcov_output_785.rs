#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
// #785: `coverage --format lcov -o FILE` must write the LCOV report to FILE.
// Uses assert_cmd (MANDATORY per CLAUDE.md)

use assert_cmd::Command;
use std::fs;
use tempfile::TempDir;

#[allow(deprecated)]
fn bashrs_cmd() -> Command {
    assert_cmd::cargo_bin_cmd!("bashrs")
}

#[test]
fn coverage_lcov_honours_output() {
    let dir = TempDir::new().expect("temp dir");
    let script = dir.path().join("a.sh");
    fs::write(&script, "#!/bin/sh\ntest_add() {\n  echo ok\n}\n").unwrap();
    let report = dir.path().join("lcov.info");

    bashrs_cmd()
        .arg("coverage")
        .arg(&script)
        .arg("--format")
        .arg("lcov")
        .arg("--output")
        .arg(&report)
        .assert()
        .success();

    let written = fs::read_to_string(&report).expect("--format lcov --output must create the file");
    assert!(
        written.lines().any(|l| l == "end_of_record"),
        "LCOV file must end its record, got:\n{written}"
    );
}
