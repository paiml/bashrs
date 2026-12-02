// Regression test for paiml/bashrs#788: `mutate` computed a kill count as 85% of the matched
// mutation sites. No mutant is run, so every output must say "not measured", never a kill count,
// a rate or a pass verdict.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use tempfile::TempDir;

const SCRIPT: &str =
    "#!/bin/sh\nif [ \"$a\" -eq 1 ]; then echo a; fi\nif [ \"$b\" -eq 2 ]; then echo b; fi\n";

fn run_mutate(format: &str) -> String {
    let dir = TempDir::new().expect("tempdir");
    let script = dir.path().join("f.sh");
    fs::write(&script, SCRIPT).expect("write script");
    let out = assert_cmd::cargo_bin_cmd!("bashrs")
        .args(["mutate"])
        .arg(&script)
        .args(["--format", format])
        .output()
        .expect("run bashrs mutate");
    String::from_utf8(out.stdout).expect("utf8 stdout")
}

#[test]
fn test_788_mutate_json_reports_kills_as_null() {
    let stdout = run_mutate("json");
    let parsed: serde_json::Value =
        serde_json::from_str(&stdout).expect("mutate --format json must be valid JSON");
    assert_eq!(parsed["mutants_generated"], 2);
    assert!(
        parsed["mutants_killed"].is_null(),
        "mutants_killed must be null, got {}",
        parsed["mutants_killed"]
    );
    assert!(parsed["mutants_survived"].is_null());
    assert!(parsed["kill_rate"].is_null());
    assert!(parsed["passed"].is_null());
}

#[test]
fn test_788_mutate_human_states_not_measured() {
    let stdout = run_mutate("human");
    assert!(
        stdout.contains("not measured"),
        "human output must say the kill count is not measured:\n{stdout}"
    );
    assert!(
        !stdout.contains("PASS") && !stdout.contains("FAIL"),
        "human output must not print a pass or fail verdict:\n{stdout}"
    );
}

#[test]
fn test_788_mutate_csv_writes_not_measured_columns() {
    let stdout = run_mutate("csv");
    let row = stdout.lines().nth(1).expect("csv data row");
    let cols: Vec<&str> = row.split(',').collect();
    assert_eq!(cols.len(), 6, "row: {row}");
    assert_eq!(cols[1], "2", "mutants column");
    assert_eq!(cols[2], "not_measured", "killed column");
    assert_eq!(cols[3], "not_measured", "survived column");
    assert_eq!(cols[4], "not_measured", "kill_rate column");
    assert_eq!(cols[5], "not_measured", "passed column");
}
