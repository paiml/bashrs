//! `bashrs bench` must report a script that exits non-zero as a failure, not time
//! it as a successful run (paiml/bashrs#751).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use assert_cmd::Command;
use std::fs;
use tempfile::TempDir;

#[test]
fn test_751_bench_failing_script_errors() {
    let dir = TempDir::new().unwrap();
    let script = dir.path().join("fail.sh");
    fs::write(&script, "#!/bin/bash\nexit 3\n").unwrap();

    let out = Command::cargo_bin("bashrs")
        .unwrap()
        .args(["bench", "-w", "0", "-i", "1"])
        .arg(&script)
        .output()
        .unwrap();

    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success(),
        "a script that exits 3 must fail bench, stdout: {}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert!(
        stderr.contains("exit status: 3"),
        "stderr must name the exit status, got: {stderr}"
    );
}
