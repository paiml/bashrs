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

#[test]
fn init_keeps_an_existing_src_main_rs() {
    let dir = TempDir::new().expect("temp dir");
    fs::create_dir_all(dir.path().join("src")).unwrap();
    let main = dir.path().join("src").join("main.rs");
    fs::write(&main, "fn main() { println!(\"keep\"); }\n").unwrap();

    let out = bashrs_cmd()
        .arg("init")
        .arg(dir.path())
        .output()
        .expect("run bashrs init");

    assert!(
        !out.status.success(),
        "init over an existing src/main.rs must exit non-zero"
    );
    let kept = fs::read_to_string(&main).expect("src/main.rs still present");
    assert!(
        kept.contains("println!(\"keep\")"),
        "existing src/main.rs must be untouched, got:\n{kept}"
    );
}

#[test]
fn init_keeps_an_existing_rash_toml() {
    let dir = TempDir::new().expect("temp dir");
    let config = dir.path().join(".rash.toml");
    fs::write(&config, "# keep\n").unwrap();

    let out = bashrs_cmd()
        .arg("init")
        .arg(dir.path())
        .output()
        .expect("run bashrs init");

    assert!(
        !out.status.success(),
        "init over an existing .rash.toml must exit non-zero"
    );
    let kept = fs::read_to_string(&config).expect(".rash.toml still present");
    assert_eq!(kept, "# keep\n", ".rash.toml must be untouched");
}

#[test]
fn init_succeeds_in_an_empty_directory() {
    let dir = TempDir::new().expect("temp dir");

    let out = bashrs_cmd()
        .arg("init")
        .arg(dir.path())
        .output()
        .expect("run bashrs init");

    assert!(
        out.status.success(),
        "init in an empty directory must succeed, stderr:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        dir.path().join("Cargo.toml").exists(),
        "init in an empty directory must create Cargo.toml"
    );
}
