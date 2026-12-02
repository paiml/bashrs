#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
// #787: a test named test_add_user marks add_user covered, never add.
// Matching was by substring, so the suffix-sharing test also marked add.

use bashrs::bash_quality::coverage::generate_coverage;

#[test]
fn test_787_coverage_matches_function_name_exactly() {
    let script =
        "add() {\n  echo add\n}\nadd_user() {\n  echo user\n}\ntest_add_user() {\n  echo ok\n}\n";
    let report = generate_coverage(script).expect("coverage must run");
    assert!(
        report.covered_functions.contains("add_user"),
        "test_add_user must cover add_user, got {:?}",
        report.covered_functions
    );
    assert!(
        !report.covered_functions.contains("add"),
        "test_add_user must not cover add, got {:?}",
        report.covered_functions
    );
}
