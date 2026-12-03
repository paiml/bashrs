#![allow(clippy::unwrap_used)] // Tests can use unwrap() for simplicity
#![allow(clippy::expect_used)]
// #786: a failing test must not mark the function it names as covered

use bashrs::bash_quality::coverage::generate_coverage;

#[test]
fn coverage_ignores_failing_test() {
    // ARRANGE: test_deploy fails (false), so deploy has no passing test
    let source = "deploy() {\n  echo d\n}\ntest_deploy() {\n  false\n}\n";

    // ACT
    let report = generate_coverage(source).unwrap();

    // ASSERT
    assert!(
        !report.covered_functions.contains("deploy"),
        "a failing test must cover nothing, got {:?}",
        report.covered_functions
    );
}

#[test]
fn coverage_counts_passing_test() {
    // ARRANGE: the same shape with a passing test; control for the test above
    let source = "deploy() {\n  echo d\n}\ntest_deploy() {\n  true\n}\n";

    // ACT
    let report = generate_coverage(source).unwrap();

    // ASSERT
    assert!(
        report.covered_functions.contains("deploy"),
        "a passing test should cover deploy, got {:?}",
        report.covered_functions
    );
}
