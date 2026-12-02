#![allow(deprecated)]
#![allow(clippy::unwrap_used)] // Tests can use unwrap() for simplicity
#![allow(clippy::expect_used)] // Tests can use expect() for simplicity
//! #748: DOCKER002 must not pin a FROM that names an earlier build stage.
//! `FROM python` after `FROM debian:12-slim AS python` refers to the stage.

use assert_cmd::Command;
use std::fs;
use tempfile::TempDir;

#[allow(deprecated)]
fn bashrs_cmd() -> Command {
    assert_cmd::cargo_bin_cmd!("bashrs")
}

#[test]
fn stage_alias_not_pinned() {
    let dir = TempDir::new().unwrap();
    let input = dir.path().join("Dockerfile");
    let out = dir.path().join("out");
    fs::write(&input, "FROM debian:12-slim AS python\nFROM python\n").unwrap();

    bashrs_cmd()
        .arg("dockerfile")
        .arg("purify")
        .arg(&input)
        .arg("-o")
        .arg(&out)
        .assert()
        .success();

    let purified = fs::read_to_string(&out).unwrap();
    assert_eq!(
        purified.lines().last(),
        Some("FROM python"),
        "a FROM naming an earlier stage must stay unchanged: {purified}"
    );
}
