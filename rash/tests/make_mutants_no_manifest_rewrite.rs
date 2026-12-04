//! #722 (master #595): no mutation target may rewrite Cargo.toml.
//! `rash-mcp` is listed under `exclude`, not `members`, so the sed never matched,
//! and an interrupted run left Cargo.toml.mutants-backup behind.

use std::path::Path;

fn makefile() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../Makefile");
    std::fs::read_to_string(&path).expect("read Makefile at the repo root")
}

#[test]
fn make_never_rewrites_cargo_toml_for_mutants() {
    let mk = makefile();
    assert!(
        !mk.contains("Cargo.toml.mutants-backup"),
        "mutation targets must not write a Cargo.toml backup"
    );
    assert!(
        !mk.contains("s/\"rash-mcp\",//"),
        "mutation targets must not sed Cargo.toml; rash-mcp is excluded, not a member"
    );
    assert!(
        mk.contains("cargo mutants --file 'rash/src/ir/mod.rs'"),
        "mutants-ir must still run cargo mutants on the IR module"
    );
}
