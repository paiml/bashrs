// Regression test for paiml/bashrs#786: a failing test must not mark its function covered.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use bashrs::bash_quality::coverage::generate_coverage;

const SCRIPT: &str = "deploy() {\n  echo d\n}\ntest_deploy() {\n  false\n}\n";

#[test]
fn coverage_ignores_failing_test() {
    let report = generate_coverage(SCRIPT).expect("coverage runs");
    assert!(
        !report.covered_functions.contains("deploy"),
        "deploy is covered only by a failing test; covered = {:?}",
        report.covered_functions
    );
}
