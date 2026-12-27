//! Coverage tests for installer/from_bash.rs
//!
//! Targets:
//! - generate_installer_toml
//! - convert_file_to_project (filesystem operations)
//! - generate_warnings (sudo + eval/RANDOM/$$)
//! - extract_patterns edge cases (apt update variant, wget, heredoc, sudo non-apt)
//! - parse_apt_install with "apt install" (not apt-get)

#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]

use std::fs;
use std::path::PathBuf;
use tempfile::TempDir;

use super::{convert_bash_to_installer, convert_file_to_project, ConversionStats};

// ---------------------------------------------------------------------------
// generate_installer_toml via convert_bash_to_installer
// ---------------------------------------------------------------------------

#[test]
fn test_FROM_BASH_011_installer_header_contains_name() {
    let script = "echo hello\n";
    let result = convert_bash_to_installer(script, "test-app").unwrap();
    assert!(result.installer_toml.contains("test-app"));
    assert!(result.installer_toml.contains("version = \"1.0.0\""));
}

#[test]
fn test_FROM_BASH_013_comments_and_blank_lines_skipped() {
    let script = "\n# This is a comment\n\n# Another comment\n\napt-get update\n";
    let result = convert_bash_to_installer(script, "my-app").unwrap();
    // Only the apt-get update should be processed
    assert_eq!(result.stats.steps_generated, 1);
}

// ---------------------------------------------------------------------------
// generate_warnings
// ---------------------------------------------------------------------------

#[test]
fn test_FROM_BASH_014_warning_generated_for_sudo_command() {
    let script = "sudo systemctl stop apache2\n";
    let result = convert_bash_to_installer(script, "my-app").unwrap();
    assert!(!result.warnings.is_empty());
    let has_sudo_warning = result
        .warnings
        .iter()
        .any(|w| w.contains("Sudo") || w.contains("sudo"));
    assert!(
        has_sudo_warning,
        "Expected sudo warning, got: {:?}",
        result.warnings
    );
}

#[test]
fn test_FROM_BASH_015_warning_generated_for_eval_usage() {
    let script = "eval \"$command\"\n";
    let result = convert_bash_to_installer(script, "my-app").unwrap();
    let has_eval_warning = result.warnings.iter().any(|w| w.contains("eval"));
    assert!(
        has_eval_warning,
        "Expected eval warning, got: {:?}",
        result.warnings
    );
}

#[test]
fn test_FROM_BASH_016_warning_generated_for_random() {
    let script = "echo $RANDOM\n";
    let result = convert_bash_to_installer(script, "my-app").unwrap();
    let has_nondeterministic_warning = result
        .warnings
        .iter()
        .any(|w| w.contains("Non-deterministic") || w.contains("RANDOM"));
    assert!(
        has_nondeterministic_warning,
        "Expected non-deterministic warning, got: {:?}",
        result.warnings
    );
}

#[test]
fn test_FROM_BASH_017_warning_generated_for_process_id() {
    let script = "echo $$\n";
    let result = convert_bash_to_installer(script, "my-app").unwrap();
    let has_warning = result
        .warnings
        .iter()
        .any(|w| w.contains("Non-deterministic") || w.contains("$$"));
    assert!(
        has_warning,
        "Expected non-deterministic warning, got: {:?}",
        result.warnings
    );
}

#[test]
fn test_FROM_BASH_018_no_warnings_for_safe_script() {
    let script = "apt-get update\napt-get install -y curl\n";
    let result = convert_bash_to_installer(script, "my-app").unwrap();
    assert!(
        result.warnings.is_empty(),
        "Unexpected warnings: {:?}",
        result.warnings
    );
}

// ---------------------------------------------------------------------------
// extract_patterns edge cases
// ---------------------------------------------------------------------------

#[test]
fn test_FROM_BASH_021_sudo_apt_install_without_get() {
    let script = "sudo apt install -y curl\n";
    let result = convert_bash_to_installer(script, "my-app").unwrap();
    assert!(result.stats.apt_installs >= 1);
}

// ---------------------------------------------------------------------------
// convert_file_to_project
// ---------------------------------------------------------------------------

#[test]
fn test_FROM_BASH_029_convert_file_nonexistent_input_returns_error() {
    let tmp = TempDir::new().unwrap();
    let input_path = PathBuf::from("/nonexistent/path/install.sh");
    let output_dir = tmp.path().join("output");

    let err = convert_file_to_project(&input_path, &output_dir).unwrap_err();
    assert!(
        format!("{err}").contains("Failed to read") || format!("{err}").contains("not found"),
        "Expected read error, got: {err}"
    );
}

#[test]
fn test_FROM_BASH_030_convert_file_uses_dir_name_as_project_name() {
    let tmp = TempDir::new().unwrap();
    let input_path = tmp.path().join("install.sh");
    let output_dir = tmp.path().join("awesome-app");

    fs::write(&input_path, "echo hello\n").unwrap();

    let result = convert_file_to_project(&input_path, &output_dir).unwrap();

    let toml_content = fs::read_to_string(output_dir.join("installer.toml")).unwrap();
    assert!(toml_content.contains("awesome-app"));
    drop(result);
}

// ---------------------------------------------------------------------------
// ConversionStats default
// ---------------------------------------------------------------------------

#[test]
fn test_FROM_BASH_032_conversion_stats_default_is_zero() {
    let stats = ConversionStats::default();
    assert_eq!(stats.steps_generated, 0);
    assert_eq!(stats.apt_installs, 0);
    assert_eq!(stats.heredocs_converted, 0);
    assert_eq!(stats.sudo_patterns, 0);
    assert_eq!(stats.conditionals_converted, 0);
}
