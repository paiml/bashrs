//! SC2162: read without -r will mangle backslashes
//!
//! # Examples
//!
//! Bad:
//! ```bash
//! read line
//! ```
//!
//! Good:
//! ```bash
//! read -r line
//! ```
//!
//! # Rationale
//!
//! Without -r flag, read treats backslashes as escape characters:
//! - `\n` becomes `n` (not newline)
//! - `\\` becomes `\`
//! - Unexpected behavior for most use cases
//!
//! Always use `read -r` unless you specifically need backslash processing.
//!
//! # Auto-fix
//!
//! Add -r flag to read command

use crate::linter::read_command::read_commands;
use crate::linter::{Diagnostic, Fix, LintResult, Severity, Span};

pub fn check(source: &str) -> LintResult {
    let mut result = LintResult::new();

    for read in read_commands(source) {
        // `read` alone waits for a key; there is no value to mangle.
        if read.flags.contains('r') || !read.has_arguments {
            continue;
        }
        let (len, fix) = match &read.name {
            Some(name) => ("read ".len() + name.len(), format!("read -r {name}")),
            None => ("read".len(), "read -r".to_string()),
        };
        // The fix replaces the span, so the span must be exactly the text above.
        let text = source.lines().nth(read.line - 1).unwrap_or("");
        let end = (read.col - 1 + len).min(text.len());
        let is_exact = text
            .get(read.col - 1..end)
            .is_some_and(|t| fix.replacen(" -r", "", 1) == t);
        let diagnostic = Diagnostic::new(
            "SC2162",
            Severity::Info,
            "read without -r will mangle backslashes",
            Span::new(
                read.line,
                read.col,
                read.line,
                read.col + if is_exact { len } else { 4 },
            ),
        );
        let fix = if is_exact { fix } else { "read -r".to_string() };
        result.add(diagnostic.with_fix(Fix::new(fix)));
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sc2162_basic_detection() {
        let script = "read line";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 1);
        assert_eq!(result.diagnostics[0].code, "SC2162");
    }

    #[test]
    fn test_sc2162_autofix() {
        let script = "read line";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 1);
        assert!(result.diagnostics[0].fix.is_some());
        assert_eq!(
            result.diagnostics[0].fix.as_ref().unwrap().replacement,
            "read -r line"
        );
    }

    #[test]
    fn test_sc2162_in_while_loop() {
        let script = "while read line; do echo \"$line\"; done";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 1);
    }

    #[test]
    fn test_sc2162_multiple_variables() {
        let script = "read var1 var2";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 1); // Only matches first var
    }

    #[test]
    fn test_sc2162_false_positive_with_r_flag() {
        let script = "read -r line";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2162_false_positive_in_comment() {
        let script = "# read line";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2162_with_prompt() {
        let script = "read input";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 1);
    }

    #[test]
    fn test_sc2162_underscore_variable() {
        let script = "read user_input";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 1);
    }

    #[test]
    fn test_sc2162_in_function() {
        let script = "get_input() { read value; }";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 1);
    }

    #[test]
    fn test_sc2162_with_ifs() {
        let script = "IFS= read line";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 1);
    }

    #[test]
    fn test_sc2162_read_p_prompt() {
        for s in [
            "read -p \"x\" var",
            "read -s -p \"x\" var",
            "read -p x var",
            "read -n 1 var",
        ] {
            let r = check(s);
            assert_eq!(r.diagnostics.len(), 1, "{s}");
            assert_eq!(r.diagnostics[0].code, "SC2162");
        }
    }

    #[test]
    fn test_sc2162_read_p_with_r_not_flagged() {
        for s in [
            "read -r -p \"x\" var",
            "read -rp \"x\" var",
            "read -p \"x\" -r var",
            "read -s -r var",
        ] {
            assert_eq!(check(s).diagnostics.len(), 0, "{s}");
        }
    }
}
