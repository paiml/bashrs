#![allow(deprecated)]
#![allow(clippy::unwrap_used)] // Tests can use unwrap() for simplicity
#![allow(clippy::expect_used)] // Tests can use expect() for simplicity
//! #744: `dockerfile purify --fix` keeps the whole file name in the backup name.
//!
//! `Dockerfile.dev` and `Dockerfile.prod` must get separate backups; the second
//! run must not overwrite the first backup.

use assert_cmd::Command;
use std::fs;
use tempfile::TempDir;

#[allow(deprecated)]
fn bashrs_cmd() -> Command {
    assert_cmd::cargo_bin_cmd!("bashrs")
}

const DOCKERFILE: &str = "FROM debian:12-slim\nCOPY app.py /app/\nCMD [\"python3\", \"app.py\"]\n";

#[test]
fn purify_fix_backup_keeps_suffix() {
    let dir = TempDir::new().unwrap();
    let dev = dir.path().join("Dockerfile.dev");
    fs::write(&dev, DOCKERFILE).unwrap();

    bashrs_cmd()
        .arg("dockerfile")
        .arg("purify")
        .arg(&dev)
        .arg("--fix")
        .assert()
        .success();

    assert!(
        dir.path().join("Dockerfile.dev.bak").exists(),
        "backup must be Dockerfile.dev.bak"
    );
    assert!(
        !dir.path().join("Dockerfile.bak").exists(),
        "suffix must not be stripped to Dockerfile.bak"
    );
}

#[test]
fn purify_fix_backups_for_two_variants_do_not_collide() {
    let dir = TempDir::new().unwrap();
    let dev = dir.path().join("Dockerfile.dev");
    let prod = dir.path().join("Dockerfile.prod");
    fs::write(&dev, "FROM debian:12-slim\n# dev\n").unwrap();
    fs::write(&prod, "FROM debian:12-slim\n# prod\n").unwrap();

    for file in [&dev, &prod] {
        bashrs_cmd()
            .arg("dockerfile")
            .arg("purify")
            .arg(file)
            .arg("--fix")
            .assert()
            .success();
    }

    let dev_bak = fs::read_to_string(dir.path().join("Dockerfile.dev.bak")).unwrap();
    let prod_bak = fs::read_to_string(dir.path().join("Dockerfile.prod.bak")).unwrap();
    assert!(
        dev_bak.contains("# dev"),
        "dev backup overwritten: {dev_bak}"
    );
    assert!(prod_bak.contains("# prod"), "prod backup wrong: {prod_bak}");
}
