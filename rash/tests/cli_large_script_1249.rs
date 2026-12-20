//! #1249: a debug build panicked when linting a script larger than 1 MB,
//! because hand-written helpers asserted a size limit no contract states.
//! Contract: `.pmat-work/1235/contract.json` COND-005.
#![allow(non_snake_case, clippy::unwrap_used, clippy::expect_used)]

use assert_cmd::Command;

fn large_script() -> tempfile::NamedTempFile {
    let line = "echo \"hello world, this is a line of an ordinary script\"\n";
    let body = line.repeat(1_100_000 / line.len() + 1);
    assert!(body.len() > 1_000_000);
    let file = tempfile::Builder::new().suffix(".sh").tempfile().unwrap();
    std::fs::write(file.path(), body).unwrap();
    file
}

#[test]
fn test_ISSUE_1249_lint_script_over_one_megabyte_does_not_panic() {
    let script = large_script();
    let out = Command::cargo_bin("bashrs")
        .unwrap()
        .arg("lint")
        .arg(script.path())
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!stderr.contains("panicked"), "{stderr}");
    assert_ne!(out.status.code(), Some(101), "{stderr}");
    assert!(out.status.code().is_some(), "killed by a signal");
}
