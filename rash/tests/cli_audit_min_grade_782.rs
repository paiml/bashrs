#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
// #782: an unknown --min-grade value must be an error, not a silent pass.
// Uses assert_cmd (MANDATORY per CLAUDE.md)

use assert_cmd::Command;
use std::fs;
use tempfile::TempDir;

#[allow(deprecated)]
fn bashrs_cmd() -> Command {
    assert_cmd::cargo_bin_cmd!("bashrs")
}

#[test]
fn audit_rejects_unknown_min_grade() {
    let dir = TempDir::new().expect("temp dir");
    let script = dir.path().join("a.sh");
    fs::write(&script, "#!/bin/sh\necho hello\n").unwrap();

    let out = bashrs_cmd()
        .arg("audit")
        .arg(&script)
        .arg("--min-grade")
        .arg("Z")
        .output()
        .expect("run bashrs audit");
    let stderr = String::from_utf8_lossy(&out.stderr);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let all = format!("{stdout}{stderr}");

    assert!(
        !out.status.success(),
        "unknown --min-grade Z must exit non-zero, got success:\n{all}"
    );
    assert!(all.contains('Z'), "message must name the bad value:\n{all}");
    assert!(
        all.contains("A+"),
        "message must list the accepted grades:\n{all}"
    );
}
