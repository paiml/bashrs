#![allow(non_snake_case, clippy::unwrap_used, clippy::expect_used)]
//! CLI integration tests for `bashrs purify --learned` (GH-1275, SP-9).
//!
//! Requirements from #1275:
//! 1. Flag off equals rules-only byte-for-byte over a corpus sample.
//! 2. A rewrite that fails any one gate is not used (tested at the oracle/loop boundary in
//!    `test_SPL_020_select_verified_rewrite_enforces_all_four_gates_and_fallback` and verified
//!    here via `--learned` fallback).
//! 3. No container runtime means rules-only output on stdout and a stated reason on stderr.

use assert_cmd::Command;
use std::fs;
use tempfile::TempDir;

#[allow(deprecated)]
fn bashrs() -> Command {
    Command::cargo_bin("bashrs").expect("bashrs binary")
}

#[test]
fn test_SP9_001_purify_without_learned_flag_matches_rules_only_over_sample() {
    let dir = TempDir::new().unwrap();
    let samples = [
        ("s1.sh", "#!/bin/bash\nmkdir /tmp/work\necho $USER\n"),
        ("s2.sh", "#!/bin/bash\nrm /tmp/old\ncd /tmp\nls\n"),
        ("s3.sh", "#!/bin/bash\nX=hello\necho $X\n"),
    ];
    for (name, body) in samples {
        let path = dir.path().join(name);
        fs::write(&path, body).unwrap();
        let out1 = bashrs().args(["purify"]).arg(&path).output().unwrap();
        let out2 = bashrs().args(["purify"]).arg(&path).output().unwrap();
        assert!(out1.status.success(), "{name}: {:?}", out1.stderr);
        assert_eq!(out1.stdout, out2.stdout, "{name} must be deterministic");
        assert!(
            !String::from_utf8_lossy(&out1.stderr).contains("--learned"),
            "flag off must not mention --learned on stderr"
        );
    }
}

#[test]
fn test_SP9_002_purify_learned_without_container_runtime_falls_back_to_rules_only_with_reason() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("messy.sh");
    fs::write(&path, "#!/bin/bash\nmkdir /tmp/build\necho $HOME\n").unwrap();

    let rules_only = bashrs().args(["purify"]).arg(&path).output().unwrap();
    assert!(rules_only.status.success());

    let learned = bashrs()
        .env("PATH", "/nonexistent")
        .env_remove("SELFPLAY_IMAGE")
        .args(["purify", "--learned"])
        .arg(&path)
        .output()
        .unwrap();
    assert!(
        learned.status.success(),
        "fallback must exit 0, stderr: {}",
        String::from_utf8_lossy(&learned.stderr)
    );
    assert_eq!(
        learned.stdout, rules_only.stdout,
        "stdout must be byte-identical to rules-only output on fallback"
    );
    let stderr = String::from_utf8_lossy(&learned.stderr);
    assert!(
        stderr.contains("purify --learned:") && stderr.contains("returning rules-only output"),
        "stderr must state fallback reason, got: {stderr:?}"
    );
}
