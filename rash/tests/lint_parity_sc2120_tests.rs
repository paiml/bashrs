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

// Regression classes: each input is a valid script that shellcheck 0.8.0 does not
// report SC2120 on. The rule must stay silent.

#[test]
fn sc2120_class_a_bare_name_in_array_literal() {
    // A name inside `arr=( ... )` is an element, not a call.
    assert!(!has_sc2120("f() { echo \"$1\"; }\narr=(\n  f\n  g\n)\n"));
    assert!(!has_sc2120("f() { echo \"$1\"; }\narr=( f )\n"));
}

#[test]
fn sc2120_class_a_case_pattern_alternation() {
    // `f|g)` is a case pattern, not a pipeline of calls.
    assert!(!has_sc2120(
        "f() { echo \"$1\"; }\ncase \"$x\" in\n  f|g) echo hit ;;\nesac\n"
    ));
}

#[test]
fn sc2120_class_a_regex_alternation_and_space_redefinition() {
    // `(f|g)` in `=~` is a group; `f ()` is a redefinition, not a call.
    assert!(!has_sc2120(
        "f() { echo \"$1\"; }\n[[ $x =~ (f|g) ]] && echo y\n"
    ));
    assert!(!has_sc2120("f() { echo \"$1\"; }\nf () { echo hi; }\n"));
}

#[test]
fn sc2120_class_b_process_substitution_and_backtick_argument() {
    // `<(...)`, `>(...)` and backticks are arguments of the name.
    assert!(!has_sc2120("f() { echo \"$1\"; }\nf <(echo hi)\n"));
    assert!(!has_sc2120("f() { echo \"$1\"; }\nf >(cat)\n"));
    assert!(!has_sc2120("f() { echo \"$1\"; }\nf `echo hi`\n"));
}

#[test]
fn sc2120_class_c_nested_function_with_non_brace_body() {
    // `g() ( ... )` and `g() if ...` are nested definitions; their `$1` is theirs.
    assert!(!has_sc2120("f() {\n  g() ( echo \"$1\" )\n  g x\n}\nf\n"));
    assert!(!has_sc2120(
        "f() {\n  g() if true; then echo \"$1\"; fi\n  g x\n}\nf\n"
    ));
}

#[test]
fn sc2120_class_d_tab_before_comment_and_paren_before_comment() {
    // The text after a tab and `#` is a comment, not a read of `$1`.
    assert!(!has_sc2120("f() {\n\techo hi\t# uses $1 later\n}\nf\n"));
    // `)#` is not analysed; the file stays silent.
    assert!(!has_sc2120("f() { (echo hi)# $1\n}\nf\n"));
}

#[test]
fn sc2120_class_e_dollar_joined_to_next_line() {
    // `$` at a line end and `1` on the next line are not `$1`.
    assert!(!has_sc2120("f() {\n  echo \"total in $\n1 item\"\n}\nf\n"));
}

#[test]
fn sc2120_class_f_set_resets_positional_parameters() {
    // `set --` replaces the function's `$1`.
    assert!(!has_sc2120("f() { set -- a b; echo \"$1\"; }\nf\n"));
}

#[test]
fn sc2120_class_g_single_quote_inside_braced_expansion() {
    // `'$1'` inside `${x:-...}` is a literal to shellcheck.
    assert!(!has_sc2120("f() { echo \"${x:-'$1'}\"; }\nf\n"));
}

#[test]
fn sc2120_silent_for_array_literal_anywhere_in_file() {
    // A file with an array literal anywhere is silent, even when its own call is plain.
    // Shellcheck may report elsewhere; a false negative here is accepted by design.
    assert!(!has_sc2120("f() { echo \"$1\"; }\nf\nitems=(a b)\n"));
}

#[test]
fn sc2120_still_reports_dollar_at_and_hash_reads() {
    assert!(has_sc2120("f() { echo \"$@\"; }\nf\n"));
    assert!(has_sc2120("f() { echo \"$#\"; }\nf\n"));
}

#[test]
fn sc2120_class_a_quoted_redirect_target_hides_the_argument() {
    // `classify` stops at the first `;` even inside quotes, so the `c` after the
    // redirect would be lost; shellcheck sees the argument and stays silent.
    assert!(!has_sc2120("f() { echo \"$1\"; }\nf >\"a;b\" c\n"));
    assert!(!has_sc2120("f() { echo \"$1\"; }\nf 2>\"a|b\" c\n"));
    assert!(!has_sc2120("f() { echo \"$1\"; }\nf >\"a(b\" c\n"));
}

