fn default_very_high_risk_target() -> f64 {
    92.5
}
fn default_high_risk_target() -> f64 {
    87.5
}

impl Default for RiskBasedConfig {
    fn default() -> Self {
        Self {
            very_high_risk_mutation_target: 92.5,
            very_high_risk_components: vec![],
            high_risk_mutation_target: 87.5,
            high_risk_components: vec![],
        }
    }
}

impl GateConfig {
    /// Load configuration from `.pmat-gates.toml` file
    pub fn load(path: &Path) -> Result<Self, GateConfigError> {
        let content = fs::read_to_string(path).map_err(|e| GateConfigError::Io {
            path: path.to_path_buf(),
            source: e,
        })?;

        toml::from_str(&content).map_err(|e| GateConfigError::Parse {
            path: path.to_path_buf(),
            source: e,
        })
    }

    /// Load from default locations or return default config
    pub fn load_or_default() -> Self {
        // Try current directory first
        if let Ok(config) = Self::load(Path::new(".pmat-gates.toml")) {
            return config;
        }

        // Try project root (look for Cargo.toml)
        let mut current = std::env::current_dir().unwrap_or_default();
        loop {
            let candidate = current.join(".pmat-gates.toml");
            if candidate.exists() {
                if let Ok(config) = Self::load(&candidate) {
                    return config;
                }
            }
            if !current.pop() {
                break;
            }
        }

        // Return default configuration
        Self::default()
    }

    /// Get gates for a specific tier
    pub fn gates_for_tier(&self, tier: Tier) -> &[String] {
        match tier {
            Tier::Tier1 => &self.tiers.tier1_gates,
            Tier::Tier2 => &self.tiers.tier2_gates,
            Tier::Tier3 => &self.tiers.tier3_gates,
        }
    }
}

/// Errors that can occur during gate configuration
#[derive(Debug)]
pub enum GateConfigError {
    Io {
        path: std::path::PathBuf,
        source: std::io::Error,
    },
    Parse {
        path: std::path::PathBuf,
        source: toml::de::Error,
    },
}

impl std::fmt::Display for GateConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GateConfigError::Io { path, source } => {
                write!(f, "Failed to read {}: {}", path.display(), source)
            }
            GateConfigError::Parse { path, source } => {
                write!(f, "Failed to parse {}: {}", path.display(), source)
            }
        }
    }
}

impl std::error::Error for GateConfigError {}

/// Result of running a quality gate
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GateResult {
    /// Name of the gate
    pub gate_name: String,

    /// Whether the gate passed
    pub passed: bool,

    /// Duration of the check
    pub duration: Duration,

    /// Detailed message
    pub message: String,

    /// Metrics collected (e.g., coverage percentage)
    pub metrics: HashMap<String, f64>,

    /// Violations found
    pub violations: Vec<GateViolation>,
}

/// A specific violation found by a gate
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GateViolation {
    /// File where violation occurred
    pub file: Option<String>,

    /// Line number
    pub line: Option<usize>,

    /// Violation description
    pub description: String,

    /// Severity level
    pub severity: ViolationSeverity,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ViolationSeverity {
    Error,
    Warning,
    Info,
}

/// Quality gate executor
pub struct QualityGate {
    config: GateConfig,
}


/// Program that runs `cargo audit`. Release builds always use `cargo`.
/// Under `cfg(test)` it is a per-thread override, and with none set a
/// path that does not exist: the real `cargo audit` (live advisory DB) is
/// never spawned by a unit test (#542).
#[cfg(not(test))]
fn security_cargo() -> String {
    "cargo".to_string()
}

#[cfg(test)]
thread_local! {
    static TEST_SECURITY_CARGO: std::cell::RefCell<Option<String>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn security_cargo() -> String {
    TEST_SECURITY_CARGO
        .with(|c| c.borrow().clone())
        .unwrap_or_else(|| "/nonexistent/hermetic-cargo-542".to_string())
}

/// Result of running `cargo llvm-cov --fail-under-lines <min>` (#1508).
///
/// Shared by both the CLI (`bashrs gate`) and the library (`QualityGate`)
/// so a coverage gate that cannot measure never silently passes.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum CoverageOutcome {
    /// `cargo-llvm-cov` (or `cargo` itself) is not installed: nothing was measured.
    Absent,
    /// `cargo llvm-cov --fail-under-lines <min>` ran and met the threshold.
    Pass,
    /// `cargo llvm-cov --fail-under-lines <min>` failed or could not be spawned after probing.
    Fail,
}

/// Probe `cargo llvm-cov --version` and, if present, run `cargo llvm-cov --fail-under-lines <min>`.
pub(crate) fn cargo_llvm_cov_outcome(cargo: &str, min_coverage: f64) -> CoverageOutcome {
    let probe = Command::new(cargo)
        .args(["llvm-cov", "--version"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    if !matches!(probe, Ok(status) if status.success()) {
        return CoverageOutcome::Absent;
    }
    let minimum = min_coverage.to_string();
    match Command::new(cargo)
        .args(["llvm-cov", "--fail-under-lines", &minimum])
        .status()
    {
        Ok(status) if status.success() => CoverageOutcome::Pass,
        Ok(_) | Err(_) => CoverageOutcome::Fail,
    }
}

/// Program that runs `cargo llvm-cov`. Release builds always use `cargo`.
/// Under `cfg(test)` it defaults to a nonexistent path so unit tests never
/// recursively spawn `cargo llvm-cov` (#1508).
#[cfg(not(test))]
fn coverage_cargo() -> String {
    "cargo".to_string()
}

#[cfg(test)]
thread_local! {
    static TEST_COVERAGE_CARGO: std::cell::RefCell<Option<String>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn coverage_cargo() -> String {
    TEST_COVERAGE_CARGO
        .with(|c| c.borrow().clone())
        .unwrap_or_else(|| "/nonexistent/hermetic-cargo-1508".to_string())
}

include!("gates_default_qualitygate.rs");

#[cfg(test)]
#[path = "gates_security_hermetic_tests.rs"]
mod gates_security_hermetic_tests;

#[cfg(test)]
#[path = "gates_coverage_hermetic_tests.rs"]
mod gates_coverage_hermetic_tests;
