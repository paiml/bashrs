//! #723 (master #595): profile targets must name only a real subcommand, real
//! features and files that exist. `transpile` is now `build`; there is no
//! `profiling` or `jemalloc` feature; examples/complex.rs and large.rs are gone.

use std::path::Path;

fn makefile() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../Makefile");
    std::fs::read_to_string(&path).expect("read Makefile at the repo root")
}

#[test]
fn make_profile_targets_use_real_command_and_input() {
    let mk = makefile();
    assert!(
        !mk.contains("bashrs transpile"),
        "profile targets must not call the removed `transpile` subcommand"
    );
    assert!(
        !mk.contains("profiling jemalloc") && !mk.contains("--features profiling"),
        "profile targets must not enable features that rash/Cargo.toml lacks"
    );
    assert!(
        !mk.contains("examples/complex.rs") && !mk.contains("examples/large.rs"),
        "profile targets must not profile example files that do not exist"
    );
    assert!(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../examples/hello.rs")
            .is_file(),
        "examples/hello.rs must exist for the profile targets"
    );
}
