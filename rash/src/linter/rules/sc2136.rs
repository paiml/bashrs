// SC2136: Unexpected 'do' in 'if' statement
//
// The 'do' keyword is for loops (for, while, until, select), not 'if' statements.
// 'if' statements use 'then', not 'do'.
//
// Examples:
// Bad:
//   if [ -f file ]; do echo "exists"; done     // 'do' with if (should be 'then')
//   if true; do command; fi                    // Wrong keyword
//
// Good:
//   if [ -f file ]; then echo "exists"; fi     // 'then' for if statements
//   while [ -f file ]; do echo "exists"; done  // 'do' for while loops
//   for i in 1 2 3; do echo $i; done           // 'do' for for loops
//   if [ "$n" -gt 0 ]; then for l in a b; do echo "$l"; done; fi
//
// Impact: Syntax error, script will fail

use crate::linter::{Diagnostic, LintResult, Severity, Span};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Clause {
    If,
    Elif,
    Loop,
}

fn is_whitespace(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r')
}

fn is_cmd_sep(b: u8) -> bool {
    matches!(b, b';' | b'&' | b'|' | b'(' | b'{')
}

fn is_word_delim(b: u8) -> bool {
    is_whitespace(b) || is_cmd_sep(b) || matches!(b, b')' | b'}')
}

fn skip_single_quoted(bytes: &[u8], start: usize) -> usize {
    bytes[start + 1..]
        .iter()
        .position(|&b| b == b'\'')
        .map_or(bytes.len(), |offset| start + 2 + offset)
}

fn skip_double_quoted(bytes: &[u8], start: usize) -> usize {
    let mut i = start + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i = (i + 2).min(bytes.len()),
            b'"' => return i + 1,
            _ => i += 1,
        }
    }
    bytes.len()
}

fn next_word_end(bytes: &[u8], start: usize) -> usize {
    let mut i = start;
    while i < bytes.len() && !is_word_delim(bytes[i]) {
        match bytes[i] {
            b'\'' => i = skip_single_quoted(bytes, i),
            b'"' => i = skip_double_quoted(bytes, i),
            b'\\' => i = (i + 2).min(bytes.len()),
            _ => i += 1,
        }
    }
    i
}

fn emit_wrong_do(
    clause: Clause,
    start: usize,
    end: usize,
    line_num: usize,
    result: &mut LintResult,
) {
    let message = match clause {
        Clause::If => "'if' statements use 'then', not 'do'. Change 'do' to 'then'",
        Clause::Elif => "'elif' uses 'then', not 'do'. Change 'do' to 'then'",
        Clause::Loop => return,
    };
    result.add(Diagnostic::new(
        "SC2136",
        Severity::Error,
        message.to_string(),
        Span::new(line_num, start + 1, line_num, end + 1),
    ));
}

struct LineScanner<'a> {
    line: &'a str,
    line_num: usize,
    stack: Vec<(Clause, usize)>,
    cmd_pos: bool,
}

impl<'a> LineScanner<'a> {
    fn handle_keyword(&mut self, start: usize, end: usize, result: &mut LintResult) {
        match &self.line[start..end] {
            "if" => self.stack.push((Clause::If, start)),
            "elif" => self.stack.push((Clause::Elif, start)),
            "while" | "until" => self.stack.push((Clause::Loop, start)),
            "for" | "select" => {
                self.stack.push((Clause::Loop, start));
                self.cmd_pos = false;
            }
            "then" => {
                if matches!(self.stack.last(), Some((Clause::If | Clause::Elif, _))) {
                    self.stack.pop();
                }
            }
            "do" => {
                if let Some((clause, clause_start)) = self.stack.pop() {
                    emit_wrong_do(clause, clause_start, end, self.line_num, result);
                }
            }
            "else" | "!" => {}
            _ => self.cmd_pos = false,
        }
    }

    fn step(&mut self, i: usize, result: &mut LintResult) -> Option<usize> {
        let bytes = self.line.as_bytes();
        let b = bytes[i];
        if is_whitespace(b) {
            return Some(i + 1);
        }
        if b == b'#' {
            return None;
        }
        if is_cmd_sep(b) {
            self.cmd_pos = true;
            return Some(i + 1);
        }
        if matches!(b, b')' | b'}') {
            self.cmd_pos = false;
            return Some(i + 1);
        }
        let end = next_word_end(bytes, i);
        if self.cmd_pos {
            self.handle_keyword(i, end, result);
        }
        Some(end)
    }
}

