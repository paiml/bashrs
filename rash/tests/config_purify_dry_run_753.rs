// Regression test for paiml/bashrs#753: `config purify --dry-run -o <file>` wrote the output
// file. A dry run must never write a file, and it must still show the preview.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use tempfile::TempDir;

#[test]
fn test_753_config_purify_dry_run_with_output_writes_nothing() {
    let dir = TempDir::new().expect("tempdir");
    let input = dir.path().join("rc");
    let out = dir.path().join("out");
    fs::write(&input, "export PATH=$PATH:/opt/bin\n").expect("write input");

    let output = assert_cmd::cargo_bin_cmd!("bashrs")
        .args(["config", "purify"])
        .arg(&input)
        .arg("--dry-run")
        .arg("-o")
        .arg(&out)
        .output()
        .expect("run bashrs");

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        !out.exists(),
        "--dry-run must not write the --output file, stdout: {stdout}"
    );
    assert!(
        stdout.contains("Preview of changes"),
        "--dry-run must still print the preview, stdout: {stdout}"
    );
}
