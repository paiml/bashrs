//! #1455: `bashrs lint` reports a script that no shell can read.
//!
//! Contract: `.pmat-work/1455/contract.json`.
#![allow(clippy::unwrap_used, clippy::expect_used, deprecated)]

use assert_cmd::Command;
use bashrs::linter::rules::lint_shell;
use bashrs::linter::Severity;
use predicates::prelude::*;
use proptest::prelude::*;

/// The line and text of each SC1073 finding.
fn findings(script: &str) -> Vec<(usize, String)> {
    let found = lint_shell(script).diagnostics.into_iter();
    found
        .filter(|d| d.code == "SC1073")
        .inspect(|d| assert_eq!(d.severity, Severity::Error))
        .map(|d| (d.span.start_line, d.message))
        .collect()
}

fn accepts(shell: &str, script: &str) -> bool {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.sh");
    std::fs::write(&path, script).unwrap();
    let mut check = std::process::Command::new(shell);
    check.arg("-n").arg(path).output().unwrap().status.success()
}

#[test]
fn test_1455_the_finding_covers_the_line() {
    let result = lint_shell("#!/bin/sh\nif a\n  b c\nfi\n");
    let found = result.diagnostics.iter().find(|d| d.code == "SC1073");
    let span = found.unwrap().span;
    let place = [span.start_line, span.start_col, span.end_line, span.end_col];
    assert_eq!(place, [4, 1, 4, 3]);
}

#[test]
fn test_1455_a_script_that_no_shell_reads_is_an_error() {
    for (body, line, text) in [
        (
            "if true; then\n  echo a\n",
            3,
            "expected `fi` for the `if` of line 2, found end of input",
        ),
        (
            "for a in 1 2; do\n  echo \"$a\"\n",
            3,
            "expected `done` for the `for` of line 2, found end of input",
        ),
        (
            "while true; do\n  echo a\n",
            3,
            "expected `done` for the `while` of line 2, found end of input",
        ),
        (
            "until true; do\n  echo a\n",
            3,
            "expected `done` for the `until` of line 2, found end of input",
        ),
        ("case \"$1\" in\na) echo a ;;\n", 2, "unterminated `case`"),
        (
            "if true\n  echo a\nfi\n",
            4,
            "expected `then` for the `if` of line 2, found `fi`",
        ),
        (
            "f() {\n  echo a\n",
            3,
            "expected `}` for the `{` of line 2, found end of input",
        ),
        ("(\n  echo a\n", 3, "expected `)`"),
        ("echo a\nfi\n", 3, "unexpected `fi`"),
        ("echo a )\n", 2, "unexpected `)`"),
        (
            "if true; then\n  if false; then\n    echo a\n  fi\n",
            5,
            "for the `if` of line 2",
        ),
        ("for a in 1 2\n  echo \"$a\"\ndone\n", 3, "expected `do`"),
        ("x=$(echo a\n", 2, "expected `)`"),
        ("echo a | | cat\n", 2, "empty command before `|`"),
        ("echo a &&\n", 2, "empty command before end of input"),
    ] {
        let script = format!("#!/bin/sh\n{body}");
        assert!(
            !accepts("dash", &script) && !accepts("bash", &script),
            "{script}"
        );
        let found = findings(&script);
        assert_eq!(found.len(), 1, "{script}{found:?}");
        assert_eq!(found[0].0, line, "{script}{found:?}");
        assert!(found[0].1.contains(text), "{script}{found:?}");
    }
}

#[test]
fn test_1455_a_script_that_bash_reads_has_no_error() {
    for body in [
        "if true; then echo a; fi\n",
        "",
        "# if true; then\n",
        "echo 'if true; then'\n",
        "cat <<EOF\nif true; then\nEOF\n",
        // bash warns and reads on. SC1044 is about these.
        "cat <<EOF\nno end\n",
        "cat <<EOF",
        // What the parser does not model.
        "exec {fd}>/dev/null\necho a\n",
        "a[$(echo 1)]=2\n",
        "eval 'if true'\n",
        "sh -c 'for'\n",
        "for ((i = 0; i < 3; i++)); do echo \"$i\"; done\n",
        "select a in 1 2; do break; done\n",
        "[[ a == b && ( c < d || ! -f x ) ]] || (( 1 + 2 ))\n",
        "f() (echo a); function g { echo b; }; coproc cat\n",
        "x=(1 2 [5]=3); y=${x[@]:1}; diff <(echo a) <(echo b)\n",
        "case a in (a|b) echo c ;;& *) echo d ;& e) ;; esac\n",
    ] {
        let script = format!("#!/bin/bash\n{body}");
        assert!(accepts("bash", &script), "{script}");
        assert_eq!(findings(&script), [], "{script}");
    }
}

