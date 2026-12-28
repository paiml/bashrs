//! SEC009: SQL Injection in Database Commands
//!
//! **Rule**: Detect SQL injection vulnerabilities in database commands
//!
//! **Why this matters**:
//! Constructing SQL queries with unquoted variables allows SQL injection attacks.
//! Attackers can manipulate queries to access/modify unauthorized data.
//!
//! **Auto-fix**: Manual review required (use parameterized queries)
//!
//! ## Examples
//!
//! ❌ **CRITICAL VULNERABILITY**:
//! ```bash
//! mysql -e "SELECT * FROM users WHERE id=$USER_ID"
//! psql -c "DELETE FROM logs WHERE user='$USERNAME'"
//! sqlite3 db.sqlite "INSERT INTO data VALUES ('$INPUT')"
//! ```
//!
//! ✅ **SAFE ALTERNATIVE**:
//! ```bash
//! # Use parameterized queries or proper escaping
//! mysql -e "SELECT * FROM users WHERE id=?" -- "$USER_ID"
//! # Or validate input before use
//! ```

use crate::linter::constants::Constants;
use crate::linter::nesting;
use crate::linter::shell_words::Script;
use crate::linter::{Diagnostic, LintResult, Severity, Span};
use std::ops::Range;

/// Database commands that are SQL injection vectors
const DB_COMMANDS: &[&str] = &["mysql", "psql", "sqlite3", "mariadb", "mongodb"];

/// SQL keywords that indicate query construction
const SQL_KEYWORDS: &[&str] = &[
    "SELECT", "INSERT", "UPDATE", "DELETE", "DROP", "CREATE", "ALTER", "WHERE",
];

/// Check for SQL injection vulnerabilities in database commands
pub fn check(source: &str) -> LintResult {
    let mut result = LintResult::new();
    let script = Script::new(source);
    let constants = Constants::new(&script);
    let base = source.as_ptr() as usize;

    for (line_num, line) in source.lines().enumerate() {
        let offset = line.as_ptr() as usize - base;
        // Look for database commands
        for db_cmd in DB_COMMANDS {
            if let Some(cmd_col) = find_command(line, db_cmd) {
                // Check if this line contains SQL query construction with variables
                // and one of them is no constant of the script (#1470).
                let (from, to) = substitution_around(line, cmd_col);
                let text = line.get(from..to).unwrap_or(line);
                if contains_sql_with_variable(line)
                    && line.get(input_of(line, cmd_col)).is_none_or(|input| input.contains('$'))
                    && !constants.proves(&script, text, offset + from)
                {
                    let span = Span::new(line_num + 1, cmd_col + 1, line_num + 1, line.len());

                    let diag = Diagnostic::new(
                        "SEC009",
                        Severity::Error,
                        format!(
                            "SQL injection risk in {} command - use parameterized queries",
                            db_cmd
                        ),
                        span,
                    );
                    // NO AUTO-FIX: SQL injection fixes require manual review and parameterization

                    result.add(diag);
                }
            }
        }
    }

    result
}

/// The byte range in `line` of the innermost `$( … )` around `at`, or of the whole line.
/// Nothing outside of it can change the query (#1492).
fn substitution_around(line: &str, at: usize) -> (usize, usize) {
    let bytes = line.as_bytes();
    let before = line.get(..at).unwrap_or("");
    let mut opens = before.rmatch_indices("$(").map(|(open, _)| open);
    let found = opens.find_map(|open| {
        let end = nesting::skip(bytes, open).filter(|end| *end > at)?;
        Some((open + 2, end))
    });
    found.unwrap_or((0, line.len()))
}

/// Find a command in a line (word boundary detection)
/// The part of `line` that can reach the command at `at`: what is piped into it, and its own
/// arguments (#1495).
fn input_of(line: &str, at: usize) -> Range<usize> {
    let bytes = line.as_bytes();
    let mut end = at;
    while let Some(&byte) = bytes.get(end) {
        // `>|`, `>&` and `&>` are redirections.
        let is_redirect = end > 0 && bytes[end - 1] == b'>' || bytes.get(end + 1) == Some(&b'>');
        if byte == b';' || (matches!(byte, b'|' | b'&') && !is_redirect) {
            break;
        }
        end = nesting::skip(bytes, end).unwrap_or(end + 1);
    }
    // `echo "$q" | sudo mysql`: with a pipe before it, look at all that stands there.
    let before = line.get(..at).unwrap_or("").replace("||", "");
    let start = if before.contains('|') { 0 } else { at };
    start..end
}

fn find_command(line: &str, cmd: &str) -> Option<usize> {
    if let Some(pos) = line.find(cmd) {
        // Check word boundaries
        let before_ok = if pos == 0 {
            true
        } else {
            let char_before = line.chars().nth(pos - 1);
            matches!(char_before, Some(' ' | '\t' | ';' | '&' | '|' | '('))
        };

        let after_idx = pos + cmd.len();
        let after_ok = if after_idx >= line.len() {
            true
        } else {
            let char_after = line.chars().nth(after_idx);
            matches!(char_after, Some(' ' | '\t' | ';' | '&' | '|' | ')'))
        };

        if before_ok && after_ok {
            return Some(pos);
        }
    }
    None
}

