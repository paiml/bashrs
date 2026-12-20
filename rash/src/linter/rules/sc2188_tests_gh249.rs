//! PMAT-251: SC2188 scope gap (GH-249).
//!
//! `LONE_REDIRECT` was `^\s*[<>]`, so a line beginning with a file-descriptor
//! digit (`2>&1` alone) was never examined at all, while `>&2` alone was
//! reported — both are "redirection without a command". Widened to
//! `^\s*\d*[<>]` in `sc2188.rs`.
//!
//! Each test here runs the issue's own reproducer through the public
//! `lint_shell` entry point, so it exercises the real pipeline: quote
//! masking (SC2188 is quote-sensitive), the code-namespace pass and inline
//! suppression - not just the bare `check()` function.

use crate::linter::lint_shell;

fn codes(src: &str) -> Vec<String> {
    lint_shell(src)
        .diagnostics
        .into_iter()
        .map(|d| d.code)
        .collect()
}

/// Sound: a lone fd-prefixed redirection is reported, exactly like a lone
/// `>&2` already was.
#[test]
fn test_PMAT251_gh249_lone_fd_redirect_is_reported() {
    for src in [
        "#!/bin/sh\n2>&1\n",
        "#!/bin/sh\n2>&1 \n",
        "#!/bin/sh\n1>&2\n",
    ] {
        let cs = codes(src);
        assert!(
            cs.contains(&"SC2188".to_string()),
            "SC2188 must fire on a lone fd-prefixed redirection `{}`, got {:?}",
            src.trim(),
            cs
        );
    }
}

/// Precise: a redirection attached to a real command - before it, after it,
/// or via `exec` - is not a lone redirect and must never be reported.
/// Every one of these is accepted by `dash -n` (measured).
#[test]
fn test_PMAT251_gh249_redirect_attached_to_a_command_is_not_reported() {
    for src in [
        "#!/bin/sh\ncmd 2>&1\n",
        "#!/bin/sh\nexec 2>&1\n",
        "#!/bin/sh\n2>&1 cmd\n",
        "#!/bin/sh\n1>&2 echo hi\n",
        "#!/bin/sh\n3<file cat\n",
    ] {
        let cs = codes(src);
        assert!(
            !cs.contains(&"SC2188".to_string()),
            "SC2188 must NOT fire on a redirection attached to a command `{}`, got {:?}",
            src.trim(),
            cs
        );
    }
}

/// Precise: an fd-prefixed redirection inside a heredoc body, or inside a
/// comment, is text - not a redirection - and must not be reported. The
/// widened regex must not turn a documentation string into a false positive.
#[test]
fn test_PMAT251_gh249_lone_redirect_in_heredoc_or_comment_is_not_reported() {
    let heredoc = "#!/bin/sh\ncat <<EOF\nexample: 2>&1\nEOF\n";
    let comment = "#!/bin/sh\n# 2>&1\necho hi\n";
    for src in [heredoc, comment] {
        let cs = codes(src);
        assert!(
            !cs.contains(&"SC2188".to_string()),
            "SC2188 must NOT fire on text inside a heredoc/comment `{}`, got {:?}",
            src,
            cs
        );
    }
    // Guard the guard: a genuine lone redirect elsewhere in the same kind of
    // script is still caught, so this is not just a rule gone silent.
    let still_fires = "#!/bin/sh\ncat <<EOF\nexample text\nEOF\n2>&1\n";
    assert!(
        codes(still_fires).contains(&"SC2188".to_string()),
        "a real lone redirect after a heredoc must still be reported"
    );
}

/// F-SC2188-NO-LINTER-REGRESSION: folding continuations for SC2188 does not
/// change what the other rules report for the statement after a continued
/// command. The same script written with and without a backslash continuation
/// yields the same codes on its last statement, and SC2188 stays silent.
#[test]
fn test_F_SC2188_continuation_folding_leaves_other_rules_unchanged() {
    let continued = "#!/bin/sh\necho $a \\\n  $b\nrm -rf $c\n";
    let joined = "#!/bin/sh\necho $a   $b\nrm -rf $c\n";
    let last_statement = |src: &str, line: usize| -> Vec<String> {
        lint_shell(src)
            .diagnostics
            .into_iter()
            .filter(|d| d.span.start_line == line)
            .map(|d| d.code)
            .collect()
    };
    let (with, without) = (last_statement(continued, 4), last_statement(joined, 3));
    assert!(
        !without.is_empty(),
        "control: the joined script must draw diagnostics from other rules"
    );
    assert_eq!(
        with, without,
        "the `rm` line keeps its diagnostics at physical line 4"
    );
    assert!(!codes(continued).contains(&"SC2188".to_string()));
}

/// F-SC2188-PURE: folding is a pure function of the input text. The same
/// source gives the same diagnostics (code, line, columns) however many times
/// it is linted and whatever was linted in between, so no state is carried
/// from one script's continuations into the next one's.
#[test]
fn test_F_SC2188_folding_is_a_pure_function_of_the_input() {
    let run = |src: &str| -> Vec<(String, usize, usize, usize)> {
        lint_shell(src)
            .diagnostics
            .into_iter()
            .map(|d| (d.code, d.span.start_line, d.span.start_col, d.span.end_col))
            .collect()
    };
    let sources = [
        "#!/bin/sh\necho a \\\n  > out\n",
        "#!/bin/sh\necho a\n> out\n",
        "#!/bin/sh\necho a \\\r\n  > out\r\n> lone\r\n",
        "#!/bin/sh\n# note \\\n> lone\n",
    ];
    let first: Vec<_> = sources.iter().map(|s| run(s)).collect();
    // Lint them again in the opposite order: any carried state would show.
    let mut again: Vec<_> = sources.iter().rev().map(|s| run(s)).collect();
    again.reverse();
    assert_eq!(first, again, "diagnostics depend on what was linted before");
    assert!(
        first.iter().any(|d| d.iter().any(|x| x.0 == "SC2188")),
        "control: at least one source must draw SC2188"
    );
    assert!(
        first.iter().any(|d| !d.iter().any(|x| x.0 == "SC2188")),
        "control: at least one source must not"
    );
}
