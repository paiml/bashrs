#![allow(deprecated)]
#![allow(clippy::unwrap_used)] // Tests can use unwrap() for simplicity
#![allow(clippy::expect_used)] // Tests can use expect() for simplicity
//! #746: DOCKER005 adds --no-install-recommends to an apt-get install that sits
//! on a continuation line of a RUN instruction, not only on the RUN line.

use assert_cmd::Command;
use std::fs;
use tempfile::TempDir;

#[allow(deprecated)]
fn bashrs_cmd() -> Command {
    assert_cmd::cargo_bin_cmd!("bashrs")
}

#[test]
fn no_recommends_on_continuation() {
    let dir = TempDir::new().unwrap();
    let input = dir.path().join("Dockerfile");
    let out = dir.path().join("out");
    fs::write(
        &input,
        "FROM debian:12-slim\nRUN apt-get update && \\\n    apt-get install -y curl\nCMD [\"curl\"]\n",
    )
    .unwrap();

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
        purified.contains("apt-get install -y --no-install-recommends curl"),
        "continued install must get the flag: {purified}"
    );
}
