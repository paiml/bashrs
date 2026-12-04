//! #725 (master #595): `make kaizen` must name the package that exists.
//! rash/Cargo.toml declares `name = "bashrs"`; there is no package `rash`.

use std::path::Path;

fn makefile() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../Makefile");
    std::fs::read_to_string(&path).expect("read Makefile at the repo root")
}

#[test]
fn make_llvm_lines_names_the_bashrs_package() {
    let mk = makefile();
    assert!(
        mk.contains("cargo llvm-lines -p bashrs"),
        "kaizen must run cargo llvm-lines on the bashrs package"
    );
    assert!(
        !mk.contains("llvm-lines -p rash "),
        "package `rash` does not exist; rash/Cargo.toml names it bashrs"
    );
}
