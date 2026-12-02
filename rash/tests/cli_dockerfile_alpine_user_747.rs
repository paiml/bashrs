#![allow(deprecated)]
#![allow(clippy::unwrap_used)] // Tests can use unwrap() for simplicity
#![allow(clippy::expect_used)] // Tests can use expect() for simplicity
//! #747: the non-root user step must use tools the final image has. Alpine images
//! ship BusyBox adduser/addgroup, not groupadd/useradd.

use assert_cmd::Command;
use std::fs;
use tempfile::TempDir;

#[allow(deprecated)]
fn bashrs_cmd() -> Command {
    assert_cmd::cargo_bin_cmd!("bashrs")
}

#[test]
fn alpine_user_creation() {
    let dir = TempDir::new().unwrap();
    let input = dir.path().join("Dockerfile");
    let out = dir.path().join("out");
    fs::write(&input, "FROM alpine:3.19\nCMD [\"sh\"]\n").unwrap();

    bashrs_cmd()
        .arg("dockerfile")
        .arg("purify")
        .arg(&input)
        .arg("-o")
        .arg(&out)
        .assert()
        .success();

    let purified = fs::read_to_string(&out).unwrap();
    assert!(
        purified.contains("RUN addgroup -S appuser && adduser -S -G appuser appuser"),
        "alpine image must get BusyBox user creation: {purified}"
    );
    assert!(
        !purified.contains("groupadd"),
        "alpine image must not get groupadd: {purified}"
    );
}

#[test]
fn debian_user_creation_unchanged() {
    let dir = TempDir::new().unwrap();
    let input = dir.path().join("Dockerfile");
    let out = dir.path().join("out");
    fs::write(&input, "FROM debian:12-slim\nCMD [\"sh\"]\n").unwrap();

    bashrs_cmd()
        .arg("dockerfile")
        .arg("purify")
        .arg(&input)
        .arg("-o")
        .arg(&out)
        .assert()
        .success();

    let purified = fs::read_to_string(&out).unwrap();
    assert!(
        purified.contains("RUN groupadd -r appuser && useradd -r -g appuser appuser"),
        "non-alpine image keeps groupadd/useradd: {purified}"
    );
}
