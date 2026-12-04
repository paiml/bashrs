// SC2238: Redirecting to/from command name instead of file
use crate::linter::{Diagnostic, LintResult, Severity, Span};
use regex::Regex;

static REDIRECT_TO_COMMAND: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
    // Match: > word or < word (no path separator), but not >>; group 2 is the word
    Regex::new(r"([^>]>|<)\s*([a-z_][a-z0-9_-]*)\s*($|;|\||&)").unwrap()
});

/// Command names ShellCheck 0.8.0 reports as a redirect target (SC2238), found by
/// probing each name against 0.8.0. A bare word outside this list is taken as a
/// file name and stays silent. Names it does not flag (tar, git, less, ...) stay out.
const COMMAND_NAMES: &[&str] = &[
    "awk", "basename", "bc", "cat", "cd", "chgrp", "chmod", "chown", "cmp", "command", "comm",
    "cp", "cut", "date", "df", "diff", "dirname", "du", "echo", "env", "eval", "exec", "expand",
    "export", "expr", "fold", "find", "grep", "head", "join", "kill", "ln", "ls", "make", "mkdir",
    "more", "mv", "nice", "nl", "nohup", "od", "patch", "paste", "printf", "ps", "pwd", "read",
    "rm", "sed", "set", "sh", "sleep", "sort", "split", "tail", "tee", "test", "time", "touch",
    "tr", "trap", "type", "ulimit", "umask", "uname", "uniq", "unexpand", "unset", "wc", "xargs",
];

pub fn check(source: &str) -> LintResult {
    let mut result = LintResult::new();
    for (line_num, line) in source.lines().enumerate() {
        let line_num = line_num + 1;
        if line.trim_start().starts_with('#') {
            continue;
        }

        let names_command = REDIRECT_TO_COMMAND
            .captures_iter(line)
            .any(|caps| COMMAND_NAMES.contains(&&caps[2]));
        if names_command {
            // Skip if it looks like a file (has extension or path)
            if !line.contains('.') && !line.contains('/') {
                let diagnostic = Diagnostic::new(
                    "SC2238",
                    Severity::Warning,
                    "Redirecting to/from bare word may be a command name. Use ./ or quotes if it's a file"
                        .to_string(),
                    Span::new(line_num, 1, line_num, line.len() + 1),
                );
                result.add(diagnostic);
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn test_sc2238_redirect_to_command() {
        let code = "echo test > grep";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
    }
    #[test]
    fn test_sc2238_redirect_to_file_word_ok() {
        let code = "echo test > output";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }
    #[test]
    fn test_sc2238_redirect_to_file_ok() {
        let code = "echo test > output.txt";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }
    #[test]
    fn test_sc2238_redirect_with_path_ok() {
        let code = "echo test > ./output";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }
    #[test]
    fn test_sc2238_redirect_from_file_word_ok() {
        let code = "cat < input";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }
    #[test]
    fn test_sc2238_comment_skipped() {
        let code = "# echo > output";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }
    #[test]
    fn test_sc2238_redirect_with_slash() {
        let code = "echo test > /tmp/output";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }
    #[test]
    fn test_sc2238_stderr_redirect_file_word_ok() {
        let code = "cmd 2> errors";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }
    #[test]
    fn test_sc2238_no_code() {
        let code = "";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }
    #[test]
    fn test_sc2238_normal_command() {
        let code = "echo test";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }
    #[test]
    fn test_sc2238_append_redirect() {
        let code = "echo data >> logfile";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0); // >> not matched by pattern
    }
}