/// `bash -n` does not run `shopt`, so it rejects this script. bash itself runs it.
#[test]
fn test_1455_an_extended_pattern_is_no_error() {
    let script = "#!/bin/bash\nshopt -s extglob\necho @(a|b) !(*.c)\n";
    assert_eq!(findings(script), []);
}

#[test]
fn test_1455_another_shell_is_not_judged() {
    let body = "for f (*.c) { print $f }\nif [[ -f a ]] { print b }\n";
    assert_eq!(findings(&format!("#!/bin/bash\n{body}")).len(), 1);
    for head in [
        "#!/usr/bin/env bash",
        "#!/usr/bin/env -S bash",
        "#!/usr/bin/env A=1 bash",
        "#!/bin/sh",
    ] {
        assert_eq!(findings(&format!("{head}\n{body}")).len(), 1, "{head}");
    }
    for head in [
        "#!/usr/bin/env zsh",
        "#!/bin/ksh",
        "# shellcheck shell=zsh",
        "#!/usr/bin/fish",
        "#!/usr/bin/env bats",
    ] {
        assert_eq!(findings(&format!("{head}\n{body}")), [], "{head}");
    }
}

#[test]
fn test_1455_an_open_quote_is_one_finding() {
    let found = lint_shell("#!/bin/sh\necho \"a\necho b\n").diagnostics;
    let errors: Vec<_> = found
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .collect();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(errors[0].code, "SC1078");
}

fn lint(name: &str, text: &str, options: &[&str]) -> assert_cmd::assert::Assert {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(name);
    std::fs::write(&path, text).unwrap();
    let mut bashrs = Command::cargo_bin("bashrs").unwrap();
    bashrs.arg("lint").args(options).arg(path).assert()
}

#[test]
fn test_1455_lint_ends_with_2_and_can_be_told_not_to() {
    let script = "#!/bin/sh\nif true; then\n  echo a\n";
    lint("a.sh", script, &[])
        .code(2)
        .stdout(predicate::str::contains("SC1073"));
    lint("a.sh", script, &["--ignore", "SC1073"]).success();
    let disabled = script.replace("#!/bin/sh\n", "#!/bin/sh\n# shellcheck disable=SC1073\n");
    lint("a.sh", &disabled, &[]).success();
    lint("a.zsh", "for f (*.c) { print $f }\n", &[])
        .stdout(predicate::str::contains("SC1073").not());
}

#[test]
fn test_1455_parts_of_a_script_are_not_judged() {
    let recipe = "all:\n\tif true; then \\\n\t  echo a; \\\n\tfi\n\n.PHONY: all\n";
    let dockerfile = "FROM debian:12\nRUN if true; then \\\n    echo a; \\\n  fi\n";
    for (name, text) in [("Makefile", recipe), ("Dockerfile", dockerfile)] {
        lint(name, text, &[]).stdout(predicate::str::contains("SC1073").not());
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]

    /// The pieces fall into every order, so most scripts are broken and some are not.
    #[test]
    fn prop_1455_an_error_means_that_bash_rejects_the_script(
        pieces in prop::collection::vec(prop::sample::select(vec![
            "if true; then", "fi", "else", "elif true; then", "for a in 1; do", "done", "while true; do",
            "case a in", "a) echo b ;;", "esac", "f() {", "}", "{", "(", ")", "echo a", "x=$(", "echo 'b'",
            "echo a &&", "cat <<E\nb\nE", "[[ a == b ]]", "echo a |", "! true", "((1 + 1))", "x=(1 2)",
            "then", "do", "# fi", "echo a; echo b", ";;", "true &",
        ]), 1..7)
    ) {
        let script = format!("#!/bin/bash\n{}\n", pieces.join("\n"));
        prop_assert_eq!(findings(&script).is_empty(), accepts("bash", &script), "{}", script);
    }
}
