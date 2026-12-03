#![allow(deprecated)]
#![allow(clippy::unwrap_used)] // Tests can use unwrap() for simplicity
#![allow(clippy::expect_used)] // Tests can use expect() for simplicity
//! #745: DOCKER003 cleanup on a continued RUN goes after its last line, not
//! after the first line's backslash (which would break the continuation).

use assert_cmd::Command;
use std::fs;
use tempfile::TempDir;

#[allow(deprecated)]
fn bashrs_cmd() -> Command {
    assert_cmd::cargo_bin_cmd!("bashrs")
}

#[test]
fn cleanup_after_continuation() {
    let dir = TempDir::new().unwrap();
    let input = dir.path().join("Dockerfile");
    let out = dir.path().join("out");
    fs::write(
        &input,
        "FROM debian:12-slim\nRUN apt-get update && apt-get install -y curl \\\n    && echo ok\nCMD [\"curl\"]\n",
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
        !purified.contains("\\ && rm -rf"),
        "cleanup must not follow a backslash: {purified}"
    );
    let run_end = purified
        .lines()
        .find(|l| l.contains("&& echo ok"))
        .expect("continued RUN keeps its last line");
    assert!(
        run_end.trim_end().ends_with("rm -rf /var/lib/apt/lists/*"),
        "cleanup belongs on the last line of the instruction: {purified}"
    );
}
