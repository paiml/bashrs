//! SC1073: No shell can read this script
//!
//! # Examples
//!
//! Bad:
//! ```bash
//! if true; then
//!   echo a
//! # no `fi`
//! ```
//!
//! Good:
//! ```bash
//! if true; then
//!   echo a
//! fi
//! ```
//!
//! # Rationale
//!
//! A gate on `bashrs lint` must not be green for a script that cannot run (#1455). ShellCheck uses
//! SC1073 for the same: "Couldn't parse this. Fix to allow more checks."
//!
//! The finding comes from the parser of `bashrs parse`. What that parser does not model, such as
//! `exec {fd}>file`, is no finding. A script for zsh, ksh or fish has another grammar.

use crate::bash_parser::shell_parse::syntax_error;
use crate::linter::shell_type::{detect_shell_type, ShellType};
use crate::linter::{Diagnostic, LintResult, Severity, Span};

pub fn check(source: &str) -> LintResult {
    let mut result = LintResult::new();
    if !is_for_bash_or_sh(source) {
        return result;
    }
    if let Some(error) = syntax_error(source) {
        // At the end of the text the parser stands behind the last line.
        let line = error.line.min(source.lines().count()).max(1);
        let width = source.lines().nth(line - 1).map_or(0, str::len);
        result.add(Diagnostic::new(
            "SC1073",
            Severity::Error,
            format!(
                "The shell cannot read this script: {}",
                error.reason.replace('\r', "\\r")
            ),
            Span::new(line, 1, line, width + 1),
        ));
    }
    result
}

fn is_for_bash_or_sh(source: &str) -> bool {
    let shell = detect_shell_type(std::path::Path::new(""), source);
    matches!(shell, ShellType::Bash | ShellType::Sh) && !names_another_program(source)
}

/// A `#!` line for a program that is neither bash nor a POSIX shell, such as `fish` or `bats`.
fn names_another_program(source: &str) -> bool {
    let Some(command) = source
        .lines()
        .next()
        .and_then(|line| line.strip_prefix("#!"))
    else {
        return false;
    };
    let mut words = command
        .split_whitespace()
        .map(|word| word.rsplit('/').next().unwrap_or(word));
    let program =
        words.find(|word| *word != "env" && !word.starts_with('-') && !word.contains('='));
    program.is_some_and(|name| !["sh", "bash", "dash", "ash", "busybox"].contains(&name))
}
