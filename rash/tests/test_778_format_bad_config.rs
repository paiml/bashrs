#![allow(deprecated)]
#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
//! Issue #778: a broken .bashrs-fmt.toml must be reported, not replaced by defaults.
use assert_cmd::Command;
use predicates::prelude::*;
use std::fs;
use tempfile::TempDir;

#[test]
fn test_778_format_reports_bad_config() {
    let dir = TempDir::new().expect("tempdir");
    let script = dir.path().join("a.sh");
    let original = "#!/bin/sh\nif true; then\necho hi\nfi\n";
    fs::write(&script, original).expect("write script");
    fs::write(dir.path().join(".bashrs-fmt.toml"), "indent_width = [\n").expect("write config");

    let mut cmd: Command = assert_cmd::cargo_bin_cmd!("bashrs");
    cmd.arg("format")
        .arg(&script)
        .assert()
        .failure()
        .stderr(predicate::str::contains(".bashrs-fmt.toml"));

    assert_eq!(fs::read_to_string(&script).expect("read"), original);
}
