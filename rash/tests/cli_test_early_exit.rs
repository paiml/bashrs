//! bashrs#794: a top-level `exit 0` in a test file makes the runner exit before
//! the test function is called, and the run was reported as a pass. A test that
//! never ran must not count as passed.

#![allow(clippy::unwrap_used)]

use assert_cmd::Command;
use std::fs;

#[test]
fn test_794_script_exit_before_test_is_a_failure() {
    let dir = std::env::temp_dir().join(format!("bashrs-794-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();

    let f = dir.join("f.sh");
    fs::write(&f, "test_a() {\n  false\n}\nexit 0\n").unwrap();

    let assert = Command::cargo_bin("bashrs")
        .unwrap()
        .arg("test")
        .arg(&f)
        .assert()
        .failure();
    let out = assert.get_output();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        text.contains("exited before the test ran"),
        "expected the early-exit reason, got:\n{text}"
    );

    let _ = fs::remove_dir_all(&dir);
}
