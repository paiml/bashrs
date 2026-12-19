//! DOCKER003: Missing apt-get cleanup (image size optimization)

use crate::linter::{Diagnostic, LintResult, Severity, Span};

pub fn check(source: &str) -> LintResult {
    let mut result = LintResult::new();

    // Join continuation lines to handle multi-line RUN commands
    let mut current_run = String::new();
    let mut run_start_line = 0;

    for (line_num, line) in source.lines().enumerate() {
        let trimmed = line.trim();

        // Check if this is the start of a RUN command
        if trimmed.starts_with("RUN ") {
            run_start_line = line_num + 1;
            current_run = trimmed.to_string();
        } else if !current_run.is_empty() {
            // Continue building the RUN command if line ends with backslash
            if current_run.ends_with('\\') {
                current_run.push(' ');
                current_run.push_str(trimmed);
            } else {
                // RUN command complete, check it
                check_run_command(&current_run, run_start_line, &mut result);
                current_run.clear();
            }
        }

        // Check if this is a complete single-line RUN
        if trimmed.starts_with("RUN ") && !trimmed.ends_with('\\') {
            check_run_command(trimmed, line_num + 1, &mut result);
            current_run.clear();
        }
    }

    // Check final RUN if any
    if !current_run.is_empty() {
        check_run_command(&current_run, run_start_line, &mut result);
    }

    result
}

fn check_run_command(run_cmd: &str, line_num: usize, result: &mut LintResult) {
    if run_cmd.contains("apt-get install") {
        // Check if cleanup is present in the same RUN command
        let has_cleanup = run_cmd.contains("rm -rf /var/lib/apt");

        if !has_cleanup {
            let span = Span::new(line_num, 1, line_num, run_cmd.len().min(80));
            let diag = Diagnostic::new(
                "DOCKER003",
                Severity::Warning,
                "apt-get install without cleanup - add 'rm -rf /var/lib/apt/lists/*' to reduce image size".to_string(),
                span,
            );
            result.add(diag);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_run_command_flags_apt_get_install_without_cleanup() {
        let mut result = LintResult::new();
        check_run_command("RUN apt-get install -y curl", 7, &mut result);
        assert_eq!(result.diagnostics.len(), 1);
        let d = &result.diagnostics[0];
        assert_eq!(d.code, "DOCKER003");
        assert_eq!(d.severity, Severity::Warning);
        assert_eq!(d.span, Span::new(7, 1, 7, 27));
    }

    #[test]
    fn check_run_command_takes_line_number_and_length_from_the_input() {
        let mut result = LintResult::new();
        check_run_command("RUN apt-get install -y build-essential", 42, &mut result);
        assert_eq!(result.diagnostics.len(), 1);
        assert_eq!(result.diagnostics[0].span, Span::new(42, 1, 42, 38));
    }

    #[test]
    fn check_run_command_caps_span_end_column_at_80() {
        let long_cmd = format!("RUN apt-get install -y {}", "pkg".repeat(30));
        assert_eq!(long_cmd.len(), 113);
        let mut result = LintResult::new();
        check_run_command(&long_cmd, 3, &mut result);
        assert_eq!(result.diagnostics.len(), 1);
        assert_eq!(result.diagnostics[0].span, Span::new(3, 1, 3, 80));
    }

    #[test]
    fn check_run_command_accepts_cleanup_in_same_command() {
        let mut result = LintResult::new();
        check_run_command(
            "RUN apt-get install -y curl && rm -rf /var/lib/apt/lists/*",
            5,
            &mut result,
        );
        assert!(result.diagnostics.is_empty());
    }

    #[test]
    fn check_run_command_ignores_commands_without_apt_get_install() {
        let mut result = LintResult::new();
        check_run_command("RUN apk add --no-cache curl", 3, &mut result);
        assert!(result.diagnostics.is_empty());
    }
}
