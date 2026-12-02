#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
// #796: `bashrs init` must never replace an existing project file.
// Uses assert_cmd (MANDATORY per CLAUDE.md)

use assert_cmd::Command;
use std::fs;
use tempfile::TempDir;

#[allow(deprecated)]
fn bashrs_cmd() -> Command {
    assert_cmd::cargo_bin_cmd!("bashrs")
}

#[test]
fn init_keeps_an_existing_cargo_toml() {
    let dir = TempDir::new().expect("temp dir");
    let cargo = dir.path().join("Cargo.toml");
    fs::write(&cargo, "[package]\nname = \"keep\"\nversion = \"9.9.9\"\n").unwrap();

    let out = bashrs_cmd()
        .arg("init")
        .arg(dir.path())
        .output()
        .expect("run bashrs init");

    assert!(
        !out.status.success(),
        "init over an existing Cargo.toml must exit non-zero"
    );
    let kept = fs::read_to_string(&cargo).expect("Cargo.toml still present");
    assert!(
        kept.contains("name = \"keep\""),
        "existing Cargo.toml must be untouched, got:\n{kept}"
    );
}
