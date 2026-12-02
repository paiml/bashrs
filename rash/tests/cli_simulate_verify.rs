#![allow(deprecated)]
#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
// Regression test for paiml/bashrs#792: `simulate` only scans text, but --verify and
// --trace printed an execution trace with a hash and MATCH, as if the script had run.

use std::fs;
use tempfile::TempDir;

fn simulate_stdout(args: &[&str]) -> String {
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join("f.sh");
    fs::write(&path, "#!/bin/sh\necho ok\n").expect("write script");
    let output = assert_cmd::cargo_bin_cmd!("bashrs")
        .args(["simulate"])
        .arg(&path)
        .args(args)
        .output()
        .expect("run bashrs");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn test_792_simulate_verify_does_not_claim_a_run() {
    let out = simulate_stdout(&["--verify", "--trace"]);
    assert!(
        out.contains("not executed"),
        "simulate must say the script was not executed, got:\n{out}"
    );
    for claim in [
        "MATCH",
        "MISMATCH",
        "output hash",
        "identical output",
        "Re-execute",
        "Execute script",
    ] {
        assert!(
            !out.contains(claim),
            "simulate claims a run ({claim}), got:\n{out}"
        );
    }
}
