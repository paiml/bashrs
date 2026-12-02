#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
// #809: a proof written with verification off must claim no verified property.
// Uses assert_cmd (MANDATORY per CLAUDE.md)

use assert_cmd::Command;
use std::fs;
use tempfile::TempDir;

#[allow(deprecated)]
fn bashrs_cmd() -> Command {
    assert_cmd::cargo_bin_cmd!("bashrs")
}

#[test]
fn emit_proof_verify_none_claims_nothing() {
    let dir = TempDir::new().expect("temp dir");
    let input = dir.path().join("main.rs");
    fs::write(&input, "fn main() {\n    let x = 42;\n}\n").unwrap();
    let out = dir.path().join("out.sh");

    bashrs_cmd()
        .arg("--verify")
        .arg("none")
        .arg("build")
        .arg(&input)
        .arg("-o")
        .arg(&out)
        .arg("--emit-proof")
        .assert()
        .success();

    // The proof sits beside the output: out.sh -> out.proof.
    let proof = fs::read_to_string(dir.path().join("out.proof"))
        .expect("--emit-proof must write out.proof");
    assert!(
        proof.contains("\"properties\": []"),
        "verification none must list no verified property, got:\n{proof}"
    );
}