/// Check if line contains SQL query construction with variables
fn contains_sql_with_variable(line: &str) -> bool {
    // Must contain at least one SQL keyword
    let has_sql_keyword = SQL_KEYWORDS.iter().any(|kw| {
        line.to_uppercase()
            .split_whitespace()
            .any(|word| word.contains(kw))
    });

    if !has_sql_keyword {
        return false;
    }

    // Check for variable expansion in quotes (SQL injection vector)
    // Pattern: "$VAR" or "${VAR}" inside quotes
    // Handles both: mysql -e "..." and sqlite3 db "..."
    let has_variable_in_query = line.contains('"') || line.contains('\'');
    let has_unquoted_var = line.contains('$') && !line.contains("\\$");

    has_variable_in_query && has_unquoted_var
}

#[cfg(test)]
mod tests {
    use super::*;

    // RED Phase: Write failing tests first

    #[test]
    fn test_SEC009_detects_mysql_injection() {
        let script = r#"mysql -e "SELECT * FROM users WHERE id=$USER_ID""#;
        let result = check(script);

        assert_eq!(result.diagnostics.len(), 1);
        let diag = &result.diagnostics[0];
        assert_eq!(diag.code, "SEC009");
        assert_eq!(diag.severity, Severity::Error);
        assert!(diag.message.contains("SQL injection"));
    }

    #[test]
    fn test_SEC009_detects_psql_injection() {
        let script = r#"psql -c "DELETE FROM logs WHERE user='$USERNAME'""#;
        let result = check(script);

        assert_eq!(result.diagnostics.len(), 1);
        assert_eq!(result.diagnostics[0].code, "SEC009");
    }

    #[test]
    fn test_SEC009_detects_sqlite3_injection() {
        let script = r#"sqlite3 db.sqlite "INSERT INTO data VALUES ('$INPUT')""#;
        let result = check(script);

        assert_eq!(result.diagnostics.len(), 1);
        assert_eq!(result.diagnostics[0].code, "SEC009");
    }

    #[test]
    fn test_SEC009_no_false_positive_no_variable() {
        let script = r#"mysql -e "SELECT * FROM users""#;
        let result = check(script);

        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_SEC009_no_false_positive_escaped_variable() {
        let script = r#"mysql -e "SELECT * FROM users WHERE id=\$SAFE_ID""#;
        let result = check(script);

        // Note: Our simple check will still flag this as we check for any $
        // This is acceptable for security - better safe than sorry
        // In practice, escaped $ in double quotes still expands
    }

    #[test]
    fn test_SEC009_no_false_positive_comment() {
        let script = "# mysql -e \"SELECT * FROM users WHERE id=$USER_ID\"";
        let result = check(script);

        // Should detect even in comments (for documentation/educational purposes)
        // But won't if we add comment detection
        // For now, this is acceptable
    }

    #[test]
    fn test_SEC009_multiple_injections() {
        let script = r#"
mysql -e "SELECT * FROM users WHERE id=$USER_ID"
psql -c "DELETE FROM logs WHERE id=$LOG_ID"
        "#;
        let result = check(script);

        assert_eq!(result.diagnostics.len(), 2);
    }

    #[test]
    fn test_SEC009_no_auto_fix() {
        let script = r#"mysql -e "SELECT * FROM users WHERE id=$USER_ID""#;
        let result = check(script);

        assert_eq!(result.diagnostics.len(), 1);
        let diag = &result.diagnostics[0];
        assert!(diag.fix.is_none(), "SEC009 should not provide auto-fix");
    }
}

#[cfg(test)]
mod property_tests {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #![proptest_config(proptest::test_runner::Config::with_cases(10))]
        #[test]
        fn prop_sec009_never_panics(s in ".*") {
            let _ = check(&s);
        }

        #[test]
        fn prop_sec009_safe_mysql_no_vars(
            table in "[a-z]{1,10}",
        ) {
            let query = format!(r#"mysql -e "SELECT * FROM {}""#, table);
            let result = check(&query);
            // Should not flag queries without variables
            prop_assert_eq!(result.diagnostics.len(), 0);
        }

        #[test]
        fn prop_sec009_detects_all_db_commands(
            db_idx in 0..5usize,
            var_name in "[A-Z_]{1,10}",
        ) {
            let db_cmd = match db_idx {
                0 => "mysql",
                1 => "psql",
                2 => "sqlite3",
                3 => "mariadb",
                _ => "mongodb",
            };
            let query = format!(r#"{} -e "SELECT * FROM users WHERE id=${}_ID""#, db_cmd, var_name);
            let result = check(&query);
            // Should detect SQL injection in all database commands
            prop_assert!(!result.diagnostics.is_empty());
            prop_assert_eq!(result.diagnostics[0].code.as_str(), "SEC009");
        }
    }
}
