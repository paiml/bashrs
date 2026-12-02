// Regression test for paiml/bashrs#764: `make purify --report` printed the report to stdout,
// the same stream as the purified Makefile, so `> out.mk` captured both. The report must go to
// stderr when the Makefile is on stdout.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use tempfile::TempDir;

#[test]
fn test_764_make_purify_report_not_on_stdout() {
    let dir = TempDir::new().expect("tempdir");
    let input = dir.path().join("Makefile");
    fs::write(&input, "build:\n\techo hi\n").expect("write makefile");

    let out = assert_cmd::cargo_bin_cmd!("bashrs")
        .args(["make", "purify"])
        .arg(&input)
        .arg("--report")
        .output()
        .expect("run bashrs make purify");
    let stdout = String::from_utf8(out.stdout).expect("utf8 stdout");
    let stderr = String::from_utf8(out.stderr).expect("utf8 stderr");

    assert!(
        !stdout.contains("Makefile Purification Report"),
        "report must not be on stdout with the Makefile:\n{stdout}"
    );
    assert!(
        stdout.contains("build:"),
        "purified Makefile must still be on stdout:\n{stdout}"
    );
    assert!(
        stderr.contains("Makefile Purification Report"),
        "report must be on stderr:\n{stderr}"
    );
}
