#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
#![allow(non_snake_case)]
// bashrs#790: `playbook --run` (without --dry-run) runs no step, so it must not claim execution.
// Uses assert_cmd (MANDATORY per CLAUDE.md).

use assert_cmd::Command;
use std::fs;
use tempfile::TempDir;

/// Create a bashrs command (MANDATORY pattern per CLAUDE.md)
#[allow(deprecated)]
fn bashrs_cmd() -> Command {
    assert_cmd::cargo_bin_cmd!("bashrs")
}

fn valid_playbook() -> (TempDir, std::path::PathBuf) {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("p.yaml");
    fs::write(
        &path,
        "version: \"1.0\"\nmachine:\n  id: deploy\n  initial: setup\n",
    )
    .unwrap();
    (dir, path)
}

#[test]
fn test_PLAYBOOK_RUN_001_run_does_not_claim_execution() {
    let (_dir, path) = valid_playbook();
    let out = bashrs_cmd()
        .args(["playbook"])
        .arg(&path)
        .arg("--run")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        !out.status.success(),
        "--run must not succeed when no step runs"
    );
    assert!(
        !stdout.contains("Playbook executed successfully"),
        "no run is reported when no step ran: {stdout}"
    );
}

#[test]
fn test_PLAYBOOK_RUN_002_json_run_does_not_claim_execute_mode() {
    let (_dir, path) = valid_playbook();
    let out = bashrs_cmd()
        .args(["playbook"])
        .arg(&path)
        .args(["--run", "--format", "json"])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        !out.status.success(),
        "--run --format json must not succeed"
    );
    assert!(
        !stdout.contains("\"mode\": \"execute\""),
        "JSON must not report an execute mode: {stdout}"
    );
    assert!(!stdout.contains("\"status\": \"success\""), "{stdout}");
}

#[test]
fn test_PLAYBOOK_RUN_003_dry_run_still_works() {
    let (_dir, path) = valid_playbook();
    bashrs_cmd()
        .args(["playbook"])
        .arg(&path)
        .args(["--run", "--dry-run"])
        .assert()
        .success();
}
