// REPL Configuration Module
//
// Task: REPL-003-001 - ReplConfig struct
// Test Approach: RED → GREEN → REFACTOR → PROPERTY → MUTATION
//
// Quality targets:
// - Unit tests: 3+ scenarios
// - Property tests: 2+ generators
// - Mutation score: ≥90%
// - Complexity: <10 per function

use std::path::PathBuf;
use std::time::Duration;

/// Configuration for the bashrs REPL (Read-Eval-Print Loop).
///
/// `ReplConfig` controls the history and the debug mode of the interactive shell.
///
/// **It protects nothing.** The REPL runs each command with `bash` and the permissions of the
/// user. `max_memory`, `timeout`, `max_depth` and `sandboxed` are stored, and nothing enforces
/// them (#1417). Run a script that you do not trust in a container.
///
/// # Examples
///
/// ## Basic usage with defaults
///
/// ```
/// use bashrs::repl::ReplConfig;
///
/// let config = ReplConfig::default();
/// assert_eq!(config.max_memory, 100_000_000); // 100MB
/// assert_eq!(config.timeout.as_secs(), 30);
/// assert!(config.validate().is_ok());
/// ```
///
/// ## Custom configuration with builder pattern
///
/// ```
/// use bashrs::repl::ReplConfig;
/// use std::time::Duration;
///
/// let config = ReplConfig::default()
///     .with_max_memory(200_000_000)  // 200MB
///     .with_timeout(Duration::from_secs(60))
///     .with_debug();
///
/// assert_eq!(config.max_memory, 200_000_000);
/// assert!(config.debug);
/// ```
///
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplConfig {
    /// Memory in bytes (default: 100MB). Not enforced.
    pub max_memory: usize,

    /// Time for a command (default: 30 seconds). Not enforced.
    pub timeout: Duration,

    /// Recursion depth (default: 100). Not enforced.
    pub max_depth: usize,

    /// Enable debug mode (default: false).
    ///
    /// When enabled, prints detailed execution traces and intermediate results
    /// for troubleshooting and development.
    pub debug: bool,

    /// Whether this is [`ReplConfig::sandboxed`] (default: false). It restricts nothing.
    pub sandboxed: bool,

    /// Maximum history entries (default: 1000).
    ///
    /// Number of command history entries to retain across sessions.
    pub max_history: usize,

    /// Ignore duplicate commands in history (default: true).
    ///
    /// When true, consecutive duplicate commands are collapsed into a single
    /// history entry.
    pub history_ignore_dups: bool,

    /// Ignore commands starting with space (default: true).
    ///
    /// When true, commands prefixed with whitespace are not saved to history.
    /// Useful for sensitive commands that should not be logged.
    pub history_ignore_space: bool,

    /// Custom history file path (default: None, uses ~/.bashrs_history).
    ///
    /// When specified, overrides the default history file location.
    pub history_path: Option<PathBuf>,
}

impl Default for ReplConfig {
    fn default() -> Self {
        Self {
            max_memory: 100_000_000, // 100MB
            timeout: Duration::from_secs(30),
            max_depth: 100,
            debug: false,
            sandboxed: false,
            max_history: 1000,
            history_ignore_dups: true,
            history_ignore_space: true,
            history_path: None,
        }
    }
}

impl ReplConfig {
    /// Creates a new `ReplConfig` with custom resource limits.
    ///
    /// This constructor allows direct specification of the three core resource limits
    /// while using default values for other settings. For more fine-grained control,
    /// use the builder pattern with [`ReplConfig::default()`] and `with_*` methods.
    ///
    /// # Arguments
    ///
    /// * `max_memory` - Maximum memory usage in bytes
    /// * `timeout` - Execution timeout for commands
    /// * `max_depth` - Maximum recursion depth
    ///
    /// # Examples
    ///
    /// ```
    /// use bashrs::repl::ReplConfig;
    /// use std::time::Duration;
    ///
    /// let config = ReplConfig::new(
    ///     50_000_000,              // 50MB memory limit
    ///     Duration::from_secs(10), // 10 second timeout
    ///     50,                      // 50 levels of recursion
    /// );
    ///
    /// assert_eq!(config.max_memory, 50_000_000);
    /// assert_eq!(config.timeout.as_secs(), 10);
    /// assert_eq!(config.max_depth, 50);
    /// ```
    pub fn new(max_memory: usize, timeout: Duration, max_depth: usize) -> Self {
        Self {
            max_memory,
            timeout,
            max_depth,
            debug: false,
            sandboxed: false,
            max_history: 1000,
            history_ignore_dups: true,
            history_ignore_space: true,
            history_path: None,
        }
    }

    /// A configuration with lower limits, and a history of 100 entries instead of 1000.
    ///
    /// **This is no sandbox, whatever its name says.** Nothing enforces the limits, and each
    /// command runs with the permissions of the user (#1417).
    ///
    /// # Examples
    ///
    /// ```
    /// use bashrs::repl::ReplConfig;
    ///
    /// let config = ReplConfig::sandboxed();
    ///
    /// assert!(config.sandboxed);
    /// assert_eq!(config.max_memory, 10_000_000);
    /// assert_eq!(config.timeout.as_secs(), 5);
    /// assert_eq!(config.max_depth, 10);
    /// ```
    pub fn sandboxed() -> Self {
        Self {
            max_memory: 10_000_000,
            timeout: Duration::from_secs(5),
            max_depth: 10,
            debug: false,
            sandboxed: true,
            max_history: 100,
            history_ignore_dups: true,
            history_ignore_space: true,
            history_path: None,
        }
    }

