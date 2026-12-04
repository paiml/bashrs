//! #720 (master #595): `make fuzz` must name only fuzz bins defined in fuzz/Cargo.toml.

use std::path::Path;

fn makefile() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../Makefile");
    std::fs::read_to_string(&path).expect("read Makefile at the repo root")
}

#[test]
fn make_fuzz_runs_only_existing_targets() {
    let mk = makefile();
    assert!(
        mk.contains("fuzz run transpile_robustness"),
        "fuzz must run the transpile_robustness bin"
    );
    assert!(
        mk.contains("fuzz run injection_detection"),
        "fuzz must run the injection_detection bin"
    );
    assert!(
        !mk.contains("fuzz run ast_parser"),
        "ast_parser is not defined in fuzz/Cargo.toml"
    );
}
