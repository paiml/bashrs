//! SEC003: Command Injection via find -exec with sh -c
//!
//! **Rule**: Detect `{}` embedded in shell command strings within `find -exec sh -c`
//!
//! **Why this matters**:
//! When {} appears inside a shell command string (sh -c '...{}...'), filenames
//! with special characters can lead to command injection. The {} is expanded
//! by find BEFORE the shell parses the string, allowing malicious filenames
//! to inject arbitrary commands.
//!
//! **Important**: Unquoted {} as a separate argument (find -exec rm {} \;) is
//! SAFE because find passes the filename as a single argument. The shell never
//! interprets it.
//!
//! **Auto-fix**: Use positional parameters instead
//!
//! ## Examples
//!
//! ❌ **UNSAFE** (command injection via embedded {}):
//! ```bash
//! find . -exec sh -c 'echo {}' \;
//! find . -exec bash -c "rm {}" \;
//! ```
//!
//! ✅ **SAFE** (use positional parameters):
//! ```bash
//! find . -exec sh -c 'echo "$1"' _ {} \;
//! find . -exec bash -c 'rm "$1"' _ {} \;
//! ```
//!
//! ✅ **SAFE** ({} as separate argument - NOT in shell string):
//! ```bash
//! find . -exec rm {} \;
//! find . -exec chmod 644 {} +
//! ```

use crate::linter::shell_words::{is_exec_predicate, Script};
use crate::linter::{Diagnostic, Fix, LintResult, Severity, Span};
use std::collections::HashSet;

/// Check if a line has the dangerous find -exec pattern and return a diagnostic if so
fn check_find_exec_injection(source: &str, line: &str, line_num: usize) -> Option<Diagnostic> {
    if !line.contains("find ") || !line.contains("-exec") {
        return None;
    }
    if !(line.contains("sh -c") || line.contains("bash -c")) || !line.contains("{}") {
        return None;
    }
    if !is_braces_in_shell_string(line) {
        return None;
    }
    let safe = braces_that_are_arguments(source, line_num + 1);
    let col = find_braces_in_quotes(line, &safe)?;
    let span = Span::new(line_num + 1, col + 1, line_num + 1, col + 3);
    Some(
        Diagnostic::new(
            "SEC003",
            Severity::Error,
            "Command injection: {} embedded in shell string. Use positional params: sh -c 'cmd \"$1\"' _ {}",
            span,
        )
        .with_fix(Fix::new("\"$1\"")),
    )
}

/// Check for {} embedded in shell command strings (dangerous injection vector)
pub fn check(source: &str) -> LintResult {
    if source.is_empty() { return LintResult::new(); }
    let mut result = LintResult::new();
    for (line_num, line) in source.lines().enumerate() {
        if let Some(diag) = check_find_exec_injection(source, line, line_num) {
            result.add(diag);
        }
    }
    result
}

/// The 0-based columns of each `{}` on a line that is a whole argument of the command that `find`
/// runs. It is one, too, if the `find` stands in the text of `sh -c '…'` (#1492).
fn braces_that_are_arguments(source: &str, line_num: usize) -> HashSet<usize> {
    let script = Script::new(source);
    let commands = script.commands();
    let mut out = HashSet::new();
    for (find, run) in commands.iter().zip(commands.iter().skip(1)) {
        if !find.words().last().is_some_and(is_exec_predicate) {
            continue;
        }
        for w in run.words().iter().filter(|w| w.raw == "{}") {
            let (line, col) = script.position(w.col - 1);
            if line == line_num {
                let before = script.line(line).get(..col - 1).unwrap_or("");
                out.insert(before.chars().count());
            }
        }
    }
    out
}

/// `{}` starts at `i`.
fn braces_at(chars: &[char], i: usize) -> bool {
    i + 1 < chars.len() && chars[i] == '{' && chars[i + 1] == '}'
}

/// A `"` at `i` that no backslash precedes.
fn is_unescaped_double_quote(chars: &[char], i: usize) -> bool {
    chars[i] == '"' && (i == 0 || chars[i - 1] != '\\')
}

/// A `'` at `i`.
fn is_single_quote(chars: &[char], i: usize) -> bool {
    chars[i] == '\''
}

