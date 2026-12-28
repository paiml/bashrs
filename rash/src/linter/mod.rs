//! bashrs Native Linter
//!
//! Provides ShellCheck-equivalent linting for both:
//! - Ingested shell scripts (Bash → Rust conversion)
//! - Generated shell scripts (Rust → Shell transpilation)
//!
//! This linter operates at the AST level, providing deeper semantic analysis
//! than token-based linters.
//!
//! ## Safety Note
//! Linter rules use unwrap() on regex captures after pattern matching.
//! These are checked invariants - if the regex matched, the capture exists.
//! This is a performance optimization for hot paths (linting 1000s of lines).
//! Some rules are placeholders with unused variables/statics during development.
#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
#![allow(clippy::indexing_slicing)]
#![allow(dead_code)]
#![allow(unused_variables)]

pub mod arrays;
pub mod autofix;
mod case_guard;
pub mod citl;
pub mod code_namespace;
pub mod constants;
pub mod diagnostic;
pub mod docker_profiler;
pub mod embedded;
/// Heredoc region scanning shared by all rules (GH-217)
pub mod heredoc;
pub mod ignore_file;
pub mod make_preprocess;
mod nesting;
pub mod output;
pub mod quoted_segments;
pub mod quoting;
mod read_command;
pub mod rule_registry;
pub(crate) mod rule_registry_data_1;
pub(crate) mod rule_registry_data_2;
pub(crate) mod rule_registry_data_3;
pub(crate) mod rule_registry_data_4;
pub mod rules;
/// Word / command-position analysis shared by lint rules (GH-228, GH-229)
pub mod shell_assignments;
pub mod shell_compatibility;
pub mod shell_type;
pub mod shell_words;
pub mod suppression;
/// Intra-file taint analysis shared by the path-safety rules (GH-227)
pub mod taint;
pub(crate) mod tmp_path;

/// Timestamp sink analysis shared by DET002 (GH-230)
pub(crate) mod timestamp_flow;

pub use autofix::{apply_fixes, apply_fixes_to_file, FixOptions, FixResult};
pub use citl::{CitlDiagnostic, CitlExport, CitlSpan, CitlSuggestion, CitlSummary};
pub use diagnostic::{Diagnostic, Fix, FixSafetyLevel, LintResult, Severity, Span};
pub use ignore_file::{IgnoreFile, IgnoreResult};
pub use rule_registry::{get_rule_compatibility, should_apply_rule, RuleMetadata};
pub use rules::{
    lint_dockerfile_with_profile, lint_makefile, lint_shell, lint_shell_with_path, LintProfile,
};
pub use shell_compatibility::ShellCompatibility;
pub use shell_type::{detect_shell_type, ShellType};
pub use suppression::{Suppression, SuppressionManager, SuppressionType};

#[cfg(test)]
mod false_errors_tests;

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "lint_shell_coverage_tests.rs"]
mod lint_shell_coverage_tests;

#[cfg(test)]
#[path = "lexer_context_tests.rs"]
mod lexer_context_tests;

pub(crate) mod rule_registry_data_11;
pub(crate) mod rule_registry_data_12;
pub(crate) mod rule_registry_data_1_more;
pub(crate) mod rule_registry_data_3_more;
pub(crate) mod rule_registry_data_4_more;
#[cfg(test)]
#[path = "rule_registry_tests_s2.rs"]
mod rule_registry_tests_s2;
#[cfg(test)]
#[path = "rule_registry_tests_s3.rs"]
mod rule_registry_tests_s3;
#[cfg(test)]
#[path = "rule_registry_tests_s4.rs"]
mod rule_registry_tests_s4;
#[cfg(test)]
#[path = "rule_registry_tests_s5.rs"]
mod rule_registry_tests_s5;
#[cfg(test)]
#[path = "rule_registry_tests_s6.rs"]
mod rule_registry_tests_s6;
