//! Pins current SC2281 behaviour for three branches of `is_valid_args_pass`:
//! the `case`, `esac` and trailing `)` arms. Each arm has inputs that must be
//! skipped, plus a control line one step outside the arm that must still be
//! flagged.
//! These tests pin current behaviour, not a verified specification.

use bashrs::linter::rules::sc2281::check;

#[test]
fn test_sc2281_args_pass_case_arm_skips_line() {
    // Control: no `case` keyword, so the concatenation rule still fires.
    assert_eq!(
        check(r#"echo "x$@""#).diagnostics.len(),
        1,
        "control line without `case` must be flagged"
    );
    // The `case` arm skips these two lines (no `=`, `"$@"` not present as a
    // bare quoted argument, so only the `case` branch returns true).
    assert_eq!(
        check(r#"case "x$@" in"#).diagnostics.len(),
        0,
        "`case` line with concatenated \"$@\" must be skipped"
    );
    assert_eq!(
        check(r#"case "pre$@" in"#).diagnostics.len(),
        0,
        "second `case` input with a different prefix must be skipped"
    );
}

#[test]
fn test_sc2281_args_pass_esac_arm_skips_line() {
    // Control: same assignment without `esac` is still flagged by the
    // assignment rule.
    assert_eq!(
        check(r#"msg="$@" ;;"#).diagnostics.len(),
        1,
        "assignment without `esac` must be flagged"
    );
    // The `esac` arm skips these lines even though they contain an
    // assignment of "$@".
    assert_eq!(
        check(r#"*) msg="$@" ;; esac"#).diagnostics.len(),
        0,
        "`esac` line with assignment of \"$@\" must be skipped"
    );
    assert_eq!(
        check(r#"*) all_args="$@" ;; esac"#).diagnostics.len(),
        0,
        "second `esac` input with a different name must be skipped"
    );
}

#[test]
fn test_sc2281_args_pass_close_paren_arm_skips_line() {
    // Control: the same command without a trailing `)` is still flagged by
    // the concatenation rule, so the `)` arm is what skips the line.
    assert_eq!(
        check(r#"out=$(run "x $@"); echo done"#).diagnostics.len(),
        1,
        "line not ending in `)` must be flagged"
    );
    assert_eq!(
        check(r#"out=$(run "x $@")"#).diagnostics.len(),
        0,
        "line ending in `)` with concatenated \"$@\" must be skipped"
    );
    // Trailing whitespace: the `)` check runs on the trimmed line.
    assert_eq!(
        check(r#"out=$(run "x $@")   "#).diagnostics.len(),
        0,
        "trailing whitespace must be trimmed before the `)` check"
    );
    assert_eq!(
        check(r#"  names=$(list "a $@")"#).diagnostics.len(),
        0,
        "second `)` input with indentation must be skipped"
    );
}
