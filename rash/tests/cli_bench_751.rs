// Regression test for paiml/bashrs#751: `bench` timed a script that exited non-zero as a
// successful run, because execute_and_time discarded the child's exit status.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use tempfile::TempDir;

#[test]
fn test_751_bench_failing_script_errors() {
    let dir = TempDir::new().expect("tempdir");
    let script = dir.path().join("fails.sh");
    fs::write(&script, "exit 3\n").expect("write script");

    let out = assert_cmd::cargo_bin_cmd!("bashrs")
        .arg("bench")
        .arg(&script)
        .args(["-w", "0", "-i", "1"])
        .output()
        .expect("run bashrs bench");
    let stderr = String::from_utf8(out.stderr).expect("utf8 stderr");

    assert!(
        !out.status.success(),
        "bench of a script that exits 3 must fail, got success"
    );
    assert!(
        stderr.contains("exit status: 3"),
        "stderr must name the exit status, got:\n{stderr}"
    );
}
