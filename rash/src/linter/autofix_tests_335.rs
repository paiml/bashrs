//! bashrs#335 — `apply_fixes` spliced a rule's replacement into the line and
//! wrote the result back with nothing checking it was still the same program.
//! 7.3.0 and published 7.4.0 turned a single-quoted trap into a double-quoted
//! one and merged four arguments into one, and `bash -n` accepted both.
//!
//! Two properties a fix may not break, whichever rule emitted it:
//!   1. no two words of a top-level command become one (a fix may add a
//!      word, as `mkdir d` -> `mkdir -p d` does, but never merge two), and
//!   2. no expansion that was literal text becomes an UNQUOTED expansion.
//!
//! The trap rewrite keeps ONE word, so (1) alone cannot see it; (2) can.

use super::*;
use crate::linter::{Diagnostic, Fix, Severity};

/// The exact file from bashrs#335.
const ISSUE_335: &str = r#"#!/usr/bin/env bash
set -euo pipefail
TD=$(mktemp -d)
trap 'rm -rf -- "${TD:?}"' EXIT
assert_row() { local label="$1" want="$2" file="$3" needle="$4"; grep -q "$needle" "$file" && echo "ok $label" || echo "FAIL $label ($want)"; }
printf 'added=1\n' > "$TD/append.yaml"
assert_row 'append one entry' PASS "$TD/append.yaml" 'added=1'
"#;

fn one_fix(source: &str, span: Span, replacement: &str) -> FixResult {
    let mut result = LintResult::new();
    result.add(
        Diagnostic::new("TEST335", Severity::Info, "injected".to_string(), span)
            .with_fix(Fix::new(replacement)),
    );
    apply_fixes(source, &result, &FixOptions::default()).unwrap()
}

#[test]
fn test_335_net_refuses_a_safe_fix_that_merges_words() {
    // 7.4.0's rewrite of the assert_row line: it pairs the CLOSING quote of one
    // string (col 29) with the OPENING quote of the next (col 54). Five words
    // become two.
    let source = "assert_row 'append one entry' PASS \"$TD/append.yaml\" 'added=1'\n";
    let fixed = one_fix(source, Span::new(1, 29, 1, 55), "\" PASS \"$TD/append.yaml\" \"");
    assert_eq!(fixed.fixes_applied, 0, "a word-merging fix was applied");
    assert_eq!(fixed.modified_source.as_deref(), Some(source));
}

#[test]
fn test_335_net_refuses_a_safe_fix_that_unquotes_an_expansion() {
    // 7.4.0's rewrite of the trap line. Still one word -- but ${TD:?} goes from
    // literal text to an unquoted expansion evaluated at definition time.
    let source = "trap 'rm -rf -- \"${TD:?}\"' EXIT\n";
    let fixed = one_fix(source, Span::new(1, 6, 1, 27), "\"rm -rf -- \"${TD:?}\"\"");
    assert_eq!(fixed.fixes_applied, 0, "an unquoting fix was applied");
    assert_eq!(fixed.modified_source.as_deref(), Some(source));
}

#[test]
fn test_335_net_still_applies_a_fix_that_quotes_an_expansion() {
    // CONTROL. SC2086's `$DIR` -> `"$DIR"`: same words, and the expansion goes
    // from unquoted to quoted. A net that refused this would be blocking fixes,
    // not checking them.
    let source = "ls $DIR\n";
    let fixed = one_fix(source, Span::new(1, 4, 1, 8), "\"$DIR\"");
    assert_eq!(fixed.fixes_applied, 1);
    assert_eq!(fixed.modified_source.as_deref(), Some("ls \"$DIR\"\n"));
}

#[test]
fn test_335_default_fix_leaves_the_issue_file_the_same_program() {
    let result = crate::linter::lint_shell(ISSUE_335);
    let fixed = apply_fixes(ISSUE_335, &result, &FixOptions::default()).unwrap();
    let out = fixed.modified_source.expect("not a dry run");
    let before: Vec<&str> = ISSUE_335.lines().collect();
    let after: Vec<&str> = out.lines().collect();
    assert_eq!(after[3], before[3], "the trap line was rewritten");
    assert_eq!(after[6], before[6], "the assert_row line was rewritten");
}

/// The span `test_fix_priority_sc2046_coverage` hand-wrote until #335 (end 22)
/// runs three bytes past `$(cat file.txt)`, so its "quoting" fix also deleted
/// the space before `/dest`: `cp "$(cat file.txt)"est`. That test asserted
/// `contains`, which the corrupted line satisfies. A word merge, refused
/// whichever rule sends it.
#[test]
fn test_335_net_refuses_a_span_that_swallows_the_next_separator() {
    let source = "cp $(cat file.txt) /dest\n";
    let fixed = one_fix(source, Span::new(1, 4, 1, 22), "\"$(cat file.txt)\"");
    assert_eq!(fixed.fixes_applied, 0, "a separator-eating fix was applied");
    assert_ne!(
        fixed.modified_source.as_deref(),
        Some("cp \"$(cat file.txt)\"est\n")
    );
}

/// The idempotency fixes ADD a word (`mkdir d` -> `mkdir -p d`). The net refuses
/// merges, not growth: its first cut demanded equal counts and refused this,
/// breaking `bashrs fix` and `bashrs make lint --fix` on every `mkdir`.
#[test]
fn test_335_net_still_applies_a_fix_that_inserts_a_flag() {
    let fixed = one_fix("mkdir build\n", Span::new(1, 1, 1, 6), "mkdir -p");
    assert_eq!(fixed.fixes_applied, 1);
    assert_eq!(fixed.modified_source.as_deref(), Some("mkdir -p build\n"));
}

/// `is_nested` decides which commands count as top-level. A command that starts
/// inside another command's word (here a backquoted substitution, whose body
/// starts one byte after the backtick) is nested; a later `;`-separated command
/// is top-level.
#[test]
fn test_335_is_nested_marks_a_backquoted_body_only() {
    use crate::linter::shell_words::simple_commands;
    let cmds = simple_commands("echo `date`; printf done\n");
    let named = |name: &str| {
        cmds.iter()
            .find(|c| c.words.first().map(|w| w.literal.as_str()) == Some(name))
            .unwrap_or_else(|| panic!("no command named {name}"))
    };
    // The body starts at column 7, one byte past the backtick at column 6.
    assert_eq!(named("date").words[0].col, 7);
    assert!(
        is_nested(named("date"), &cmds),
        "backquoted body is not nested"
    );
    assert!(!is_nested(named("echo"), &cmds), "outer echo is nested");
    assert!(
        !is_nested(named("printf"), &cmds),
        "command after ';' is nested"
    );
}

/// A fix that removes a substitution (SC2116 shape) keeps the top-level shape,
/// so the net must not refuse it. Two inputs: a `$( … )` and a backquoted one.
#[test]
fn test_335_removing_a_substitution_is_not_a_word_merge() {
    assert!(!rewrite_changes_program(
        "echo $(echo $x)\n",
        "echo $x\n",
        1
    ));
    assert!(!rewrite_changes_program(
        "echo `echo $x` y\n",
        "echo $x y\n",
        1
    ));
}

/// Skipping nested commands must not hide a real top-level merge. Control:
/// `echo a b` -> `echo ab` is a merge, and the nested `$(echo $x)` is skipped.
#[test]
fn test_335_a_top_level_merge_is_still_refused_beside_a_substitution() {
    assert!(rewrite_changes_program("echo a b\n", "echo ab\n", 1));
    assert!(rewrite_changes_program(
        "echo $(echo $x) a b\n",
        "echo $(echo $x) ab\n",
        1
    ));
}
