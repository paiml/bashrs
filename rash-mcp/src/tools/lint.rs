//! `lint`: the findings of `bashrs lint`.

use bashrs::linter::rules::{lint_dockerfile, lint_makefile, lint_shell};
use bashrs::linter::{Diagnostic, FixSafetyLevel, Severity};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub(super) const DESCRIPTION: &str = "Find defects in a shell script, Makefile or Dockerfile: \
unquoted variables, injection, results that differ from run to run, commands that fail the second \
time. Returns each finding with its code, place and, where there is one, the replacement text.";

/// What kind of file the text is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum FileKind {
    #[default]
    Shell,
    Makefile,
    Dockerfile,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LintInput {
    /// The text of the file.
    pub source: String,
    /// What the text is. Without it, a shell script.
    #[serde(default)]
    pub kind: FileKind,
}

impl super::Input for LintInput {
    fn text(&self) -> &str {
        &self.source
    }
}

/// A place in the text. Lines and columns count from 1.
#[derive(Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Place {
    pub line: usize,
    pub column: usize,
    pub end_line: usize,
    pub end_column: usize,
}

/// How far a replacement can be trusted.
#[derive(Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Safety {
    /// The script does the same as before.
    Safe,
    /// The script does the same if the `assumptions` hold.
    SafeWithAssumptions,
    /// The script does something else. Read it before you use it.
    Unsafe,
}

#[derive(Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Replacement {
    /// The new text for the place of the finding.
    pub text: String,
    pub safety: Safety,
    pub assumptions: Vec<String>,
}

#[derive(Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Finding {
    /// The code of the rule, such as `SC2086` or `SEC001`.
    pub code: String,
    /// `error`, `warning`, `risk`, `perf`, `info` or `note`.
    pub severity: String,
    pub message: String,
    pub place: Place,
    /// Left out if bashrs knows no fix.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fix: Option<Replacement>,
}

#[derive(Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct LintOutput {
    /// In the order of the text.
    pub findings: Vec<Finding>,
    pub errors: usize,
    pub warnings: usize,
}

/// The findings in `input`, as `bashrs lint` reports them.
///
/// ```
/// use rash_mcp::tools::lint::{lint, FileKind, LintInput};
///
/// let source = "#!/bin/sh\nrm -r $1\n".to_string();
/// let found = lint(&LintInput { source, kind: FileKind::Shell });
/// assert!(found.findings.iter().any(|f| f.code == "SC2086" && f.place.line == 2));
/// ```
#[must_use]
pub fn lint(input: &LintInput) -> LintOutput {
    let result = match input.kind {
        FileKind::Shell => lint_shell(&input.source),
        FileKind::Makefile => lint_makefile(&input.source),
        FileKind::Dockerfile => lint_dockerfile(&input.source),
    };
    let mut found = result.diagnostics;
    found.sort_by(|a, b| {
        let place = |d: &Diagnostic| (d.span.start_line, d.span.start_col);
        (place(a), &a.code).cmp(&(place(b), &b.code))
    });
    let count = |severity| found.iter().filter(|d| d.severity == severity).count();
    LintOutput {
        errors: count(Severity::Error),
        warnings: count(Severity::Warning),
        findings: found.iter().map(finding).collect(),
    }
}

fn finding(diagnostic: &Diagnostic) -> Finding {
    let span = &diagnostic.span;
    // An unsafe fix has no text of its own. With an empty one, the place would be deleted.
    let fix = diagnostic.fix.as_ref().filter(|fix| !fix.is_unsafe());
    let fix = fix.map(|fix| Replacement {
        text: fix.replacement.clone(),
        safety: match fix.safety_level {
            FixSafetyLevel::Safe => Safety::Safe,
            FixSafetyLevel::SafeWithAssumptions => Safety::SafeWithAssumptions,
            FixSafetyLevel::Unsafe => Safety::Unsafe,
        },
        assumptions: fix.assumptions.clone(),
    });
    Finding {
        code: diagnostic.code.clone(),
        severity: diagnostic.severity.to_string(),
        message: diagnostic.message.clone(),
        place: Place {
            line: span.start_line,
            column: span.start_col,
            end_line: span.end_line,
            end_column: span.end_col,
        },
        fix,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn codes(source: &str, kind: FileKind) -> Vec<String> {
        let source = source.to_string();
        let found = lint(&LintInput { source, kind });
        found.findings.into_iter().map(|f| f.code).collect()
    }

    #[test]
    fn test_1418_lint_uses_the_rules_of_the_kind() {
        let makefile = "all:\n    echo hi\n";
        assert!(codes(makefile, FileKind::Makefile).contains(&"MAKE008".to_string()));
        assert!(!codes(makefile, FileKind::Shell).contains(&"MAKE008".to_string()));
        let dockerfile = "FROM debian:latest\nRUN apt-get install -y curl\n";
        let found = codes(dockerfile, FileKind::Dockerfile);
        assert!(found.iter().any(|c| c.starts_with("DOCKER")), "{found:?}");
    }

    #[test]
    fn test_1418_lint_counts_and_orders_its_findings() {
        let source = "#!/bin/sh\neval \"$1\"\nrm -r $2\necho $3\n".to_string();
        let kind = FileKind::Shell;
        let found = lint(&LintInput { source, kind });
        let lines: Vec<_> = found.findings.iter().map(|f| f.place.line).collect();
        assert!(lines.is_sorted(), "{lines:?}");
        let of = |name: &str| found.findings.iter().filter(|f| f.severity == name).count();
        assert_eq!((found.errors, found.warnings), (of("error"), of("warning")));
        assert!(found.errors > 0 && found.warnings > 0);
        let quoted = found.findings.iter().find(|f| f.code == "SC2086");
        let fix = quoted.and_then(|f| f.fix.as_ref()).expect("a fix");
        assert_eq!((fix.text.as_str(), &fix.safety), ("\"$2\"", &Safety::Safe));
    }

    #[test]
    fn test_1504_advice_without_a_text_is_no_replacement() {
        let source = "#!/bin/sh\nn=$RANDOM\ntouch /tmp/a.log\n".to_string();
        let kind = FileKind::Shell;
        let found = lint(&LintInput { source, kind }).findings;
        for code in ["DET001", "REL005"] {
            let finding = found.iter().find(|f| f.code == code).expect(code);
            assert!(finding.fix.is_none(), "{code}");
        }
    }
}
