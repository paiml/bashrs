//! A failing test must not mark the function it names as covered
//! (paiml/bashrs#786). A passing test still does (control).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use bashrs::bash_quality::coverage::generate_coverage;

fn script_with_test(test_body: &str) -> String {
    format!("deploy() {{\n  echo d\n}}\ntest_deploy() {{\n  {test_body}\n}}\n")
}

#[test]
fn test_786_coverage_ignores_failing_test() {
    let failing = generate_coverage(&script_with_test("false")).unwrap();
    assert!(
        !failing.covered_functions.contains("deploy"),
        "a failing test must not cover deploy, covered: {:?}",
        failing.covered_functions
    );

    // Control: the same shape with a passing test does cover deploy.
    let passing = generate_coverage(&script_with_test("true")).unwrap();
    assert!(
        passing.covered_functions.contains("deploy"),
        "a passing test must cover deploy, covered: {:?}",
        passing.covered_functions
    );
}
