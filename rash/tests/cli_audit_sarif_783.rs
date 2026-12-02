// Regression test for paiml/bashrs#783: a failing audit printed SARIF with an empty
// results list when only --min-grade failed. The failure must appear as a SARIF result.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use tempfile::TempDir;

#[test]
fn test_783_audit_sarif_reports_min_grade_failure() {
    let dir = TempDir::new().expect("tempdir");
    let script = dir.path().join("a.sh");
    fs::write(&script, "x=1\n").expect("write script");

    let output = assert_cmd::cargo_bin_cmd!("bashrs")
        .args(["audit"])
        .arg(&script)
        .args(["--min-grade", "A+", "--format", "sarif"])
        .output()
        .expect("run bashrs");

    let sarif: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("stdout is SARIF JSON");
    let results = sarif["runs"][0]["results"]
        .as_array()
        .expect("runs[0].results is an array");
    assert!(
        results.iter().any(|r| r["ruleId"] == "AUDIT-001"),
        "a failing audit must report AUDIT-001 in SARIF, got results: {results:?}"
    );
}
