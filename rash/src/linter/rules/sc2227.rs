// SC2227 (BRS0018): Redirection before pipe applies to first command in pipeline
use crate::linter::shell_words::{Script, ScriptCommand};
use crate::linter::{Diagnostic, LintResult, Severity, Span};
use std::collections::{HashMap, HashSet};

/// Byte offset of a truncating output redirection (`>`, not `>>`) on `c`.
fn output_redirect(source: &str, c: &ScriptCommand) -> Option<usize> {
    let bytes = source.as_bytes();
    let is_truncating = |at: usize| {
        let prev_gt = at.checked_sub(1).and_then(|i| bytes.get(i)) == Some(&b'>');
        let next_gt = bytes.get(at + 1) == Some(&b'>');
        !prev_gt && !next_gt
    };
    c.redirects
        .iter()
        .filter(|(op, _)| *op == b'>')
        .find(|(_, at)| is_truncating(*at))
        .map(|(_, at)| *at)
}

pub fn check(source: &str) -> LintResult {
    let mut result = LintResult::new();
    let script = Script::new(source);
    let mut max_stage: HashMap<u32, u32> = HashMap::new();
    for c in script.code() {
        let entry = max_stage.entry(c.pipeline).or_insert(0);
        if c.stage > *entry {
            *entry = c.stage;
        }
    }
    let mut flagged_lines = HashSet::new();
    for c in script.code() {
        if c.stage >= max_stage.get(&c.pipeline).copied().unwrap_or(0) {
            continue;
        }
        let Some(at) = output_redirect(source, c) else {
            continue;
        };
        let (line, _) = script.position(at);
        if !flagged_lines.insert(line) {
            continue;
        }
        result.add(Diagnostic::new(
            "SC2227",
            Severity::Info,
            "Redirection before pipe applies to first command only. Reorder if this is unexpected"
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
    fn test_sc2227_redirect_before_pipe() {
        let code = r#"echo test > file | grep pattern"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
    }
    #[test]
    fn test_sc2227_redirect_after_pipe_ok() {
        let code = r#"echo test | grep pattern > file"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }
    #[test]
    fn test_sc2227_no_redirect_ok() {
        let code = r#"echo test | grep pattern"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }
    #[test]
    fn test_sc2227_multiple_redirects() {
        let code = r#"cmd1 > file1 | cmd2 > file2"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1); // Only first redirect before pipe
    }
    #[test]
    fn test_sc2227_comment_skipped() {
        let code = r#"# echo test > file | grep"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }
    #[test]
    fn test_sc2227_append_redirect() {
        let code = r#"echo data >> log | process"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0); // >> not matched
    }
    #[test]
    fn test_sc2227_stderr_redirect() {
        let code = r#"cmd 2> errors | filter"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
    }
    #[test]
    fn test_sc2227_no_code() {
        let code = "";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }
    #[test]
    fn test_sc2227_simple_command() {
        let code = "echo test";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }
    #[test]
    fn test_sc2227_grouped_commands() {
        let code = r#"{ cmd1; cmd2; } > file | process"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
    }

    #[test]
    fn test_1497_or_list_is_not_a_pipe() {
        for code in [
            "#!/bin/sh\nset -eu\nrustup --version >/dev/null 2>&1 || true\n",
            "#!/bin/sh\nset -eu\ntrue || { echo no >&2; exit 1; }\necho after\n",
            "cmd > file || fallback",
            "cmd >/dev/null 2>&1 || cmd2 | cmd3",
            "cmd > file;cmd2|cmd3",
            "echo \"a > b | c\"",
            "echo 'x > y' | grep x",
            "cmd > file # | comment",
        ] {
            assert_eq!(check(code).diagnostics.len(), 0, "{code}");
        }
    }

    #[test]
    fn test_1497_genuine_redirect_before_pipe_still_flagged() {
        for code in [
            "echo a > f | cat",
            "cmd > f |& grep x",
            "cmd 2> err | filter",
            "{ cmd1; cmd2; } > f | process",
        ] {
            assert_eq!(check(code).diagnostics.len(), 1, "{code}");
        }
    }
}
