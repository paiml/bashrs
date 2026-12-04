//! #727 (master #595): `make demo-mode` must print only values it counted.
//! The summary used to print fixed claims (`<25ms`, `POSIX compliance: 100%`,
//! `Deterministic output: Yes`) regardless of what the run measured.

use std::path::Path;

fn makefile() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../Makefile");
    std::fs::read_to_string(&path).expect("read Makefile at the repo root")
}

#[test]
fn make_demo_mode_claims_nothing_unmeasured() {
    let mk = makefile();
    for fixed in [
        "<25ms",
        "POSIX compliance: 100%",
        "Deterministic output: Yes",
    ] {
        assert!(
            !mk.contains(fixed),
            "demo-mode must not print the fixed claim {fixed:?}"
        );
    }
}
