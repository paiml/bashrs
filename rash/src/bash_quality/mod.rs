//! Bash Quality Tools
//!
//! Comprehensive quality tooling for bash scripts including:
//! - Testing: Run inline tests with GIVEN/WHEN/THEN syntax
//! - Scoring: TDG-style quality scoring (A+ to F)
//! - Coverage: Line and function coverage tracking
//! - Formatting: Bash script formatting (NEW in v6.14.0)
//! - Linting: Smart suppression and file type detection (NEW)
//!
//! This module provides the foundation for making bashrs the "cargo for bash".

pub mod coverage;
#[allow(clippy::expect_used)] // Dockerfile scoring uses expect() for internal invariants
pub mod dockerfile_scoring;
#[allow(clippy::expect_used)] // Formatter uses expect() for internal invariants
pub mod formatter;
#[allow(clippy::expect_used)] // Formatter config uses expect() for internal invariants
pub mod formatter_config;
mod formatter_expr;
pub mod linter;
pub mod scoring;
pub mod scoring_config;
mod source_format;
pub mod testing;

// Re-export for convenience
pub use formatter::Formatter;
pub use formatter_config::FormatterConfig;
pub use scoring_config::{calculate_grade, ScoringWeights};
pub use source_format::FormatError;
