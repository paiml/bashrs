#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
// #789: `mutate --output` must not claim it wrote mutant files it never wrote.
// Uses assert_cmd (MANDATORY per CLAUDE.md)

use assert_cmd::Command;
use std::fs;
use tempfile::TempDir;

#[allow(deprecated)]
fn bashrs_cmd() -> Command {
    assert_cmd::cargo_bin_cmd!("bashrs")
}

#[test]
fn mutate_output_flag_does_not_claim_files() {
    let dir = TempDir::new().expect("temp dir");
    let script = dir.path().join("f.sh");
    fs::write(
        &script,
        "#!/bin/sh\nx=1\nif [ \"$x\" -eq 1 ]; then echo y; fi\n",
    )
    .unwrap();
    let out_dir = dir.path().join("out");

    let out = bashrs_cmd()
        .arg("mutate")
        .arg(&script)
        .arg("-o")
        .arg(&out_dir)
        .output()
        .expect("run bashrs mutate");
    let stdout = String::from_utf8_lossy(&out.stdout);

    assert!(
        !out.status.success(),
        "-o is not implemented, so it must exit non-zero"
    );
    assert!(
        !stdout.contains("Mutant files written to"),
        "must not claim files were written, got:\n{stdout}"
    );
}
