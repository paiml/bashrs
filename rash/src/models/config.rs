use crate::validation::ValidationLevel;
use serde::{Deserialize, Serialize};

/// Configuration options for transpilation.
///
/// `optimize` and `validation_level` change what [`transpile`](crate::transpile) does. The other
/// fields have no effect on it yet: every script is POSIX sh.
///
/// # Examples
///
/// ## Default Configuration
///
/// ```rust
/// use bashrs::Config;
///
/// let config = Config::default();
/// assert_eq!(config.optimize, true);
/// ```
///
/// ## Custom Configuration
///
/// ```rust
/// use bashrs::Config;
/// use bashrs::validation::ValidationLevel;
///
/// let config = Config {
///     validation_level: Some(ValidationLevel::Strict),
///     optimize: false,
///     ..Config::default()
/// };
/// ```
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    /// Has no effect yet: every script is POSIX sh
    pub target: ShellDialect,

    /// Has no effect yet, except that `bashrs build --emit-proof` writes it down
    pub verify: VerificationLevel,

    /// Read by `bashrs build` only: write a record of the build. It proves nothing
    pub emit_proof: bool,

    /// Enable IR optimization passes
    pub optimize: bool,

    /// ShellCheck validation level
    pub validation_level: Option<ValidationLevel>,

    /// Has no effect yet
    pub strict_mode: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            target: ShellDialect::Posix,
            verify: VerificationLevel::Strict,
            emit_proof: false,
            optimize: true,
            validation_level: Some(ValidationLevel::Minimal),
            strict_mode: false,
        }
    }
}

/// Target shell dialect for generated scripts.
///
/// Has no effect yet: `bashrs` writes POSIX sh, which runs in all of these shells.
///
/// # Examples
///
/// ```rust
/// use bashrs::models::ShellDialect;
///
/// let dialect = ShellDialect::Posix;
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShellDialect {
    /// POSIX sh - maximum compatibility
    Posix,

    /// Bash (version 3.2+)
    Bash,

    /// Debian Almquist Shell
    Dash,

    /// Almquist Shell (BusyBox)
    Ash,
}

/// Level of verification.
///
/// Has no effect on the script yet. [`ValidationLevel`] sets how much of it is checked.
///
/// # Examples
///
/// ```rust
/// use bashrs::models::VerificationLevel;
///
/// let level = VerificationLevel::Strict;
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VerificationLevel {
    /// None
    None,

    /// Basic
    Basic,

    /// Strict, the default
    Strict,

    /// Paranoid
    Paranoid,
}
