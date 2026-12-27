//! DET001: Non-deterministic $RANDOM usage
//!
//! **Rule**: Detect usage of `$RANDOM` which produces non-deterministic output
//!
//! **Why this matters**:
//! Scripts using `$RANDOM` will produce different output on each run,
//! breaking determinism and making testing/debugging harder.
//!
//! **Auto-fix**: Suggest replacing with version-based identifier
//!
//! ## Examples
//!
//! ❌ **BAD** (non-deterministic):
//! ```bash
//! SESSION_ID=$RANDOM
//! ```
//!
//! ✅ **GOOD** (deterministic):
//! ```bash
//! SESSION_ID="session-${VERSION}"
//! ```

use crate::linter::{Diagnostic, Fix, LintResult, Severity, Span};

/// A `#` starts a comment only at the start of the line or after whitespace or `;`.
///
/// After any other character it is part of a word (`a#b`, `$#`), so text that follows it is still code.
fn can_start_comment(prev: Option<char>) -> bool {
    prev.is_none_or(|p| p.is_whitespace() || p == ';')
}

/// Column of `$RANDOM` in the code part of `line`, ignoring comment text.
fn find_random_outside_comment(line: &str) -> Option<usize> {
    let (mut sq, mut dq) = (false, false);
    let mut prev = None;
    for (i, c) in line.char_indices() {
        match c {
            '\'' if !dq => sq = !sq,
            '"' if !sq => dq = !dq,
            '#' if !sq && !dq && can_start_comment(prev) => return None,
            '$' if line[i..].starts_with("$RANDOM") => return Some(i),
            _ => {}
        }
        prev = Some(c);
    }
    None
}

/// Check for $RANDOM usage in shell script
#[contract("linter-det-idem-v1", equation = "determinism_detection")]
pub fn check(source: &str) -> LintResult {
    let mut result = LintResult::new();

    for (line_num, line) in source.lines().enumerate() {
        if let Some(col) = find_random_outside_comment(line) {
            let span = Span::new(
                line_num + 1, // start_line
                col + 1,      // start_col
                line_num + 1, // end_line
                col + 8,      // end_col ($RANDOM is 7 chars, +1 for 1-indexed)
            );

            let fix = Fix::new_unsafe(vec![
                "Option 1: Use version/build ID: SESSION_ID=\"session-${VERSION}\"".to_string(),
                "Option 2: Use timestamp as argument: SESSION_ID=\"$1\"".to_string(),
                "Option 3: Use hash of input: SESSION_ID=$(echo \"$INPUT\" | sha256sum | cut -c1-8)".to_string(),
            ]);

            let diag = Diagnostic::new(
                "DET001",
                Severity::Error,
                "Non-deterministic $RANDOM usage - requires manual fix (UNSAFE)",
                span,
            )
            .with_fix(fix);

            result.add(diag);
        }
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_DET001_detects_random_usage() {
        let script = "SESSION_ID=$RANDOM";
        let result = check(script);

        assert_eq!(result.diagnostics.len(), 1);
        let diag = &result.diagnostics[0];
        assert_eq!(diag.code, "DET001");
        assert_eq!(diag.severity, Severity::Error);
        assert_eq!(
            diag.message,
            "Non-deterministic $RANDOM usage - requires manual fix (UNSAFE)"
        );
    }

    #[test]
    fn test_DET001_provides_fix() {
        let script = "ID=$RANDOM";
        let result = check(script);

        assert!(result.diagnostics[0].fix.is_some());
        let fix = result.diagnostics[0].fix.as_ref().unwrap();
        // UNSAFE fix: no automatic replacement, provides suggestions
        assert_eq!(fix.replacement, "");
        assert!(fix.is_unsafe());
        assert!(!fix.suggested_alternatives.is_empty());
        assert!(fix.suggested_alternatives.len() >= 3);
    }

    #[test]
    fn test_DET001_no_false_positive() {
        let script = "ID=\"session-${VERSION}\"";
        let result = check(script);

        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_DET001_ignores_random_in_comment_535() {
        assert_eq!(check("# uses $RANDOM here").diagnostics.len(), 0);
        assert_eq!(check("  # $RANDOM").diagnostics.len(), 0);
        assert_eq!(check("echo hi # $RANDOM is bad").diagnostics.len(), 0);
        assert_eq!(check("echo \"#\" $RANDOM").diagnostics.len(), 1);
        assert_eq!(check("X=$RANDOM # note").diagnostics.len(), 1);
    }

    #[test]
    fn test_DET001_multiple_random() {
        let script = "A=$RANDOM\nB=$RANDOM";
        let result = check(script);

        assert_eq!(result.diagnostics.len(), 2);
    }
}

#[cfg(kani)]
mod kani_proofs {
    use super::*;

    /// linter-det-idem-v1 "DET rules detect all non-deterministic constructs": the comment cut-off in
    /// `find_random_outside_comment` is `can_start_comment`. A `#` that follows any character other than
    /// whitespace or `;` (so `$#`, `a#b`, `x#$RANDOM`) never starts a comment and cannot hide a `$RANDOM`;
    /// a `#` at the start of the line or after whitespace or `;` always does.
    #[kani::proof]
    fn verify_hash_only_comments_after_a_separator() {
        let p: char = kani::any();
        assert!(can_start_comment(None));
        assert!(can_start_comment(Some(' ')));
        assert!(can_start_comment(Some('\t')));
        assert!(can_start_comment(Some(';')));
        if !p.is_whitespace() && p != ';' {
            assert!(!can_start_comment(Some(p)));
        }
        if can_start_comment(Some(p)) {
            assert!(p.is_whitespace() || p == ';');
        }
    }
}
