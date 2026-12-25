// Allow multiple crate versions from transitive dependencies (aprender -> wgpu -> foldhash)
#![allow(clippy::multiple_crate_versions)]

//! ML-powered error classification oracle for bashrs.
//!
//! Uses the random forest of aprender to:
//! - Classify shell errors into actionable categories (22, and `Unknown` for the rest)
//! - Suggest fixes based on error patterns
//! - Detect error drift requiring model retraining
//!
//! The classifier runs on the CPU. The feature `gpu` turns on `aprender/gpu`, which the random
//! forest does not use.
//!
//! ## Performance Targets (from depyler-oracle)
//! - Accuracy: >90% (depyler achieved 97.73%)
//! - Training time: <1s
//! - Predictions/sec: >1000
//! - Model size: <1MB (with zstd compression)

// `#[contract]` on the function contracts/binding.yaml binds (CE-4, #1235).
#[macro_use]
extern crate provable_contracts_macros;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeExamples;

use aprender::format::{self, Compression, ModelType, SaveOptions};
use aprender::metrics::drift::{DriftConfig, DriftDetector, DriftStatus};
use aprender::primitives::Matrix;
use aprender::tree::RandomForestClassifier;
use serde::{Deserialize, Serialize};

pub mod categories;
pub mod classifier;
pub mod corpus;
pub mod features;
pub mod selfplay_bundle;
pub mod selfplay_loop;
pub mod selfplay_oracle;
pub mod selfplay_policy;
pub mod selfplay_protocol;
pub mod selfplay_reward;
pub mod selfplay_reward_forks;
pub mod selfplay_sandbox;
pub mod triage;
pub mod triage_data;
pub mod triage_labels;
pub mod triage_metrics;
pub mod triage_model;
pub mod triage_scorers;
pub mod triage_sources;
pub mod triage_train;

pub use categories::ErrorCategory;
pub use classifier::ErrorClassifier;
pub use corpus::{Corpus, TrainingExample};
pub use features::ErrorFeatures;

// CE-6 (#1237): the lint-triage falsification tests are an integration target, which the required
// `cargo nextest run --workspace --lib` job does not run. Compiling the same file into the lib test
// target runs it there too; it still builds as an integration test.
#[cfg(test)]
extern crate self as bashrs_oracle;
#[cfg(test)]
#[path = "../tests/lint_triage_contract_tests.rs"]
mod lint_triage_contract_tests;

/// Error types for the oracle.
#[derive(Debug, thiserror::Error)]
pub enum OracleError {
    /// Model loading/saving error.
    #[error("Model error: {0}")]
    Model(String),
    /// Feature extraction error.
    #[error("Feature extraction error: {0}")]
    Feature(String),
    /// Training error.
    #[error("Training error: {0}")]
    Training(String),
    /// Classification error.
    #[error("Classification error: {0}")]
    Classification(String),
    /// IO error.
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
}

/// Result type for oracle operations.
pub type Result<T> = std::result::Result<T, OracleError>;

/// Classification result with confidence and suggested fix.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ClassificationResult {
    /// Predicted error category.
    pub category: ErrorCategory,
    /// Of a trained [`Oracle`]: the share of the trees that vote for the category (0.0 - 1.0).
    /// Without training: a rule of thumb, see [`ErrorClassifier::confidence`].
    pub confidence: f32,
    /// Suggested fix template.
    pub suggested_fix: Option<String>,
    /// Related fix patterns.
    pub related_patterns: Vec<String>,
}

/// Configuration for the Random Forest classifier.
#[derive(Clone, Debug)]
pub struct OracleConfig {
    /// Number of trees in the forest (default: 100).
    /// IMPORTANT: 100 is sufficient. 10,000 causes 15+ min training!
    pub n_estimators: usize,
    /// Maximum tree depth (default: 10).
    pub max_depth: usize,
    /// Random seed for reproducibility.
    pub random_state: Option<u64>,
}

impl Default for OracleConfig {
    fn default() -> Self {
        Self {
            n_estimators: 100,
            max_depth: 10,
            random_state: Some(42),
        }
    }
}

/// Default model filename.
const DEFAULT_MODEL_NAME: &str = "bashrs_oracle.apr";

/// ML-powered shell error classification oracle.
pub struct Oracle {
    /// Random forest of aprender.
    classifier: RandomForestClassifier,
    /// Configuration used to create the classifier.
    #[allow(dead_code)]
    config: OracleConfig,
    /// Category list for index mapping (kept for model introspection).
    #[allow(dead_code)]
    categories: Vec<ErrorCategory>,
    /// Fix templates per category.
    fix_templates: HashMap<ErrorCategory, Vec<String>>,
    /// Drift detector for retraining triggers.
    drift_detector: DriftDetector,
    /// Historical performance scores.
    performance_history: Vec<f32>,
    /// Whether model has been trained.
    is_trained: bool,
}

impl Default for Oracle {
    fn default() -> Self {
        Self::new()
    }
}

include!("lib_oracle.rs");
