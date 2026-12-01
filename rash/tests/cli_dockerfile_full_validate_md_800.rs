#![allow(deprecated)]
#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
// Regression test for paiml/bashrs#800: `dockerfile full-validate --format markdown`
// printed PASSED even when its own size check was over the profile limit.

use std::fs;
use tempfile::TempDir;

#[test]
fn test_issue_800_full_validate_markdown_fails_over_size() {
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join("Dockerfile");
    fs::write(
        &path,
        "FROM nvidia/cuda:12.0-devel-ubuntu22.04\n\
         RUN pip install torch\n\
         RUN pip install torch\n\
         RUN pip install torch\n",
    )
    .expect("write Dockerfile");

    let output = assert_cmd::cargo_bin_cmd!("bashrs")
        .args([
            "dockerfile",
            "full-validate",
            "--profile",
            "coursera",
            "--size-check",
            "--format",
            "markdown",
        ])
        .arg(&path)
        .output()
        .expect("run bashrs");
    let out = String::from_utf8_lossy(&output.stdout).into_owned();

    assert!(
        out.contains("**FAILED**"),
        "over-size image must print FAILED in markdown, got: {out}"
    );
    assert!(
        !out.contains("**PASSED**"),
        "markdown printed PASSED over the size limit: {out}"
    );
}
