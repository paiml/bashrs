// formatter_config.rs - Configuration for bash script formatter
// Following ruchy design patterns for configuration
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Configuration for bash script formatting
///
/// # Examples
///
/// ```
/// use bashrs::bash_quality::FormatterConfig;
///
/// let config = FormatterConfig::default();
/// assert_eq!(config.indent_width, 2);
/// assert!(!config.use_tabs);
/// ```
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FormatterConfig {
    /// Number of spaces per indentation level (default: 2, bash standard)
    pub indent_width: usize,

    /// Use tabs instead of spaces for indentation (default: false)
    pub use_tabs: bool,

    /// Quote all variable expansions (default: true). `bashrs format` does not
    /// use it: quoting changes what a script does, so `bashrs purify` does that.
    pub quote_variables: bool,

    /// Use [[ ]] instead of [ ] for tests (default: true). `bashrs format` does
    /// not use it, as the two compare unquoted words differently.
    pub use_double_brackets: bool,

    /// Normalize function syntax to name() { } (default: true)
    pub normalize_functions: bool,

    /// Put 'then' on same line as 'if' (default: true)
    pub inline_then: bool,

    /// Add space before function braces (default: true)
    pub space_before_brace: bool,

    /// Preserve existing blank lines (default: true)
    pub preserve_blank_lines: bool,

    /// Maximum consecutive blank lines (default: 2)
    pub max_blank_lines: usize,

    /// Ignore files matching these patterns (default: empty)
    pub ignore_patterns: Vec<String>,
}

impl Default for FormatterConfig {
    fn default() -> Self {
        Self {
            indent_width: 2,
            use_tabs: false,
            quote_variables: true,
            use_double_brackets: true,
            normalize_functions: true,
            inline_then: true,
            space_before_brace: true,
            preserve_blank_lines: true,
            max_blank_lines: 2,
            ignore_patterns: vec![],
        }
    }
}

