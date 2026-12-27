//! REL003: `read` without `-t` timeout
//!
//! **Rule**: Detect `read` commands without `-t` timeout in scripts
//!
//! **Why this matters**:
//! A `read` without timeout will block indefinitely if stdin is closed or
//! no input arrives. In automated scripts (cron, CI, systemd), this causes
//! the script to hang forever. Adding `-t` ensures the script continues.
//!
//! **Auto-fix**: None (timeout value depends on context)
//!
//! ## Examples
//!
//! Bad (blocks forever if no input):
//! ```bash
//! read -p "Enter value: " val
//! ```
//!
//! Good (times out after 30 seconds):
//! ```bash
//! read -t 30 -p "Enter value: " val
//! ```

use crate::linter::read_command::read_commands;
use crate::linter::{Diagnostic, LintResult, Severity, Span};

pub fn check(source: &str) -> LintResult {
    let mut result = LintResult::new();
    let lines: Vec<&str> = source.lines().collect();

    for read in read_commands(source) {
        let line = lines.get(read.line - 1).copied().unwrap_or("");
        // A loop or a pipe feeds this `read`; it does not wait for a person.
        let is_fed = line.trim_start().starts_with("while")
            || line.contains("| read")
            || line.contains("|read");
        if read.flags.contains('t') || is_fed {
            continue;
        }
        result.add(Diagnostic::new(
            "REL003",
            Severity::Info,
            "`read` without `-t` timeout may block indefinitely. Consider adding `-t <seconds>`.",
            Span::new(read.line, read.col, read.line, read.col + 4),
        ));
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_rel003_detects_read_without_timeout() {
        let script = r#"read -p "Enter value: " val"#;
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 1);
        assert_eq!(result.diagnostics[0].code, "REL003");
        assert_eq!(result.diagnostics[0].severity, Severity::Info);
    }

    #[test]
    fn test_rel003_no_flag_with_timeout() {
        let script = r#"read -t 30 -p "Enter value: " val"#;
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_rel003_no_false_positive_comment() {
        let script = "# read val";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_rel003_no_flag_while_read_loop() {
        let script = "while read line; do echo $line; done < file.txt";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_rel003_no_fix_provided() {
        let script = "read val";
        let result = check(script);
        assert!(result.diagnostics[0].fix.is_none());
    }

    #[test]
    fn test_rel003_no_flag_pipe_read() {
        let script = "echo hello | read val";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_rel003_detects_bare_read() {
        let script = "read";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 1);
    }
}
