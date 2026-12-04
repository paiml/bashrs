//! SC2298 parity (#700, master #526): a useless cat is reported as SC2002 only.
//! ShellCheck 0.8.0 reports SC2002 for `cat file | grep pattern`; bashrs also
//! reported SC2298 for the same line.

#![allow(clippy::unwrap_used)]

use bashrs::linter::rules::lint_shell;

#[test]
fn test_useless_cat_reports_sc2002_not_sc2298() {
    let result = lint_shell("#!/bin/bash\ncat file.txt | grep pattern\n");
    assert!(
        result.diagnostics.iter().any(|d| d.code == "SC2002"),
        "SC2002 must fire: {:?}",
        result.diagnostics
    );
    assert!(
        result.diagnostics.iter().all(|d| d.code != "SC2298"),
        "SC2298 must not fire on a useless cat: {:?}",
        result.diagnostics
    );
}

fn assert_one_sc2002_no_sc2298(source: &str) {
    let result = lint_shell(source);
    let sc2002 = result
        .diagnostics
        .iter()
        .filter(|d| d.code == "SC2002")
        .count();
    assert_eq!(
        sc2002, 1,
        "exactly one SC2002 for {source:?}: {:?}",
        result.diagnostics
    );
    assert!(
        result.diagnostics.iter().all(|d| d.code != "SC2298"),
        "SC2298 must not fire for {source:?}: {:?}",
        result.diagnostics
    );
}

#[test]
fn test_sc2002_pipe_with_command_on_next_line() {
    assert_one_sc2002_no_sc2298("#!/bin/bash\ncat file.txt |\n  grep pattern\n");
}

#[test]
fn test_sc2002_pipe_with_line_continuation() {
    assert_one_sc2002_no_sc2298("#!/bin/bash\ncat file.txt | \\\n  grep pattern\n");
}

#[test]
fn test_sc2002_pipe_to_quoted_variable_command() {
    assert_one_sc2002_no_sc2298("#!/bin/bash\ncat file.txt | \"$cmd\"\n");
}

#[test]
fn test_sc2002_pipe_to_absolute_path_command() {
    assert_one_sc2002_no_sc2298("#!/bin/bash\ncat file.txt | /usr/bin/grep x\n");
}

#[test]
fn test_cat_with_option_and_pipe_stays_quiet() {
    let result = lint_shell("#!/bin/bash\ncat -n file | grep x\n");
    assert!(
        result.diagnostics.iter().all(|d| d.code != "SC2002"),
        "SC2002 must not fire for cat -n: {:?}",
        result.diagnostics
    );
}

#[test]
fn test_cat_with_two_files_and_pipe_stays_quiet() {
    let result = lint_shell("#!/bin/bash\ncat a b | grep x\n");
    assert!(
        result.diagnostics.iter().all(|d| d.code != "SC2002"),
        "SC2002 must not fire for two files: {:?}",
        result.diagnostics
    );
}

#[test]
fn test_sc2002_pipe_to_dot_slash_script() {
    assert_one_sc2002_no_sc2298("#!/bin/bash\ncat file | ./process.sh\n");
}

#[test]
fn test_sc2002_pipe_to_unquoted_variable_command() {
    assert_one_sc2002_no_sc2298("#!/bin/bash\ncat file | $cmd\n");
}

#[test]
fn test_sc2002_pipe_to_tilde_path_command() {
    assert_one_sc2002_no_sc2298("#!/bin/bash\ncat file | ~/bin/x\n");
}

#[test]
fn test_logical_or_after_cat_stays_quiet() {
    let result = lint_shell("#!/bin/bash\ncat file || echo missing\n");
    assert!(
        result.diagnostics.iter().all(|d| d.code != "SC2002"),
        "SC2002 must not fire for a logical or: {:?}",
        result.diagnostics
    );
}
