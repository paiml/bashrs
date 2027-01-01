//! #1504: `lint --fix` does not replace a path in `/tmp`.
//!
//! Contract: `.pmat-work/1504/contract.json`.
#![allow(clippy::unwrap_used, deprecated)]

use assert_cmd::Command;
use bashrs::linter::rules::lint_shell;
use predicates::prelude::*;

const SCRIPT: &str = "#!/bin/sh
touch /tmp/a.log
T=\"/tmp/build-1\"
U='/var/tmp/x'
mkdir -p \"$T\" \"$U\"
echo a >/tmp/a.log
";

#[test]
fn test_1504_fix_leaves_the_path() {
    for options in [&["--fix"][..], &["--fix", "--fix-assumptions"]] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.sh");
        std::fs::write(&path, SCRIPT).unwrap();
        let mut bashrs = Command::cargo_bin("bashrs").unwrap();
        let run = bashrs.arg("lint").args(options).arg(&path);
        run.assert()
            .stderr(predicates::str::contains("panicked").not());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), SCRIPT);
    }
}

#[test]
fn test_1504_a_report_does_not_delete_the_path() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.sh");
    std::fs::write(&path, SCRIPT).unwrap();
    let mut bashrs = Command::cargo_bin("bashrs").unwrap();
    let run = bashrs
        .args(["lint", "--format", "sarif"])
        .arg(&path)
        .output()
        .unwrap();
    let report: serde_json::Value = serde_json::from_slice(&run.stdout).unwrap();
    let results = report["runs"][0]["results"].as_array().unwrap();
    let of_rule = |r: &&serde_json::Value| r["ruleId"] == "REL005";
    let of_rule: Vec<_> = results.iter().filter(of_rule).collect();
    assert_eq!(of_rule.len(), 4);
    assert!(of_rule
        .iter()
        .all(|r| r["fixes"].as_array().is_none_or(Vec::is_empty)));
}

#[test]
fn test_1504_the_findings_still_name_mktemp() {
    let found = lint_shell(SCRIPT).diagnostics;
    let lines = |code: &str| {
        let of_code = found.iter().filter(|d| d.code == code);
        of_code
            .inspect(|d| {
                let fix = d.fix.as_ref().unwrap();
                assert!(
                    !fix.is_safe_with_assumptions()
                        && fix.suggested_alternatives[0].contains("mktemp")
                );
            })
            .map(|d| d.span.start_line)
            .collect::<Vec<_>>()
    };
    assert_eq!(lines("SEC006"), [3]);
    assert_eq!(lines("REL005"), [2, 3, 4, 6]);
    assert_eq!(lines("SEC013"), [2, 3, 4, 6]);
}
