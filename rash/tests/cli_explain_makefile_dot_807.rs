#![allow(deprecated)]
#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
// Regression test for paiml/bashrs#807: `explain` analysed Makefile.wasm and Makefile.in as
// Bash, because only makefile, gnumakefile and *.mk were recognised. A "Makefile." name must
// get the Makefile rules, as Dockerfile. names already get the Dockerfile rules.

use std::fs;
use tempfile::TempDir;

fn explain_format(file_name: &str) -> String {
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join(file_name);
    fs::write(&path, "all:\n\techo hi\n").expect("write makefile");
    let output = assert_cmd::cargo_bin_cmd!("bashrs")
        .arg("explain")
        .arg(&path)
        .arg("--json")
        .output()
        .expect("run bashrs explain");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn test_issue_807_explain_detects_makefile_dot_suffix() {
    for name in ["Makefile.wasm", "Makefile.in"] {
        let out = explain_format(name);
        assert!(
            out.contains("\"format\": \"makefile\""),
            "{name} must be analysed as a Makefile, got: {out}"
        );
    }
}