impl FormatterConfig {
    /// The settings a TOML text turns on that `bashrs format` does not use
    pub(crate) fn unused_settings(toml_str: &str) -> Vec<&'static str> {
        let table: toml::Table = toml::from_str(toml_str).unwrap_or_default();
        let is_on = |name: &&str| table.get(*name).and_then(toml::Value::as_bool) == Some(true);
        let settings = ["quote_variables", "use_double_brackets"];
        settings.into_iter().filter(is_on).collect()
    }

    /// Create a new configuration with default values
    ///
    /// # Examples
    ///
    /// ```
    /// use bashrs::bash_quality::FormatterConfig;
    ///
    /// let config = FormatterConfig::new();
    /// assert_eq!(config.indent_width, 2);
    /// ```
    pub fn new() -> Self {
        Self::default()
    }

    /// Load configuration from a TOML file
    ///
    /// # Errors
    ///
    /// Returns an error if:
    /// - The file cannot be read
    /// - The TOML is invalid
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use bashrs::bash_quality::FormatterConfig;
    ///
    /// let config = FormatterConfig::from_file(".bashrs-fmt.toml").unwrap();
    /// println!("Indent width: {}", config.indent_width);
    /// ```
    pub fn from_file<P: AsRef<Path>>(path: P) -> Result<Self, String> {
        let contents = std::fs::read_to_string(path.as_ref())
            .map_err(|e| format!("Failed to read config file: {}", e))?;

        Self::from_toml(&contents)
    }

    /// Load configuration from TOML string
    ///
    /// # Errors
    ///
    /// Returns an error if the TOML is invalid
    ///
    /// # Examples
    ///
    /// ```
    /// use bashrs::bash_quality::FormatterConfig;
    ///
    /// let toml = r#"
    /// indent_width = 4
    /// use_tabs = true
    /// "#;
    ///
    /// let config = FormatterConfig::from_toml(toml).unwrap();
    /// assert_eq!(config.indent_width, 4);
    /// assert!(config.use_tabs);
    /// ```
    pub fn from_toml(toml_str: &str) -> Result<Self, String> {
        toml::from_str(toml_str.trim()).map_err(|e| format!("Failed to parse config TOML: {}", e))
    }

    /// Save configuration to a TOML file
    ///
    /// # Errors
    ///
    /// Returns an error if the file cannot be written
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use bashrs::bash_quality::FormatterConfig;
    ///
    /// let config = FormatterConfig::default();
    /// config.to_file(".bashrs-fmt.toml").unwrap();
    /// ```
    pub fn to_file<P: AsRef<Path>>(&self, path: P) -> Result<(), String> {
        let toml_str = self.to_toml()?;
        std::fs::write(path.as_ref(), toml_str)
            .map_err(|e| format!("Failed to write config file: {}", e))
    }

    /// Convert configuration to TOML string
    ///
    /// # Errors
    ///
    /// Returns an error if serialization fails
    ///
    /// # Examples
    ///
    /// ```
    /// use bashrs::bash_quality::FormatterConfig;
    ///
    /// let config = FormatterConfig::default();
    /// let toml = config.to_toml().unwrap();
    /// assert!(toml.contains("indent_width"));
    /// ```
    pub fn to_toml(&self) -> Result<String, String> {
        toml::to_string_pretty(self).map_err(|e| format!("Failed to serialize config: {}", e))
    }

    /// Check if a file path should be ignored based on patterns
    ///
    /// # Examples
    ///
    /// ```
    /// use bashrs::bash_quality::FormatterConfig;
    ///
    /// let mut config = FormatterConfig::default();
    /// config.ignore_patterns = vec!["**/test/**".to_string()];
    ///
    /// assert!(config.should_ignore("src/test/example.sh"));
    /// assert!(!config.should_ignore("src/main.sh"));
    /// ```
    pub fn should_ignore(&self, path: &str) -> bool {
        let normalized = path.replace('\\', "/");
        let path = normalized.trim_start_matches("./");
        let name = path.rsplit('/').next().unwrap_or(path);
        let options = glob::MatchOptions {
            require_literal_separator: true,
            ..glob::MatchOptions::new()
        };
        self.ignore_patterns.iter().any(|pattern| {
            let has_sep = pattern.contains('/') || pattern.contains('\\');
            // Without a `/` the pattern is for the name of the file, wherever it is.
            let subject = if has_sep { path } else { name };
            glob::Pattern::new(&Self::normalize_ignore_pattern(pattern))
                .is_ok_and(|pattern| pattern.matches_with(subject, options))
        })
    }

    /// Match only basename patterns (patterns without path separators) against a file name.
    pub(crate) fn should_ignore_basename(&self, name: &str) -> bool {
        self.ignore_patterns.iter().any(|p| {
            !p.contains(['/', '\\']) && glob::Pattern::new(p).is_ok_and(|g| g.matches(name))
        })
    }

    fn normalize_ignore_pattern(pattern: &str) -> String {
        pattern
            .replace('\\', "/")
            .trim_start_matches("./")
            .to_string()
    }

    /// The first of the `ignore_patterns` that is not a pattern, with the reason.
    pub(crate) fn invalid_ignore_pattern(&self) -> Option<String> {
        self.ignore_patterns.iter().find_map(|pattern| {
            let error = glob::Pattern::new(&Self::normalize_ignore_pattern(pattern)).err()?;
            Some(format!("ignore_patterns: `{pattern}`: {error}"))
        })
    }

    /// Merge with another configuration, preferring non-default values
    ///
    /// # Examples
    ///
    /// ```
    /// use bashrs::bash_quality::FormatterConfig;
    ///
    /// let mut base = FormatterConfig::default();
    /// let mut override_config = FormatterConfig::default();
    /// override_config.indent_width = 4;
    ///
    /// base.merge(override_config);
    /// assert_eq!(base.indent_width, 4);
    /// ```
    pub fn merge(&mut self, other: Self) {
        let default = Self::default();

        if other.indent_width != default.indent_width {
            self.indent_width = other.indent_width;
        }
        if other.use_tabs != default.use_tabs {
            self.use_tabs = other.use_tabs;
        }
        if other.quote_variables != default.quote_variables {
            self.quote_variables = other.quote_variables;
        }
        if other.use_double_brackets != default.use_double_brackets {
            self.use_double_brackets = other.use_double_brackets;
        }
        if other.normalize_functions != default.normalize_functions {
            self.normalize_functions = other.normalize_functions;
        }
        if other.inline_then != default.inline_then {
            self.inline_then = other.inline_then;
        }
        if other.space_before_brace != default.space_before_brace {
            self.space_before_brace = other.space_before_brace;
        }
        if other.preserve_blank_lines != default.preserve_blank_lines {
            self.preserve_blank_lines = other.preserve_blank_lines;
        }
        if other.max_blank_lines != default.max_blank_lines {
            self.max_blank_lines = other.max_blank_lines;
        }
        if !other.ignore_patterns.is_empty() {
            self.ignore_patterns.extend(other.ignore_patterns);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_config() {
        let config = FormatterConfig::default();
        assert_eq!(config.indent_width, 2);
        assert!(!config.use_tabs);
        assert!(config.quote_variables);
        assert!(config.use_double_brackets);
        assert!(config.normalize_functions);
    }

    #[test]
    fn test_from_toml() {
        let toml = r#"
        indent_width = 4
        use_tabs = true
        quote_variables = false
        use_double_brackets = false
        normalize_functions = false
        inline_then = false
        space_before_brace = false
        preserve_blank_lines = false
        max_blank_lines = 1
        ignore_patterns = ["*.test.sh"]
        "#;

        let config = FormatterConfig::from_toml(toml).unwrap();
        assert_eq!(config.indent_width, 4);
        assert!(config.use_tabs);
        assert!(!config.quote_variables);
        assert!(!config.use_double_brackets);
        assert!(!config.normalize_functions);
    }

    #[test]
    fn test_to_toml() {
        let config = FormatterConfig::default();
        let toml = config.to_toml().unwrap();

        assert!(toml.contains("indent_width = 2"));
        assert!(toml.contains("use_tabs = false"));
        assert!(toml.contains("quote_variables = true"));
    }

    #[test]
    fn test_should_ignore() {
        let config = FormatterConfig {
            ignore_patterns: vec!["**/target/**".to_string(), "**/test/**".to_string()],
            ..Default::default()
        };

        assert!(config.should_ignore("src/target/debug/script.sh"));
        assert!(config.should_ignore("src/test/integration.sh"));
        assert!(!config.should_ignore("src/main.sh"));
    }

    #[test]
    fn test_merge() {
        let mut base = FormatterConfig::default();
        let override_config = FormatterConfig {
            indent_width: 4,
            use_tabs: true,
            ..Default::default()
        };

        base.merge(override_config);

        assert_eq!(base.indent_width, 4);
        assert!(base.use_tabs);
        assert_eq!(base.max_blank_lines, 2); // unchanged
    }

    #[test]
    fn test_config_round_trip() {
        let original = FormatterConfig {
            indent_width: 4,
            use_tabs: true,
            quote_variables: false,
            ..Default::default()
        };

        let toml = original.to_toml().unwrap();
        let loaded = FormatterConfig::from_toml(&toml).unwrap();

        assert_eq!(loaded.indent_width, original.indent_width);
        assert_eq!(loaded.use_tabs, original.use_tabs);
        assert_eq!(loaded.quote_variables, original.quote_variables);
    }

    #[test]
    fn test_new_equals_default() {
        let new_config = FormatterConfig::new();
        let default_config = FormatterConfig::default();
        assert_eq!(new_config.indent_width, default_config.indent_width);
        assert_eq!(new_config.use_tabs, default_config.use_tabs);
    }

    #[test]
    fn test_from_file_and_to_file() {
        let temp_dir = tempfile::TempDir::new().unwrap();
        let config_path = temp_dir.path().join("test_config.toml");

        let config = FormatterConfig {
            indent_width: 8,
            use_tabs: true,
            ..Default::default()
        };

        config.to_file(&config_path).unwrap();
        let loaded = FormatterConfig::from_file(&config_path).unwrap();

        assert_eq!(loaded.indent_width, 8);
        assert!(loaded.use_tabs);
    }

    #[test]
    fn test_from_file_nonexistent() {
        let result = FormatterConfig::from_file("/nonexistent/path/config.toml");
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("Failed to read"));
    }

    #[test]
    fn test_1358_unused_settings_are_those_turned_on() {
        let both = "quote_variables = true\nuse_double_brackets = true\nuse_tabs = true\n";
        assert_eq!(
            FormatterConfig::unused_settings(both),
            ["quote_variables", "use_double_brackets"]
        );
        assert!(FormatterConfig::unused_settings("quote_variables = false\n").is_empty());
        assert!(FormatterConfig::unused_settings("not toml").is_empty());
    }

    #[test]
    fn test_from_toml_invalid() {
        let result = FormatterConfig::from_toml("invalid [[[ toml");
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("Failed to parse"));
    }

    #[test]
    fn test_should_ignore_empty_patterns() {
        let config = FormatterConfig::default();
        assert!(!config.should_ignore("any/path/file.sh"));
    }

    #[test]
    fn test_merge_all_fields() {
        let mut base = FormatterConfig::default();
        let override_config = FormatterConfig {
            indent_width: 8,
            use_tabs: true,
            quote_variables: false,
            use_double_brackets: false,
            normalize_functions: false,
            inline_then: false,
            space_before_brace: false,
            preserve_blank_lines: false,
            max_blank_lines: 5,
            ignore_patterns: vec!["*.bak".to_string()],
        };

        base.merge(override_config);

        assert_eq!(base.indent_width, 8);
        assert!(base.use_tabs);
        assert!(!base.quote_variables);
        assert!(!base.use_double_brackets);
        assert!(!base.normalize_functions);
        assert!(!base.inline_then);
        assert!(!base.space_before_brace);
        assert!(!base.preserve_blank_lines);
        assert_eq!(base.max_blank_lines, 5);
        assert!(base.ignore_patterns.contains(&"*.bak".to_string()));
    }

    #[test]
    fn test_merge_preserves_base_when_other_is_default() {
        let mut base = FormatterConfig {
            indent_width: 4,
            use_tabs: true,
            ..Default::default()
        };
        let other = FormatterConfig::default();

        base.merge(other);

        // Base values should be preserved when other has defaults
        assert_eq!(base.indent_width, 4);
        assert!(base.use_tabs);
    }

    #[test]
    fn test_partial_toml_uses_defaults() {
        let toml = "indent_width = 6";
        let config = FormatterConfig::from_toml(toml).unwrap();

        assert_eq!(config.indent_width, 6);
        // Other fields should have defaults
        assert!(!config.use_tabs);
        assert!(config.quote_variables);
    }

    #[test]
    fn test_debug_impl() {
        let config = FormatterConfig::default();
        let debug_str = format!("{:?}", config);
        assert!(debug_str.contains("FormatterConfig"));
        assert!(debug_str.contains("indent_width"));
    }

    #[test]
    fn test_clone_impl() {
        let config = FormatterConfig {
            indent_width: 4,
            ignore_patterns: vec!["test".to_string()],
            ..Default::default()
        };
        let cloned = config.clone();
        assert_eq!(cloned.indent_width, 4);
        assert_eq!(cloned.ignore_patterns, vec!["test".to_string()]);
    }

    #[test]
    fn test_should_ignore_normalizes_backslashes() {
        let config = FormatterConfig {
            ignore_patterns: vec![r"vendor\**".to_string(), "*.bats".to_string()],
            ..Default::default()
        };
        assert_eq!(config.invalid_ignore_pattern(), None);
        assert!(config.should_ignore(r"vendor\x.sh"));
        assert!(config.should_ignore(r"sub\link.bats"));
        assert!(!config.should_ignore(r"src\main.sh"));
    }

    #[test]
    fn test_should_ignore_literal_separator_and_dot_slash_anchor() {
        let config = FormatterConfig {
            ignore_patterns: vec!["scripts/*.sh".to_string(), "./*.sh".to_string()],
            ..Default::default()
        };
        assert!(config.should_ignore("scripts/a.sh"));
        assert!(!config.should_ignore("scripts/nested/a.sh"));
        assert!(config.should_ignore("root.sh"));
        assert!(!config.should_ignore("src/root.sh"));
    }
}
