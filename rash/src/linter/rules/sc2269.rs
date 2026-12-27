// SC2269: Use read -r to preserve backslashes
use crate::linter::read_command::read_commands;
use crate::linter::{Diagnostic, LintResult, Severity, Span};

pub fn check(source: &str) -> LintResult {
    let mut result = LintResult::new();
    let lines: Vec<&str> = source.lines().collect();
    for read in read_commands(source) {
        // `read` alone waits for a key; there is no value to mangle.
        if read.flags.contains('r') || !read.has_arguments {
            continue;
        }
        let len = lines.get(read.line - 1).map_or(0, |l| l.len());
        result.add(Diagnostic::new(
            "SC2269",
            Severity::Warning,
            "Use 'read -r' to prevent backslash interpretation".to_string(),
            Span::new(read.line, 1, read.line, len + 1),
        ));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sc2269_read_without_r() {
        let code = "read line";
        assert_eq!(check(code).diagnostics.len(), 1);
    }

    #[test]
    fn test_sc2269_read_with_r_ok() {
        let code = "read -r line";
        assert_eq!(check(code).diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2269_read_with_flags() {
        let code = "read -p 'Enter: ' var";
        assert_eq!(check(code).diagnostics.len(), 1);
    }

    #[test]
    fn test_sc2269_read_with_r_and_flags_ok() {
        let code = "read -r -p 'Enter: ' var";
        assert_eq!(check(code).diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2269_comment() {
        let code = "# read line";
        assert_eq!(check(code).diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2269_empty() {
        assert_eq!(check("").diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2269_normal() {
        assert_eq!(check("echo test").diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2269_readonly_ok() {
        let code = "readonly VAR=value";
        assert_eq!(check(code).diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2269_while_read() {
        let code = "while read line; do";
        assert_eq!(check(code).diagnostics.len(), 1);
    }

    #[test]
    fn test_sc2269_while_read_r_ok() {
        let code = "while read -r line; do";
        assert_eq!(check(code).diagnostics.len(), 0);
    }
}
