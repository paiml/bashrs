//! #724 (master #595): `make kaizen` must print only values it measured or
//! "not measured". The recipe used to print fixed numbers as if they were
//! measured: 77.33% coverage, ~5000 KB peak memory, 0 clippy warnings, and a
//! placeholder complexity report.

use std::path::Path;

fn makefile() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../Makefile");
    std::fs::read_to_string(&path).expect("read Makefile at the repo root")
}

#[test]
fn make_kaizen_prints_no_invented_numbers() {
    let mk = makefile();
    for invented in [
        "77.33%",
        "5000 KB",
        "Clippy warnings: 0",
        "\"max_complexity\":5",
    ] {
        assert!(
            !mk.contains(invented),
            "kaizen must not print the fixed value {invented:?}"
        );
    }
    assert!(
        mk.contains("not measured"),
        "kaizen must print `not measured` where it has no measurement"
    );
}
