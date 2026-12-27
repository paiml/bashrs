#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
#![allow(non_snake_case)]
// bashrs#790: `playbook` runs no step, so it must not claim execution.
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
fn test_PLAYBOOK_RUN_001_no_format_claims_execution() {
    let (_dir, path) = valid_playbook();
    for format in ["human", "json", "junit"] {
        let mut bashrs = bashrs_cmd();
        let command = bashrs.arg("playbook").arg(&path).args(["--format", format]);
        let output = command.assert().success().get_output().stdout.clone();
        let text = String::from_utf8(output).unwrap().to_lowercase();
        assert!(!text.contains("execute"), "{format}: {text}");
    }
}
