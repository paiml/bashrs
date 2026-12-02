//! bashrs#779: `bashrs fix a.sh b.sh -o out.sh` must be refused. `-o` names one
//! output file, so with two inputs every input would be written to it and the
//! last one would silently win. The refusal must happen before any file is read
//! or written, so `out.sh` does not appear and no `.bak` is created.

#![allow(clippy::unwrap_used)]

use assert_cmd::Command;
use std::fs;

#[test]
fn test_779_fix_output_refuses_two_inputs() {
    let dir = std::env::temp_dir().join(format!("bashrs-779-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();

    let a = dir.join("a.sh");
    let b = dir.join("b.sh");
    let out = dir.join("out.sh");
    fs::write(&a, "#!/bin/sh\necho $1\n").unwrap();
    fs::write(&b, "#!/bin/sh\necho $1\n").unwrap();

    let assert = Command::cargo_bin("bashrs")
        .unwrap()
        .arg("fix")
        .arg(&a)
        .arg(&b)
        .arg("-o")
        .arg(&out)
        .assert();
    assert.failure();

    assert!(!out.exists(), "out.sh must not be written when refused");
    assert!(!dir.join("a.sh.bak").exists(), "no .bak for a refused run");
    assert!(!dir.join("b.sh.bak").exists(), "no .bak for a refused run");

    let _ = fs::remove_dir_all(&dir);
}
