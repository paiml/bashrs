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

/// A clean script passes COMPLY-002 and a planted $RANDOM script fails it: "self-test: 2/2", exit 0.
#[test]
fn test_COMPLY_SELFTEST_001() {
    bashrs_cmd()
        .args(["comply", "self-test"])
        .assert()
        .success()
        .stdout(predicate::str::contains("self-test: 2/2"));
}
