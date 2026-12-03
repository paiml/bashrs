//! bashrs#780: `bashrs fix a.sh -o out.sh` must write `out.sh` even when nothing is
//! fixable. Before the fix, the no-fixes path returned early and `out.sh` was never
//! created, so a caller that reads the output file got an error instead of the
//! unchanged script.

#![allow(clippy::unwrap_used)]

use assert_cmd::Command;
use std::fs;

#[test]
fn test_780_fix_output_written_when_nothing_fixable() {
    let dir = std::env::temp_dir().join(format!("bashrs-780-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();

    let input = dir.join("a.sh");
    let out = dir.join("out.sh");
    let clean = "#!/bin/sh\necho ok\n";
    fs::write(&input, clean).unwrap();

    Command::cargo_bin("bashrs")
        .unwrap()
        .arg("fix")
        .arg(&input)
        .arg("-o")
        .arg(&out)
        .assert()
        .success();

    assert!(
        out.exists(),
        "out.sh must be created even with nothing to fix"
    );
    assert_eq!(
        fs::read_to_string(&out).unwrap(),
        clean,
        "out.sh must hold the unchanged input"
    );

    let _ = fs::remove_dir_all(&dir);
}
