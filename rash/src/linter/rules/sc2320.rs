// SC2320: This $N expands to the parameter, not a separate word
//
// Only an argument is split. The value of an assignment is not (POSIX 2.9.1, #1459), and
// neither are the operands of `[[ ]]`.
use crate::linter::shell_words::{unquoted, Script, ScriptCommand, WordRole};
use crate::linter::{Diagnostic, LintResult, Severity, Span};

/// Offset of an unquoted `$1` behind a `=` or `:` in an argument of `c`.
fn unquoted_parameter(source: &str, c: &ScriptCommand) -> Option<usize> {
    if c.words().iter().any(|w| w.raw == "[[") {
        return None;
    }
    let args = c.words().iter().filter(|w| w.role == WordRole::Argument);
    args.flat_map(unquoted)
        .filter(|e| e.name.bytes().all(|b| b.is_ascii_digit()) && !e.braced)
        .map(|e| e.col - 1)
        .find(|at| {
            let before = source.get(..*at).unwrap_or("");
            before.trim_end_matches([' ', '\t']).ends_with(['=', ':'])
        })
}

pub fn check(source: &str) -> LintResult {
    let mut result = LintResult::new();
    let script = Script::new(source);
    for c in script.code() {
        let Some(at) = unquoted_parameter(source, c) else {
            continue;
        };
        let (line, _) = script.position(at);
        let text = script.line(line);
        if text.contains("\"$") {
            continue;
        }
        result.add(Diagnostic::new(
            "SC2320",
            Severity::Info,
            "Positional parameter expands as single word. Quote to prevent word splitting: \"$1\""
                .to_string(),
            Span::new(line, 1, line, text.len() + 1),
        ));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(code: &str) -> Vec<usize> {
        let found = check(code).diagnostics;
        found.iter().map(|d| d.span.start_line).collect()
    }

    #[test]
    fn test_sc2320_unquoted_param_in_argument() {
        for code in [
            "dd if=$1",
            "make prefix=$2",
            "cmd --file=$1",
            "scp host:$1 .",
            "echo name: $1",
            "x=$(dd if=$1)",
        ] {
            assert_eq!(lines(code), [1], "{code}");
        }
    }

    #[test]
    fn test_sc2320_multiple() {
        assert_eq!(lines("\ndd if=$1\ndd of=$2\n"), [2, 3]);
        // One report for a line.
        assert_eq!(lines("dd if=$1 of=$2"), [1]);
    }

    /// #1459. The value of an assignment is not split.
    #[test]
    fn test_1459_sc2320_assignments_need_no_quotes() {
        for code in [
            "file=$1",
            "arg=$2",
            "x=$1\ny=$2",
            "val=${VAR:=$1}",
            "url=http://$1",
            "A=$1 cmd",
        ] {
            assert!(lines(code).is_empty(), "{code}");
        }
    }

    #[test]
    fn test_sc2320_ok() {
        for code in [
            r#"file="$1""#,
            r#"dd if="$1""#,
            "[ -f $1 ]",
            "[[ $x == $1 ]]",
            "# dd if=$1",
            "echo '=$1'",
            "echo $1",
            "echo test",
            "result=$(cmd $1)",
            "dd if=$f",
            "dd if=${1}",
            "",
        ] {
            assert!(lines(code).is_empty(), "{code}");
        }
    }
}
