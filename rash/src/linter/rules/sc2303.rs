// SC2303: A base prefix such as `2#101` in a script for sh
//
// POSIX knows decimal, octal and hexadecimal constants only (XCU 2.6.4), and dash stops with
// "expecting EOF". bash, ksh and zsh read `base#n` in all arithmetic (#1502).
use crate::linter::quoting::QuotedRegions;
use crate::linter::shell_type::{detect_shell_type, ShellType};
use crate::linter::{Diagnostic, LintResult, Severity, Span};
use regex::Regex;

static ARITHMETIC_BASE_IN_EXPR: std::sync::LazyLock<Regex> =
    std::sync::LazyLock::new(|| Regex::new(r"\(\(\s*\d+#").unwrap());

/// `#!/bin/sh -e` and `#!/bin/dash` count too, which `detect_shell_type` does not know.
fn runs_with_sh(source: &str) -> bool {
    let first = source.lines().next().unwrap_or_default();
    let Some(command) = first.strip_prefix("#!") else {
        return detect_shell_type(std::path::Path::new(""), source) == ShellType::Sh;
    };
    let mut names = command
        .split_whitespace()
        .map(|word| word.rsplit('/').next());
    names.any(|name| matches!(name, Some("sh" | "dash")))
}

pub fn check(source: &str) -> LintResult {
    let mut result = LintResult::new();
    if !runs_with_sh(source) {
        return result;
    }
    let regions = QuotedRegions::analyze(source);
    for (line_num, line) in source.lines().enumerate() {
        let comment = regions.layout().get(line_num).and_then(|l| l.comment);
        let line_num = line_num + 1;
        let line = comment.map_or(line, |at| line.get(..at).unwrap_or(line));
        // An assignment has no finding, although dash stops there too: a script that passes
        // must not fail in a bug fix release. 8.4.0 reports it.
        if ARITHMETIC_BASE_IN_EXPR.is_match(line) && !line.contains('=') {
            let diagnostic = Diagnostic::new(
                "SC2303",
                Severity::Error,
                "sh has no base prefix (N#) in arithmetic. Write the number in decimal, or run the script with bash".to_string(),
                Span::new(line_num, 1, line_num, line.len() + 1),
            );
            result.add(diagnostic);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(script: &str) -> usize {
        check(script).diagnostics.len()
    }

    #[test]
    fn test_sc2303_sh_has_no_base_prefix() {
        for line in ["(( 16#FF ))", "echo $((2#101))", "echo $(( 8#17 + 1 ))"] {
            assert_eq!(count(&format!("#!/bin/sh\n{line}")), 1, "{line}");
            assert_eq!(count(&format!("#!/bin/bash\n{line}")), 0, "{line}");
        }
    }

    #[test]
    fn test_sc2303_other_arithmetic_ok() {
        for line in ["(( x + 5 ))", "# (( 16#FF ))", "", "echo test", "(( 255 ))"] {
            assert_eq!(count(&format!("#!/bin/sh\n{line}")), 0, "{line}");
        }
    }
}