fn check_line(line: &str, line_num: usize, result: &mut LintResult) {
    let mut scanner = LineScanner {
        line,
        line_num,
        stack: Vec::new(),
        cmd_pos: true,
    };
    let mut i = 0;
    while i < line.len() {
        let Some(next) = scanner.step(i, result) else {
            break;
        };
        i = next;
    }
}

pub fn check(source: &str) -> LintResult {
    let mut result = LintResult::new();
    for (idx, line) in source.lines().enumerate() {
        check_line(line, idx + 1, &mut result);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sc2136_if_do() {
        let code = "if [ -f file ]; do echo \"exists\"; done";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
        assert!(result.diagnostics[0].message.contains("'then'"));
    }

    #[test]
    fn test_sc2136_if_then_ok() {
        let code = "if [ -f file ]; then echo \"exists\"; fi";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2136_while_do_ok() {
        let code = "while [ -f file ]; do echo \"exists\"; done";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2136_for_do_ok() {
        let code = "for i in 1 2 3; do echo $i; done";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2136_elif_do() {
        let code = r#"
if [ -f file1 ]; then
    echo "1"
elif [ -f file2 ]; do
    echo "2"
fi
"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
        assert!(result.diagnostics[0].message.contains("'then'"));
    }

    #[test]
    fn test_sc2136_elif_then_ok() {
        let code = r#"
if [ -f file1 ]; then
    echo "1"
elif [ -f file2 ]; then
    echo "2"
fi
"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2136_comment_ok() {
        let code = "# if [ -f file ]; do echo \"test\"";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2136_case_do_ok() {
        let code = r#"
case $var in
    pattern) do_something ;;
esac
"#;
        let result = check(code);
        // do_something is a function name, not keyword
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2136_nested_if_do() {
        let code = r#"
if [ -f outer ]; then
    if [ -f inner ]; do
        echo "nested"
    fi
fi
"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
    }

    #[test]
    fn test_sc2136_multiple_errors() {
        let code = r#"
if [ -f file1 ]; do echo "1"; fi
if [ -f file2 ]; do echo "2"; fi
"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 2);
    }

    #[test]
    fn test_sc2136_issue_1515_for_after_if_then_ok() {
        let code = "#!/bin/bash\nn=1\nif [ \"${n}\" -gt 0 ]; then for l in a b; do echo \"${l}\"; done; fi\n";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2136_while_until_select_after_if_then_ok() {
        let cases = [
            "if [ \"$n\" -gt 0 ]; then while read -r l; do echo \"$l\"; done; fi",
            "if true; then until false; do break; done; fi",
            "if true; then select opt in a b; do echo \"$opt\"; break; done; fi",
        ];
        for code in cases {
            let result = check(code);
            assert_eq!(
                result.diagnostics.len(),
                0,
                "unexpected diagnostic for valid loop after if..then: `{code}`"
            );
        }
    }

    #[test]
    fn test_sc2136_for_after_elif_then_ok() {
        let code = "if false; then echo no; elif [ \"$n\" -gt 0 ]; then for l in a b; do echo \"$l\"; done; fi";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2136_genuine_if_do_bugs_still_caught() {
        let cases = [
            "if [ \"$x\" = 1 ]; do echo hi; fi",
            "if true; do echo hi; done",
            "if [ \"$x\" -gt 0 ]; do for i in a b; do echo \"$i\"; done; fi",
        ];
        for code in cases {
            let result = check(code);
            assert_eq!(
                result.diagnostics.len(),
                1,
                "expected 1 SC2136 diagnostic for `{code}`"
            );
            assert_eq!(result.diagnostics[0].code, "SC2136");
            assert!(result.diagnostics[0].message.contains("'then'"));
        }
    }

    #[test]
    fn test_sc2136_quoted_do_and_arg_do_ok() {
        let cases = [
            "if echo \"a; do\"; then echo ok; fi",
            "if grep -q do file; then echo ok; fi",
            "if [ -f file ]; then echo ok; fi # ; do",
        ];
        for code in cases {
            let result = check(code);
            assert_eq!(
                result.diagnostics.len(),
                0,
                "unexpected diagnostic for `{code}`"
            );
        }
    }
}