    /// Enables debug mode for detailed execution traces.
    ///
    /// When debug mode is enabled, the REPL will print:
    /// - Detailed execution traces
    /// - Intermediate parsing results
    /// - Variable assignments and state changes
    /// - Timing information for operations
    ///
    /// # Examples
    ///
    /// ```
    /// use bashrs::repl::ReplConfig;
    ///
    /// let config = ReplConfig::default().with_debug();
    /// assert!(config.debug);
    /// ```
    pub fn with_debug(mut self) -> Self {
        self.debug = true;
        self
    }

    /// Sets the maximum memory usage in bytes.
    ///
    /// # Arguments
    ///
    /// * `max_memory` - Maximum memory usage in bytes (must be > 0)
    ///
    /// # Examples
    ///
    /// ```
    /// use bashrs::repl::ReplConfig;
    ///
    /// let config = ReplConfig::default()
    ///     .with_max_memory(200_000_000); // 200MB
    ///
    /// assert_eq!(config.max_memory, 200_000_000);
    /// ```
    pub fn with_max_memory(mut self, max_memory: usize) -> Self {
        self.max_memory = max_memory;
        self
    }

    /// Sets the execution timeout for commands.
    ///
    /// Commands exceeding this duration will be terminated.
    ///
    /// # Arguments
    ///
    /// * `timeout` - Execution timeout (must be > 0)
    ///
    /// # Examples
    ///
    /// ```
    /// use bashrs::repl::ReplConfig;
    /// use std::time::Duration;
    ///
    /// let config = ReplConfig::default()
    ///     .with_timeout(Duration::from_secs(60)); // 1 minute timeout
    ///
    /// assert_eq!(config.timeout.as_secs(), 60);
    /// ```
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Sets the maximum recursion depth.
    ///
    /// # Arguments
    ///
    /// * `max_depth` - Maximum recursion depth (must be > 0)
    ///
    /// # Examples
    ///
    /// ```
    /// use bashrs::repl::ReplConfig;
    ///
    /// let config = ReplConfig::default()
    ///     .with_max_depth(200);
    ///
    /// assert_eq!(config.max_depth, 200);
    /// ```
    pub fn with_max_depth(mut self, max_depth: usize) -> Self {
        self.max_depth = max_depth;
        self
    }

    /// Sets a custom history file path.
    ///
    /// By default, the REPL uses `~/.bashrs_history`. This method allows
    /// overriding the history file location.
    ///
    /// # Arguments
    ///
    /// * `history_path` - Path to the history file
    ///
    /// # Examples
    ///
    /// ```
    /// use bashrs::repl::ReplConfig;
    /// use std::path::PathBuf;
    ///
    /// let config = ReplConfig::default()
    ///     .with_history_path(PathBuf::from("/tmp/my_history"));
    ///
    /// assert_eq!(config.history_path, Some(PathBuf::from("/tmp/my_history")));
    /// ```
    pub fn with_history_path(mut self, history_path: PathBuf) -> Self {
        self.history_path = Some(history_path);
        self
    }

    /// Validates the configuration and returns an error if invalid.
    ///
    /// Checks that all resource limits are positive (> 0):
    /// - `max_memory` must be > 0
    /// - `max_depth` must be > 0
    /// - `timeout` must be > 0
    ///
    /// # Returns
    ///
    /// * `Ok(())` if configuration is valid
    /// * `Err(String)` with error message if configuration is invalid
    ///
    /// # Examples
    ///
    /// ## Valid configuration
    ///
    /// ```
    /// use bashrs::repl::ReplConfig;
    ///
    /// let config = ReplConfig::default();
    /// assert!(config.validate().is_ok());
    /// ```
    ///
    /// ## Invalid configuration (zero memory)
    ///
    /// ```
    /// use bashrs::repl::ReplConfig;
    /// use std::time::Duration;
    ///
    /// let config = ReplConfig::new(0, Duration::from_secs(30), 100);
    /// let result = config.validate();
    ///
    /// assert!(result.is_err());
    /// assert!(result.unwrap_err().contains("max_memory"));
    /// ```
    ///
    /// # Errors
    ///
    /// Returns an error string describing the validation failure:
    /// - `"max_memory must be greater than 0"` - Memory limit is zero
    /// - `"max_depth must be greater than 0"` - Recursion depth is zero
    /// - `"timeout must be greater than 0"` - Timeout is zero
    pub fn validate(&self) -> Result<(), String> {
        if self.max_memory == 0 {
            return Err("max_memory must be greater than 0".to_string());
        }
        if self.max_depth == 0 {
            return Err("max_depth must be greater than 0".to_string());
        }
        if self.timeout.as_millis() == 0 {
            return Err("timeout must be greater than 0".to_string());
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "config_tests_repl_003.rs"]
mod tests_extracted;
