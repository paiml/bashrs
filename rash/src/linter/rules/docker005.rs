//! DOCKER005: Missing --no-install-recommends (image size optimization)
//!
//! Equivalent to hadolint DL3015
//!
//! **Rule**: apt-get install should use --no-install-recommends
//!
//! **Why this matters**:
//! By default, apt-get installs recommended packages, significantly
//! increasing image size. Use --no-install-recommends to install only
//! required dependencies.
//!
//! ## Examples
//!
//! ❌ **BAD** (installs recommended packages):
//! ```dockerfile
//! RUN apt-get update && apt-get install -y curl
//! ```
//!
//! ✅ **GOOD** (minimal installation):
//! ```dockerfile
//! RUN apt-get update && \
//!     apt-get install -y --no-install-recommends curl && \
//!     rm -rf /var/lib/apt/lists/*
//! ```

use crate::linter::{Diagnostic, LintResult, Severity, Span};

pub fn check(source: &str) -> LintResult {
    let mut result = LintResult::new();

    for (line_num, line) in source.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.contains("apt-get install") && !trimmed.contains("--no-install-recommends") {
            let span = Span::new(line_num + 1, 1, line_num + 1, trimmed.len().min(80));
            let diag = Diagnostic::new(
                "DOCKER005",
                Severity::Info,
                "apt-get install without --no-install-recommends increases image size (hadolint DL3015)".to_string(),
                span,
            );
            result.add(diag);
        }
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_DOCKER005_missing_no_install_recommends() {
        let dockerfile = "RUN apt-get install -y curl\n";
        let result = check(dockerfile);
        assert_eq!(result.diagnostics.len(), 1);
        assert_eq!(result.diagnostics[0].code, "DOCKER005");
    }

    #[test]
    fn test_DOCKER005_has_no_install_recommends() {
        let dockerfile = "RUN apt-get install -y --no-install-recommends curl\n";
        let result = check(dockerfile);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_flags_each_offending_line_with_its_line_number() {
        let dockerfile = "FROM debian\nRUN apt-get update\nRUN apt-get install -y curl\nRUN apt-get install -y git\n";
        let result = check(dockerfile);
        assert_eq!(result.diagnostics.len(), 2);
        assert_eq!(result.diagnostics[0].span.start_line, 3);
        assert_eq!(result.diagnostics[1].span.start_line, 4);
    }

    #[test]
    fn test_span_end_column_is_trimmed_line_length() {
        let line = "RUN apt-get install -y curl";
        let result = check(&format!("    {line}\n"));
        assert_eq!(result.diagnostics.len(), 1);
        assert_eq!(result.diagnostics[0].span.start_col, 1);
        assert_eq!(result.diagnostics[0].span.end_col, line.len());
    }

    #[test]
    fn test_span_end_column_is_capped_at_80() {
        let packages = "p".repeat(120);
        let result = check(&format!("RUN apt-get install -y {packages}\n"));
        assert_eq!(result.diagnostics.len(), 1);
        assert_eq!(result.diagnostics[0].span.end_col, 80);
    }

    #[test]
    fn test_other_apt_get_commands_are_not_flagged() {
        let result = check("RUN apt-get update\nRUN apt-get remove -y curl\n");
        assert!(result.diagnostics.is_empty());
    }

    #[test]
    fn test_empty_source_reports_nothing() {
        assert!(check("").diagnostics.is_empty());
    }
}
