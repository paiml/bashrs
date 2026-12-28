//! #1371: findings come in the order of the source.
//!
//! Contract: `.pmat-work/1371/contract.json`.
#![allow(clippy::unwrap_used, deprecated)]

use assert_cmd::Command;
use bashrs::linter::rules::{lint_dockerfile, lint_makefile, lint_shell, lint_shell_with_path};
use bashrs::linter::LintResult;

fn assert_in_order(result: &LintResult, at_least: usize) {
    let found = &result.diagnostics;
    assert!(found.len() >= at_least, "{found:?}");
    let places: Vec<_> = found
        .iter()
        .map(|d| (d.span.start_line, d.span.start_col, d.code.clone()))
        .collect();
    assert!(places.is_sorted(), "{places:?}");
}

/// Twenty unused variables, and an unquoted one in each line.
fn script() -> String {
    let lines = (0..20).map(|n| format!("unused{n}=1; rm -r $dir{n}\n"));
    format!("#!/bin/bash\n{}", lines.collect::<String>())
}

#[test]
fn test_1371_findings_are_in_the_order_of_the_source() {
    let script = script();
    assert_in_order(&lint_shell(&script), 60);
    assert_in_order(&lint_shell_with_path("a.sh".as_ref(), &script), 20);
    let makefile =
        "b: c\n\trm -r $X\nc: d\n    echo $$RANDOM\nX = $(shell find .)\nclean:\n\trm -rf $(DIR)\n";
    assert_in_order(&lint_makefile(makefile), 4);
    let dockerfile =
        "FROM debian\nADD a b\nRUN apt-get update && apt-get install curl\nFROM ubuntu\nADD c d\n";
    assert_in_order(&lint_dockerfile(dockerfile), 5);
}

#[test]
fn test_1371_every_run_prints_the_same() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.sh");
    std::fs::write(&path, script()).unwrap();
    let run = || {
        let mut bashrs = Command::cargo_bin("bashrs").unwrap();
        bashrs.args(["lint", "--format", "json"]).arg(&path);
        bashrs.output().unwrap().stdout
    };
    let first = run();
    assert!((0..8).all(|_| run() == first));
}
