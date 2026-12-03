#![allow(deprecated)]
#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
// Regression test for paiml/bashrs#808: `dockerfile build --base-image` was
// bound to `_` and silently dropped. The flag must be refused by name, and no
// output file may be written.

use std::fs;
use tempfile::TempDir;

#[test]
fn test_issue_808_dockerfile_build_refuses_base_image() {
    let dir = TempDir::new().expect("tempdir");
    let input = dir.path().join("in.rs");
    let output = dir.path().join("out");
    fs::write(
        &input,
        "fn main() {\n    from_image(\"rust\", \"1.75-alpine\");\n    workdir(\"/app\");\n}\n",
    )
    .expect("write input");

    let run = assert_cmd::cargo_bin_cmd!("bashrs")
        .args(["dockerfile", "build"])
        .arg(&input)
        .arg("-o")
        .arg(&output)
        .args(["--base-image", "alpine:3.19"])
        .output()
        .expect("run bashrs");

    assert!(
        !run.status.success(),
        "--base-image must fail, not be silently ignored"
    );
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(
        stderr.contains("--base-image"),
        "stderr must name --base-image, got: {stderr}"
    );
    assert!(!output.exists(), "no output file may be written");
}
