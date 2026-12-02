#![allow(deprecated)]
#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
// Regression test for paiml/bashrs#808: `dockerfile build --base-image` was bound to `_` and
// silently dropped. The flag is not supported yet, so it must be refused with an error that
// names it, and no output file may be written.

use std::fs;
use tempfile::TempDir;

#[test]
fn test_issue_808_dockerfile_build_base_image_is_refused() {
    let dir = TempDir::new().expect("tempdir");
    let input = dir.path().join("in.rs");
    let output = dir.path().join("out");
    fs::write(&input, "fn main() {}\n").expect("write input");

    let result = assert_cmd::cargo_bin_cmd!("bashrs")
        .args(["dockerfile", "build"])
        .arg(&input)
        .arg("-o")
        .arg(&output)
        .args(["--base-image", "alpine:3.19"])
        .output()
        .expect("run bashrs dockerfile build");
    let stderr = String::from_utf8_lossy(&result.stderr).into_owned();

    assert!(
        !result.status.success(),
        "--base-image must fail, not be silently ignored"
    );
    assert!(
        stderr.contains("--base-image"),
        "stderr must name --base-image:\n{stderr}"
    );
    assert!(
        !output.exists(),
        "--base-image must not write the output file"
    );
}