#[test]
fn sc2120_class_b_quoted_command_name_with_argument() {
    // `'f' x` calls f with an argument; the quoted name is invisible to the rule.
    assert!(!has_sc2120("f() { echo \"$1\"; }\nf\n'f' x\n"));
    assert!(!has_sc2120("f() { echo \"$1\"; }\nf\n\"f\" x\n"));
    assert!(!has_sc2120("f() { echo \"$1\"; }\nf\ntrue && 'f' x\n"));
}

#[test]
fn sc2120_class_c_shellcheck_directive_forms_silence_the_file() {
    // Shellcheck honours these directive forms; the rule must not report over them.
    assert!(!has_sc2120(
        "# shellcheck disable=2120\nf() { echo \"$1\"; }\nf\n"
    ));
    assert!(!has_sc2120(
        "# shellcheck disable=all\nf() { echo \"$1\"; }\nf\n"
    ));
    assert!(!has_sc2120(
        "# shellcheck disable=SC2100-SC2200\nf() { echo \"$1\"; }\nf\n"
    ));
    assert!(!has_sc2120(
        "f() { echo \"$1\"; } # shellcheck disable=SC2120\nf\n"
    ));
}

#[test]
fn sc2120_still_reports_bare_call_after_real_reads() {
    // Positive control: the escaped and pid forms are not reads, but the real `$1` is.
    assert!(has_sc2120("f() { echo \"price \\$1\"; echo \"$1\"; }\nf\n"));
    assert!(has_sc2120("f() { echo \"$$ $1\"; }\nf\n"));
}

#[test]
fn sc2120_silent_for_redirect_target_named_like_function() {
    // Class A: `>&f` names a redirect target, not a call of `f`; shellcheck is silent.
    assert!(!has_sc2120("f() { echo \"$1\"; }\necho hi >&f\n"));
    assert!(!has_sc2120("f() { echo \"$1\"; }\necho hi >& f\n"));
    assert!(!has_sc2120("f() { echo \"$1\"; }\necho hi 2>&f\n"));
}

#[test]
fn sc2120_silent_for_dup_with_letter_after_digit() {
    // Class B: `>&2x` is `>&2` then `x`, an argument of f; shellcheck is silent.
    assert!(!has_sc2120("f() { echo \"$1\"; }\nf >&2x\n"));
    assert!(!has_sc2120("f() { echo \"$1\"; }\nf >&-x\n"));
    assert!(!has_sc2120("f() { echo \"$1\"; }\nf >&1x\n"));
}

#[test]
fn sc2120_silent_for_every_redirect_or_process_substitution_form() {
    // Any `<` or `>` outside a comment makes the file not plain: each form silences a
    // bare call of f that would otherwise be reported.
    let forms = [
        "echo hi >x",
        "echo hi >>x",
        "echo hi >&f",
        "echo hi >& f",
        "echo hi >|x",
        "echo hi <x",
        "echo hi <&0",
        "echo hi <>x",
        "echo hi 2>x",
        "echo hi 2>>x",
        "echo hi 2>&1",
        "echo hi 2>&-",
        "echo hi 2>|x",
        "echo hi 3<&0",
        "echo hi 4<>x",
        "echo hi &>x",
        "echo hi &>>x",
        "echo hi <<<x",
        "cat <<EOF\nhi\nEOF",
        "cat 3<<EOF\nhi\nEOF",
        "cat <(true)",
        "echo >(cat)",
        "cat 9<(true)",
        "echo 9>(cat)",
    ];
    for form in forms {
        let code = format!("f() {{ echo \"$1\"; }}\nf\n{form}\n");
        assert!(!has_sc2120(&code), "must be silent for: {form:?}");
    }
}

#[test]
fn sc2120_silent_for_background_ampersand() {
    // A bare `&` (background) is not in the plain grammar: the file is silent.
    assert!(!has_sc2120("f() { echo \"$1\"; }\nf &\n"));
    assert!(!has_sc2120("f() { echo \"$1\"; }\nf&\n"));
    assert!(!has_sc2120("f() { echo \"$1\"; }\nf & f\n"));
}

#[test]
fn sc2120_and_and_still_reports_bare_call() {
    // Positive control: `&&` is a command separator, so the bare call before it is reported.
    assert!(has_sc2120("f() { echo \"$1\"; }\nf && echo ok\n"));
}
