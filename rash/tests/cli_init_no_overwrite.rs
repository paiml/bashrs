#![allow(deprecated)]
#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
// Regression test for paiml/bashrs#796: `bashrs init` overwrote an existing Cargo.toml,
// src/main.rs or .rash.toml. An existing project file must be refused before any write.

use std::fs;
use tempfile::TempDir;

#[test]
fn test_issue_796_init_keeps_an_existing_cargo_toml() {
    let dir = TempDir::new().expect("tempdir");
    let cargo = dir.path().join("Cargo.toml");
    fs::write(&cargo, "[package]\nname = \"keep\"\n").expect("write Cargo.toml");

    let result = assert_cmd::cargo_bin_cmd!("bashrs")
        .args(["init"])
        .arg(dir.path())
        .output()
        .expect("run bashrs init");

    assert!(
        !result.status.success(),
        "init must refuse a directory that already has a Cargo.toml"
    );
    let after = fs::read_to_string(&cargo).expect("read Cargo.toml");
    assert!(
        after.contains("name = \"keep\""),
        "existing Cargo.toml must be unchanged, got:\n{after}"
    );
}
