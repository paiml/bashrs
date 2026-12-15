//! SC2120 parity (#1105): a function that reads positional parameters but is
//! only ever called with none is reported. A call that passes arguments, a
//! function that is never called, and a use the rule cannot see are silent.

#![allow(clippy::unwrap_used)]

use bashrs::linter::rules::lint_shell;

fn has_sc2120(script: &str) -> bool {
    lint_shell(script)
        .diagnostics
        .iter()
        .any(|d| d.code == "SC2120")
}

#[test]
fn sc2120_fires_on_uncalled_argument_use() {
    assert!(
        has_sc2120("f() { echo \"$1\"; }\nf\n"),
        "bare call of a function that reads $1 must emit SC2120"
    );
}

#[test]
fn sc2120_silent_when_arguments_passed() {
    assert!(
        !has_sc2120("f() { echo \"$1\"; }\nf \"x\"\n"),
        "a call that passes an argument must not emit SC2120"
    );
}

#[test]
fn sc2120_silent_when_never_called() {
    assert!(!has_sc2120("f() { echo \"$1\"; }\n"));
}

#[test]
fn sc2120_silent_for_single_quoted_reference() {
    assert!(!has_sc2120("f() { echo '$1'; }\nf\n"));
}

#[test]
fn sc2120_silent_when_call_is_hidden_in_double_quotes() {
    // The argument-passing call is inside a double-quoted command substitution,
    // so the rule cannot see it; it must not report the bare call beside it.
    assert!(!has_sc2120("f() { echo \"$1\"; }\nf\nx=\"$(f \"a\")\"\n"));
}

#[test]
fn sc2120_silent_when_argument_is_read_by_nested_function() {
    // `$1` belongs to the inner function `g`; `f` itself reads no arguments.
    assert!(!has_sc2120("f() {\n  g() { echo \"$1\"; }\n  g x\n}\nf\n"));
}

#[test]
fn sc2120_silent_for_real_script_with_nested_helper() {
    // scripts/lint-no-nightly-binary.sh has a nested helper inside `run_self_test`.
    // The file stays silent here because its awk program spans lines (single quotes
    // that the scan does not carry), so this asserts no false positive on the real file;
    // the nested-scope behaviour itself is covered by the reduced test above.
    let script = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../scripts/lint-no-nightly-binary.sh"
    ))
    .unwrap();
    assert!(!has_sc2120(&script));
}

#[test]
fn sc2120_silent_for_command_and_exec_prefixes() {
    // `command f` and `exec f` do not call the function; the rule cannot classify them.
    assert!(!has_sc2120("f() { echo \"$1\"; }\ncommand f\n"));
    assert!(!has_sc2120("f() { echo \"$1\"; }\nexec f\n"));
}

#[test]
fn sc2120_silent_for_name_inside_heredoc_body() {
    // The heredoc line `show` is text for `cat`, not a call of `show`.
    assert!(!has_sc2120(
        "show() { echo \"$1\"; }\ncat <<EOF\nshow\nEOF\n"
    ));
}

#[test]
fn sc2120_silent_for_name_inside_multiline_double_quotes() {
    // The string opened on line 2 continues over line 3; `show` there is text.
    assert!(!has_sc2120(
        "show() { echo \"$1\"; }\necho \"usage:\nshow\n\"\n"
    ));
}

#[test]
fn sc2120_silent_for_backslash_heredoc_delimiter() {
    // `<<\EOF` opens a heredoc too; its body line `show` is text, not a call.
    assert!(!has_sc2120(
        "show() { echo \"$1\"; }\ncat <<\\EOF\nshow\nEOF\n"
    ));
}

#[test]
fn sc2120_silent_for_backslash_continuation_line() {
    // The `f` on the continuation line is an argument of `echo`, not a command.
    assert!(!has_sc2120("f() { echo \"$1\"; }\necho hi \\\n  f\n"));
}

#[test]
fn sc2120_silent_for_escaped_dollar_reads() {
    // `\$1` and `\$@` are literal text; only an unescaped `$` reads a parameter.
    assert!(!has_sc2120("f() { echo \"price \\$1\"; }\nf\n"));
    assert!(!has_sc2120("f() { echo \"cost: \\$@\"; }\nf\n"));
    assert!(!has_sc2120("f() { awk \"{print \\$1}\" file.txt; }\nf\n"));
}

#[test]
fn sc2120_silent_for_pid_followed_by_digit() {
    // `$$` is the shell pid; the `1` after it is literal text, not `$1`.
    assert!(!has_sc2120("f() { echo \"$$1\"; }\nf\n"));
}

#[test]
fn sc2120_fd_redirect_before_word_is_an_argument() {
    // `2>&1` and `>&2` are redirections, so the word after them is an argument.
    assert!(!has_sc2120("f() { echo \"$1\"; }\nf 2>&1 x\n"));
    assert!(!has_sc2120("f() { echo \"$1\"; }\nf >&2 foo\n"));
}

#[test]
fn sc2120_silent_when_braces_are_inside_double_quotes() {
    // A brace in quoted text does not close the body, so the later `$1` is not the outer's.
    assert!(!has_sc2120("f() { echo \"{\"; }\necho \"$1\"\nf\n"));
    assert!(!has_sc2120(
        "f() {\n  g() { echo \"}\" ; echo \"$1\"; }\n  g x\n}\nf\n"
    ));
}

#[test]
fn sc2120_still_reports_bare_call_after_real_reads() {
    // Positive control: the escaped and pid forms are not reads, but the real `$1` is.
    assert!(has_sc2120("f() { echo \"price \\$1\"; echo \"$1\"; }\nf\n"));
    assert!(has_sc2120("f() { echo \"$$ $1\"; }\nf\n"));
}
