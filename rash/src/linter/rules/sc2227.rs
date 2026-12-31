// SC2227 (BRS0018): Redirection before pipe applies to first command in pipeline
use crate::linter::shell_words::{Script, ScriptCommand};
use crate::linter::{Diagnostic, LintResult, Severity, Span};
use std::collections::{HashMap, HashSet};

fn is_truncating_output(bytes: &[u8], at: usize) -> bool {
    let prev = at.checked_sub(1).and_then(|i| bytes.get(i));
    let next = bytes.get(at + 1);
    !matches!(prev, Some(b'>' | b'<')) && !matches!(next, Some(b'>' | b'&' | b'('))
}

/// Byte offset of a truncating output redirection (`>`, `>|`, `&>`, not `>>`, `>&`, `<>`, `>(`) on `c`.
/// Skips stdout redirections that follow `2>&1` (POSIX stderr-piping idiom `cmd 2>&1 >/dev/null | grep`).
fn output_redirect(source: &str, c: &ScriptCommand) -> Option<usize> {
    let bytes = source.as_bytes();
    c.redirects
        .iter()
        .filter(|(op, _)| *op == b'>')
        .map(|(_, at)| *at)
        .take_while(|&at| bytes.get(at + 1..at + 3) != Some(b"&1"))
        .find(|&at| is_truncating_output(bytes, at))
}

/// Highest pipeline stage index present in `script.code()` for each pipeline id.
fn pipeline_last_stages(script: &Script<'_>) -> HashMap<u32, u32> {
    let mut last: HashMap<u32, u32> = HashMap::new();
    for c in script.code() {
        last.entry(c.pipeline)
            .and_modify(|max| *max = (*max).max(c.stage))
            .or_insert(c.stage);
    }
    last
}

pub fn check(source: &str) -> LintResult {
    let mut result = LintResult::new();
    let script = Script::new(source);
    let last_stages = pipeline_last_stages(&script);
    let mut flagged_lines = HashSet::new();
    let before_pipe = script
        .code()
        .filter(|c| c.stage < last_stages.get(&c.pipeline).copied().unwrap_or(0));
    for at in before_pipe.filter_map(|c| output_redirect(source, c)) {
        let (line, _) = script.position(at);
        if flagged_lines.insert(line) {
            result.add(Diagnostic::new(
                "SC2227",
                Severity::Info,
                "Redirection before pipe applies to first command only. Reorder if this is unexpected"
                    .to_string(),
                Span::new(line, 1, line, script.line(line).len() + 1),
            ));
        }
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
            "cmd 2>&1 | grep x",
            "cmd 2>&1 >/dev/null | grep x",
            "cmd <> f | cat",
            "tee >(wc -l) | grep x",
            "echo hi >| out.txt",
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
            "cmd >/dev/null 2>&1 | grep x",
            "cmd1 &> f1 | cmd2",
            "echo hi >| out.txt | cat",
            "cmd1 > f1 | cmd2 > f2",
            "cmd1 > f1 |\n  cmd2",
            "{ cmd1; cmd2; } > f | process",
        ] {
            assert_eq!(check(code).diagnostics.len(), 1, "{code}");
        }
    }
}
