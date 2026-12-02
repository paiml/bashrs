#![allow(deprecated)]
#![allow(clippy::unwrap_used)] // Tests can use unwrap() for simplicity
#![allow(clippy::expect_used)]
// #784: a failed --min check must not stop the report from being written

use assert_cmd::Command;
use predicates::prelude::*;
use std::fs;
use tempfile::TempDir;

#[allow(deprecated)]
fn rash_cmd() -> Command {
    assert_cmd::cargo_bin_cmd!("bashrs")
}

#[test]
fn coverage_min_failure_still_writes_report() {
    // ARRANGE: a script with an untested function, so line coverage is below 100
    let temp_dir = TempDir::new().unwrap();
    let script = temp_dir.path().join("partial.sh");
    fs::write(
        &script,
        "#!/bin/bash\ncovered() { echo \"covered\"; }\nuncovered() { echo \"not covered\"; }\n\ntest_one() { covered; }\ncovered\n",
    )
    .unwrap();
    let report = temp_dir.path().join("c.html");

    // ACT + ASSERT: the command still fails below the minimum...
    rash_cmd()
        .arg("coverage")
        .arg(&script)
        .arg("--min")
        .arg("100")
        .arg("--format")
        .arg("html")
        .arg("-o")
        .arg(&report)
        .assert()
        .failure()
        .stderr(predicate::str::contains("below minimum"));

    // ...and the report is still produced (#784)
    let html =
        fs::read_to_string(&report).expect("report must be written before the min check fails");
    assert!(
        html.contains("Coverage Report"),
        "report missing: {html:.200}"
    );
}
