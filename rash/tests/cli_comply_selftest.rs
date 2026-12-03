#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
#![allow(non_snake_case)]
// CLI test for `bashrs comply self-test` (#686). Uses assert_cmd (MANDATORY per CLAUDE.md).

use predicates::prelude::*;

/// Create a bashrs command (MANDATORY pattern per CLAUDE.md)
#[allow(deprecated)]
fn bashrs_cmd() -> assert_cmd::Command {
    assert_cmd::cargo_bin_cmd!("bashrs")
}

/// Every rule with a self-test fixture pair passes: a clean script passes and a planted one fails, for each of the nine rules ("self-test: 18/18", exit 0). COMPLY-010 has no in-process check and is excluded.
#[test]
fn test_COMPLY_SELFTEST_001() {
    bashrs_cmd()
        .args(["comply", "self-test"])
        .assert()
        .success()
        .stdout(predicate::str::contains("self-test: 18/18"));
}
