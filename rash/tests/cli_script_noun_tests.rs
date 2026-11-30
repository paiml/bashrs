#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
#![allow(non_snake_case)]
// #681 script noun: `bashrs script comply|score` run the same handlers as `comply` and `score`.
// Uses assert_cmd (MANDATORY per CLAUDE.md).

use assert_cmd::Command;
use predicates::prelude::*;
use std::fs;
use tempfile::TempDir;

/// Create a bashrs command (MANDATORY pattern per CLAUDE.md)
#[allow(deprecated)]
fn bashrs_cmd() -> Command {
    assert_cmd::cargo_bin_cmd!("bashrs")
}

/// Temp project holding one script with a determinism violation.
fn create_violation_project() -> TempDir {
    let dir = TempDir::new().expect("Failed to create temp dir");
    fs::write(dir.path().join("f.sh"), "#!/bin/sh\necho $RANDOM\n").unwrap();
    dir
}

#[test]
fn test_SCRIPT_001_script_comply_check_matches_comply_check() {
    let dir = create_violation_project();
    let new = bashrs_cmd()
        .args(["script", "comply", "check", "--path"])
        .arg(dir.path())
        .args(["--format", "json"])
        .output()
        .expect("run script comply");
    let old = bashrs_cmd()
        .args(["comply", "check", "--path"])
        .arg(dir.path())
        .args(["--format", "json"])
        .output()
        .expect("run comply");
    assert_eq!(new.status.code(), old.status.code(), "exit codes differ");
    assert_eq!(new.stdout, old.stdout, "stdout bytes differ");
    assert!(!new.stdout.is_empty(), "script comply printed nothing");
}

#[test]
fn test_SCRIPT_002_script_score_matches_score() {
    let dir = create_violation_project();
    let file = dir.path().join("f.sh");
    let new = bashrs_cmd()
        .args(["script", "score"])
        .arg(&file)
        .args(["--format", "json"])
        .output()
        .expect("run script score");
    let old = bashrs_cmd()
        .arg("score")
        .arg(&file)
        .args(["--format", "json"])
        .output()
        .expect("run score");
    assert_eq!(new.status.code(), old.status.code(), "exit codes differ");
    assert_eq!(new.stdout, old.stdout, "stdout bytes differ");
    assert!(!new.stdout.is_empty(), "script score printed nothing");
}

#[test]
fn test_SCRIPT_003_script_help_lists_comply_and_score() {
    bashrs_cmd()
        .args(["script", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("comply"))
        .stdout(predicate::str::contains("score"));
}
