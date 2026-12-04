//! #730 (master #595): `make docs` must print the path rustdoc writes.
//! The library crate is `bashrs` (rash/Cargo.toml), so rustdoc writes
//! `target/doc/bashrs/index.html`, not `target/doc/rash/index.html`.

use std::path::Path;

fn makefile() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../Makefile");
    std::fs::read_to_string(&path).expect("read Makefile at the repo root")
}

#[test]
fn make_docs_prints_the_bashrs_doc_path() {
    let mk = makefile();
    assert!(
        mk.contains("target/doc/bashrs/index.html"),
        "make docs must print target/doc/bashrs/index.html"
    );
    assert!(
        !mk.contains("target/doc/rash/index.html"),
        "target/doc/rash/index.html is never written; the crate is bashrs"
    );
}
