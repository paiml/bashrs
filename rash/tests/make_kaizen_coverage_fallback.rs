//! `make kaizen` prints `not measured` when coverage.txt has no percentage.
//! `grep -o ... | head -1 || echo ...` never runs the fallback: a pipeline's
//! status is head's, so the line printed an empty value.

use std::path::Path;

fn makefile() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../Makefile");
    std::fs::read_to_string(&path).expect("read Makefile at the repo root")
}

#[test]
fn make_kaizen_coverage_fallback_runs_when_no_percentage() {
    let mk = makefile();
    assert!(
        !mk.contains("head -1 || echo"),
        "the fallback after head -1 never runs; pipe through grep . first"
    );
    let fixed = mk
        .matches("head -1 | grep . || echo 'not measured'")
        .count();
    assert_eq!(
        fixed, 2,
        "both coverage lines (kaizen report and improvement log) need the fallback"
    );
}
