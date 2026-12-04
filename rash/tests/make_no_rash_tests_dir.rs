//! #726 (master #595): no `update-deps` recipe may name the `rash-tests` directory.
//! It does not exist in the repo; the `cd rash-tests` line hid the failure with `|| true`.

use std::path::Path;

fn makefile() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../Makefile");
    std::fs::read_to_string(&path).expect("read Makefile at the repo root")
}

#[test]
fn make_update_deps_names_no_missing_crate_dir() {
    let mk = makefile();
    assert!(
        !mk.contains("rash-tests"),
        "update-deps recipes must not name the missing rash-tests directory"
    );
    assert!(
        mk.contains("update-deps-workspace:"),
        "update-deps-workspace target must still exist"
    );
}