/// `{}` appears while inside the quotes that `toggles` opens and closes.
fn braces_inside(chars: &[char], toggles: fn(&[char], usize) -> bool) -> bool {
    let mut inside = false;
    let mut found = false;
    for i in 0..chars.len() {
        if toggles(chars, i) {
            inside = !inside;
        }
        if inside && braces_at(chars, i) {
            found = true;
        }
    }
    found
}

/// Check if {} appears inside a quoted string in the line
fn is_braces_in_shell_string(line: &str) -> bool {
    // Simple heuristic: check for patterns like '...{}...' or "...{}..."
    let chars: Vec<char> = line.chars().collect();
    braces_inside(&chars, is_single_quote) || braces_inside(&chars, is_unescaped_double_quote)
}

/// Find the column position of a {} inside quotes that is not `safe`
fn find_braces_in_quotes(line: &str, safe: &HashSet<usize>) -> Option<usize> {
    let mut in_single = false;
    let mut in_double = false;
    let chars: Vec<char> = line.chars().collect();

    for i in 0..chars.len() {
        if chars[i] == '\'' && !in_double {
            in_single = !in_single;
        }
        if !in_single && is_unescaped_double_quote(&chars, i) {
            in_double = !in_double;
        }
        if (in_single || in_double) && braces_at(&chars, i) && !safe.contains(&i) {
            return Some(i);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    // ===== Tests for DANGEROUS pattern: sh -c with embedded {} =====

    #[test]
    fn test_SEC003_detects_sh_c_with_embedded_braces_single_quote() {
        // DANGEROUS: {} inside shell string - command injection risk
        let script = "find . -exec sh -c 'echo {}' \\;";
        let result = check(script);

        assert_eq!(result.diagnostics.len(), 1);
        let diag = &result.diagnostics[0];
        assert_eq!(diag.code, "SEC003");
        assert_eq!(diag.severity, Severity::Error);
        assert!(diag.message.contains("Command injection"));
    }

    #[test]
    fn test_SEC003_detects_bash_c_with_embedded_braces_double_quote() {
        // DANGEROUS: {} inside shell string with double quotes
        let script = r#"find . -exec bash -c "rm {}" \;"#;
        let result = check(script);

        assert_eq!(result.diagnostics.len(), 1);
    }

    #[test]
    fn test_SEC003_provides_fix_for_injection() {
        let script = "find . -exec sh -c 'cat {}' \\;";
        let result = check(script);

        assert_eq!(result.diagnostics.len(), 1);
        assert!(result.diagnostics[0].fix.is_some());
        let fix = result.diagnostics[0].fix.as_ref().unwrap();
        assert_eq!(fix.replacement, "\"$1\"");
    }

    // ===== Tests for SAFE patterns: {} as separate argument =====

    #[test]
    fn test_SEC003_no_warning_for_standard_find_exec() {
        // SAFE: {} as separate argument - find handles it, shell never sees it
        let script = r#"find . -name "*.sh" -exec chmod +x {} \;"#;
        let result = check(script);

        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_SEC003_no_warning_for_rm_with_braces() {
        // SAFE: {} as separate argument
        let script = "find /tmp -type f -exec rm {} \\;";
        let result = check(script);

        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_SEC003_no_warning_for_batch_mode() {
        // SAFE: {} with + batch mode
        let script = "find . -type f -exec chmod 644 {} +";
        let result = check(script);

        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_SEC003_no_false_positive_no_find() {
        let script = "echo {} something";
        let result = check(script);

        assert_eq!(result.diagnostics.len(), 0);
    }

    // REQ-FP-006: SEC003 MUST NOT flag unquoted {} in find -exec
    // Rationale: {} is handled by find, not the shell. Quoting provides no security benefit.
    #[test]
    fn test_SEC003_no_false_positive_find_exec_standard() {
        // Standard find -exec patterns - {} is handled by find, NOT the shell
        let script = r#"find . -name "*.txt" -exec rm {} \;
find . -type f -exec chmod 644 {} +"#;
        let result = check(script);

        assert_eq!(
            result.diagnostics.len(),
            0,
            "SEC003 must NOT flag {{}} in find -exec - it's handled by find, not the shell"
        );
    }

    #[test]
    fn test_SEC003_no_false_positive_find_execdir() {
        // execdir variant - same principle
        let script = "find . -execdir mv {} {}.bak \\;";
        let result = check(script);

        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_SEC003_safe_positional_params() {
        // SAFE: Using positional parameters correctly
        let script = r#"find . -exec sh -c 'echo "$1"' _ {} \;"#;
        let result = check(script);

        assert_eq!(result.diagnostics.len(), 0);
    }

    // ===== Mutation Coverage Tests - Following SEC001 pattern (100% kill rate) =====

    #[test]
    fn test_mutation_sec003_line_num_calculation() {
        // Tests line number calculation for multiline input
        let bash_code = "# comment\nfind . -exec sh -c 'echo {}' \\;";
        let result = check(bash_code);
        assert_eq!(result.diagnostics.len(), 1);
        // With +1: line 2, With *1: line 0
        assert_eq!(
            result.diagnostics[0].span.start_line, 2,
            "Line number must use +1, not *1"
        );
    }

    #[test]
    fn test_mutation_sec003_column_calculation() {
        // Tests column calculations
        let bash_code = "find . -exec sh -c 'echo {}' \\;";
        let result = check(bash_code);
        assert_eq!(result.diagnostics.len(), 1);
        let span = result.diagnostics[0].span;
        // {} is inside 'echo {}' - position should be after 'echo '
        assert!(
            span.start_col > 20,
            "Start column should be inside the quoted string"
        );
        assert_eq!(
            span.end_col - span.start_col,
            2,
            "Span should cover {{}} (2 chars)"
        );
    }

    #[test]
    fn test_mutation_sec003_double_quotes_detection() {
        // Tests detection in double-quoted strings
        let bash_code = r#"find . -exec bash -c "test {}" \;"#;
        let result = check(bash_code);
        assert_eq!(result.diagnostics.len(), 1);
    }

    #[test]
    fn test_mutation_sec003_requires_find_keyword() {
        // Ensure we only check find commands, not other sh -c
        let bash_code = "sh -c 'echo {}' \\;";
        let result = check(bash_code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_mutation_sec003_requires_exec_flag() {
        // Ensure we require -exec, not just find with sh -c
        let bash_code = "find . -name '*.sh' | sh -c 'echo {}'";
        let result = check(bash_code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    // Issue #87: SEC003 should NOT flag standard find -exec with {} as separate arg
    #[test]
    fn test_SEC003_issue_87_no_false_positive_dirname() {
        // From issue #87 reproduction case
        let script = r#"DIRS=$(find "$CORPUS" -name "Cargo.toml" -exec dirname {} \; 2>/dev/null | sort -u)"#;
        let result = check(script);

        assert_eq!(
            result.diagnostics.len(),
            0,
            "SEC003 must NOT flag {{}} in 'find -exec dirname {{}} \\;' - it's a separate argument, not embedded in shell string"
        );
    }

    #[test]
    fn test_SEC003_issue_87_no_false_positive_command_substitution() {
        // Another common pattern from issue
        let script = "FILES=$(find /path -type f -exec basename {} \\;)";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 0);
    }
}

#[cfg(kani)]
mod kani_proofs {
    use super::*;

    /// linter-security-rules-v1 "SEC rules do NOT false-positive on safe code": for every four-character line
    /// and every index, the three character predicates SEC003 scans with are total (an index at or past the
    /// end gives `braces_at` false, never a panic), `{}` needs both braces in range, and a double quote that
    /// a backslash precedes never toggles the quote state.
    #[kani::proof]
    fn verify_sec003_scan_predicates_are_total_and_respect_escapes() {
        let chars: [char; 4] = kani::any();
        let i: usize = kani::any();
        kani::assume(i < 5);

        if braces_at(&chars, i) {
            assert!(i + 1 < chars.len());
            assert!(chars[i] == '{' && chars[i + 1] == '}');
        }
        if i + 1 >= chars.len() {
            assert!(!braces_at(&chars, i));
        }
        if i < chars.len() {
            if i > 0 && chars[i - 1] == '\\' {
                assert!(!is_unescaped_double_quote(&chars, i));
            }
            if is_unescaped_double_quote(&chars, i) {
                assert!(chars[i] == '"');
            }
            assert!(is_single_quote(&chars, i) == (chars[i] == '\''));
        }
    }
}
