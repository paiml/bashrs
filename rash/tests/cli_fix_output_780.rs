//! bashrs#780: `bashrs fix a.sh -o out.sh` on a script with nothing to fix must
//! still write `out.sh` with the unchanged bytes. The fix path returned early
//! without looking at `-o`, so the output file was never created.

#![allow(clippy::unwrap_used)]

use assert_cmd::Command;
use std::fs;

#[test]
fn test_780_fix_output_written_when_nothing_fixable() {
    let dir = std::env::temp_dir().join(format!("bashrs-780-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();

    let src = "#!/bin/sh\necho ok\n";
    let a = dir.join("a.sh");
    let out = dir.join("out.sh");
    fs::write(&a, src).unwrap();

    Command::cargo_bin("bashrs")
        .unwrap()
        .arg("fix")
        .arg(&a)
        .arg("-o")
        .arg(&out)
        .assert()
        .success();

    assert!(out.exists(), "fix -o must write the output file on success");
    assert_eq!(
        fs::read_to_string(&out).unwrap(),
        src,
        "output must hold the unchanged source"
    );

    let _ = fs::remove_dir_all(&dir);
}
