//! #721 (master #595): `make mutants-quick` must hand cargo-mutants a diff file.
//! `--in-diff` takes a file, not a git range; the recipe's `|| true` hides the error.

use std::path::Path;

fn makefile() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../Makefile");
    std::fs::read_to_string(&path).expect("read Makefile at the repo root")
}

#[test]
fn make_mutants_quick_passes_a_diff_file() {
    let mk = makefile();
    assert!(
        mk.contains("git diff HEAD~5..HEAD"),
        "mutants-quick must write the diff to a file first"
    );
    assert!(
        !mk.contains("--in-diff HEAD~5..HEAD"),
        "--in-diff takes a diff file, not a git range"
    );
}
