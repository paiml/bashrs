#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
// #784: a --min failure must still write the report, and still exit non-zero.
// Uses assert_cmd (MANDATORY per CLAUDE.md)

use assert_cmd::Command;
use std::fs;
use tempfile::TempDir;

#[allow(deprecated)]
fn bashrs_cmd() -> Command {
    assert_cmd::cargo_bin_cmd!("bashrs")
}

#[test]
fn coverage_min_failure_still_writes_report() {
    let dir = TempDir::new().expect("temp dir");
    let script = dir.path().join("a.sh");
    // An untested function keeps line coverage below 100%.
    fs::write(
        &script,
        "#!/bin/sh\ntest_add() {\n  echo ok\n}\nadd() {\n  echo add\n}\n",
    )
    .unwrap();
    let report = dir.path().join("c.html");

    let out = bashrs_cmd()
        .arg("coverage")
        .arg(&script)
        .arg("--min")
        .arg("100")
        .arg("--format")
        .arg("html")
        .arg("--output")
        .arg(&report)
        .output()
        .expect("run bashrs coverage");

    assert!(!out.status.success(), "below --min must exit non-zero");
    let html = fs::read_to_string(&report).expect("--min failure must still write the report");
    assert!(
        html.contains("Coverage Report"),
        "report must be complete, got:\n{html}"
    );
}
