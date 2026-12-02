#![allow(deprecated)]
#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
// Regression test for paiml/bashrs#809: `build --emit-proof` always wrote
// ["no-injection", "deterministic"] as verified properties, even with
// --verify none. With verification off, the proof must list no property.

use std::fs;
use tempfile::TempDir;

fn build_proof(verify: &str) -> String {
    let dir = TempDir::new().expect("tempdir");
    let input = dir.path().join("main.rs");
    let output = dir.path().join("out.sh");
    fs::write(&input, "fn main() {\n    let x = 42;\n}\n").expect("write input");
    let run = assert_cmd::cargo_bin_cmd!("bashrs")
        .args(["--verify", verify, "build"])
        .arg(&input)
        .arg("--output")
        .arg(&output)
        .arg("--emit-proof")
        .output()
        .expect("run bashrs");
    assert!(
        run.status.success(),
        "build --verify {verify} --emit-proof failed: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    fs::read_to_string(output.with_extension("proof")).expect("proof file written")
}

#[test]
fn test_issue_809_emit_proof_verify_none_claims_nothing() {
    let proof = build_proof("none");
    assert!(
        proof.contains("\"properties\": []"),
        "--verify none must list no verified property, got: {proof}"
    );
}

#[test]
fn test_issue_809_emit_proof_verify_strict_still_lists_properties() {
    let proof = build_proof("strict");
    assert!(
        proof.contains("\"no-injection\"") && proof.contains("\"deterministic\""),
        "--verify strict keeps its properties, got: {proof}"
    );
}
