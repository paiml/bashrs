//! `bashrs format a b -o out` must refuse two inputs with one output path, and
//! write nothing (paiml/bashrs#777). Before the fix, every input overwrote `out`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use assert_cmd::Command;

#[test]
fn test_777_format_output_refuses_two_inputs() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.sh");
    let b = dir.path().join("b.sh");
    let out = dir.path().join("out.sh");
    std::fs::write(&a, "x=1\n").unwrap();
    std::fs::write(&b, "y=2\n").unwrap();

    let result = Command::cargo_bin("bashrs")
        .unwrap()
        .args(["format"])
        .arg(&a)
        .arg(&b)
        .arg("-o")
        .arg(&out)
        .output()
        .unwrap();

    assert!(
        !result.status.success(),
        "format with two inputs and -o must fail, stdout: {}",
        String::from_utf8_lossy(&result.stdout)
    );
    assert!(
        !out.exists(),
        "no output file may be written when -o is refused"
    );
}
