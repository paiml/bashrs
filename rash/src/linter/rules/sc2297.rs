// SC2297: An input redirection replaces the piped input
//
// `cat file | sort < other` sorts `other`; what `cat` writes is lost. An output redirection on
// the last command (`cat file | sort > out`) is ordinary shell, and `||` is no pipe (#1448).
use crate::linter::shell_words::{Script, ScriptCommand};
use crate::linter::{Diagnostic, LintResult, Severity, Span};

/// Offset of a `<`, `<<` or `<<<` that sets the standard input of `c`.
fn input_redirect(source: &str, c: &ScriptCommand) -> Option<usize> {
    let bytes = source.as_bytes();
    let is_input = |at: usize| {
        let before = at.checked_sub(1).and_then(|i| bytes.get(i));
        // `3< f` opens another descriptor, `<(cmd)` is an argument.
        let is_other = before.is_some_and(|b| b.is_ascii_digit() && *b != b'0' || *b == b'}');
        !is_other && bytes.get(at + 1) != Some(&b'(')
    };
    let mut inputs = c.redirects.iter().filter(|(op, _)| *op == b'<');
    inputs.find(|(_, at)| is_input(*at)).map(|(_, at)| *at)
}

pub fn check(source: &str) -> LintResult {
    let mut result = LintResult::new();
    let script = Script::new(source);
    for c in script.code().filter(|c| c.stage > 0) {
        // In `a | { b < f; c; }` and `a | if b < f; then c; fi` the pipe is for the block.
        let first = c.words().first().map_or("", |w| w.raw.as_str());
        let is_group = matches!(
            first,
            "{" | "if" | "while" | "until" | "for" | "select" | "case"
        );
        let Some(at) = input_redirect(source, c).filter(|_| !is_group) else {
            continue;
        };
        let (line, _) = script.position(at);
        result.add(Diagnostic::new(
            "SC2297",
            Severity::Warning,
            "This input redirection replaces the piped input. Remove the pipe or the redirection"
                .to_string(),
            Span::new(line, 1, line, script.line(line).len() + 1),
        ));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_1448_sc2297_output_of_the_last_command() {
        let code = "cat file | sort > output";
        assert_eq!(check(code).diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2297_redirect_before_ok() {
        let code = "cat file > output | sort";
        assert_eq!(check(code).diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2297_simple_pipe_ok() {
        let code = "cat file | sort";
        assert_eq!(check(code).diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2297_comment() {
        let code = "# cat | sort > out";
        assert_eq!(check(code).diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2297_empty() {
        assert_eq!(check("").diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2297_normal() {
        assert_eq!(check("echo test").diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2297_redirect_only_ok() {
        let code = "cat < input";
        assert_eq!(check(code).diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2297_input_redirect() {
        let code = "cat file | grep pattern < input";
        assert_eq!(check(code).diagnostics.len(), 1);
    }

    #[test]
    fn test_sc2297_multiple_pipes_ok() {
        let code = "cat | sort | uniq";
        assert_eq!(check(code).diagnostics.len(), 0);
    }

    #[test]
    fn test_1448_sc2297_append_to_a_file() {
        let code = "cat file | sort >> output";
        assert_eq!(check(code).diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2297_every_way_to_replace_the_input() {
        for code in [
            "a | b < f",
            "a | b 0< f",
            "a | b <<< text",
            "a | b | c < f",
            "a |\n b < f",
            "a | # why\n\n b < f",
            "a |\\\n b < f",
            "a | while read -r x; do b < f; done\nc | d < f",
        ] {
            assert_eq!(check(code).diagnostics.len(), 1, "{code}");
        }
    }

    #[test]
    fn test_sc2297_other_redirections() {
        for code in [
            "a | b 3< f",
            "a | b {fd}< f",
            "a | b <(c)",
            "a | b 2>&1",
            "a || b < f",
            "a < f | b",
            "a | { b < f; c; }",
            "a | if b < f; then c; fi",
            "a | while b < f; do c; done",
            "a | (b < f; c)",
        ] {
            assert_eq!(check(code).diagnostics.len(), 0, "{code}");
        }
    }

    #[test]
    fn test_1448_sc2297_which_redirection() {
        let count = |code: &str| check(code).diagnostics.len();
        for code in [
            "a | b < c",
            "a | b 0< c",
            "a | b <<< c",
            "a | b > c < d",
            "a |\nb <c",
            "a | b | c < d",
        ] {
            assert_eq!(count(code), 1, "{code}");
        }
        for code in [
            "a < b | c",
            "a | b > c",
            "a | b 3< c",
            "a | b {fd}< c",
            "a | b <(c)",
            "a || b < c",
            "a | b; c < d",
            "a | while read x < f; do b; done",
            "a | { b < c; d; }",
        ] {
            assert_eq!(count(code), 0, "{code}");
        }
    }

    #[test]
    fn test_1499_sc2297_or_list_group_is_not_a_pipe() {
        let count = |code: &str| check(code).diagnostics.len();
        for code in [
            "#!/bin/sh\nset -eu\ntrue || { echo no >&2; exit 1; }\necho after\n",
            "#!/bin/sh\nset -eu\nrustup --version >/dev/null 2>&1 || true\n",
            "true && { echo ok >&2; exit 1; }",
            "a || { b < f; exit 1; }",
            "a | b || c < f",
            "a && b < f",
            "a | b && c < f",
            "a || {\n  b < f\n  exit 1\n}",
        ] {
            assert_eq!(count(code), 0, "{code}");
        }
        for code in ["a || b | sort < f", "a |& sort < f"] {
            assert_eq!(count(code), 1, "{code}");
        }
    }
}
