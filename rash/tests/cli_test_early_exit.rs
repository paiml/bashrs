// Regression test for paiml/bashrs#794: a top-level `exit 0` in a test script ran before the
// test function was called, and the harness reported the test as passed.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use tempfile::TempDir;

#[test]
fn test_794_script_exit_before_test_is_a_failure() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("t.sh");
    std::fs::write(&file, "test_a() {\n  false\n}\nexit 0\n").unwrap();

    let out = assert_cmd::cargo_bin_cmd!("bashrs")
        .args(["test"])
        .arg(&file)
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        !out.status.success(),
        "a script that exits before its test must not pass, output:\n{text}"
    );
    assert!(
        text.contains("exited before the test ran"),
        "the failure must name the early exit, output:\n{text}"
    );
}
