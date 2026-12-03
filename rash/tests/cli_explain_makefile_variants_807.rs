#![allow(deprecated)]
#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
// Regression test for paiml/bashrs#807: `explain` analysed Makefile.wasm and
// Makefile.in as bash. GNU make variants named `Makefile.<suffix>` must be
// detected as makefiles.

use std::fs;
use tempfile::TempDir;

fn explain_format(name: &str) -> String {
    let dir = TempDir::new().expect("tempdir");
    let file = dir.path().join(name);
    fs::write(&file, "build:\n\tcargo build\n").expect("write makefile");

    let out = assert_cmd::cargo_bin_cmd!("bashrs")
        .arg("explain")
        .arg("--json")
        .arg(&file)
        .output()
        .expect("run bashrs explain");
    assert!(
        out.status.success(),
        "explain {name} must succeed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report: serde_json::Value =
        serde_json::from_slice(&out.stdout).expect("explain --json prints JSON");
    report["format"]
        .as_str()
        .expect("report has a format field")
        .to_string()
}

#[test]
fn test_issue_807_makefile_wasm_is_a_makefile() {
    assert_eq!(explain_format("Makefile.wasm"), "makefile");
}

#[test]
fn test_issue_807_makefile_in_is_a_makefile() {
    assert_eq!(explain_format("Makefile.in"), "makefile");
}

#[test]
fn test_issue_807_plain_makefile_still_a_makefile() {
    assert_eq!(explain_format("Makefile"), "makefile");
}
