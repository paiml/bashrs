//! Makes an installer project from a bash script (#115, #1417)
//!
//! The project has one step, which runs a copy of the script. A step for each line would not do
//! the same as the script: a `cd`, a variable or an `if` does not reach the next step.
//!
//! ```toml
//! [[step]]
//! id = "script"
//! name = "Run script.sh"
//! action = "script"
//!
//! [step.script]
//! interpreter = "bash"
//! content = "bash script.sh"
//! ```

use crate::models::{Error, Result};
use std::path::Path;

/// Result of converting a bash script to installer format
#[derive(Debug, Clone)]
pub struct ConversionResult {
    /// Generated installer.toml content
    pub installer_toml: String,
    /// The files that belong next to installer.toml: the script, as `script.sh`
    pub templates: Vec<TemplateFile>,
    /// What to look at by hand
    pub warnings: Vec<String>,
    /// What the script contains
    pub stats: ConversionStats,
}

/// A file of the project
#[derive(Debug, Clone)]
pub struct TemplateFile {
    /// Name of the file
    pub name: String,
    /// Content of the file
    pub content: String,
}

/// What the converted script contains
#[derive(Debug, Clone, Default)]
pub struct ConversionStats {
    /// Number of steps generated: always 1 (#1417)
    pub steps_generated: usize,
    /// Number of lines that install packages with apt
    pub apt_installs: usize,
    /// Always 0: a here-document stays in the script (#1417)
    pub heredocs_converted: usize,
    /// Number of lines that start with sudo
    pub sudo_patterns: usize,
    /// Always 0: a condition stays in the script (#1417)
    pub conditionals_converted: usize,
}

/// Convert a bash script to installer.toml format
///
/// # Arguments
/// * `script` - The bash script content
/// * `name` - Name for the installer
///
/// # Returns
/// * `ConversionResult` with the generated installer.toml and the script that it runs
pub fn convert_bash_to_installer(script: &str, name: &str) -> Result<ConversionResult> {
    let installer_toml = generate_installer_toml(interpreter(script)?, name);
    let installs = |line: &str| {
        let words = line.strip_prefix("sudo ").unwrap_or(line);
        let words: Vec<&str> = words.split_whitespace().take(2).collect();
        matches!(words[..], ["apt-get" | "apt", "install"])
    };
    let stats = ConversionStats {
        steps_generated: 1,
        apt_installs: commands(script).filter(|line| installs(line)).count(),
        sudo_patterns: commands(script)
            .filter(|line| line.starts_with("sudo "))
            .count(),
        ..ConversionStats::default()
    };
    Ok(ConversionResult {
        installer_toml,
        templates: vec![TemplateFile {
            name: "script.sh".to_string(),
            content: script.to_string(),
        }],
        warnings: generate_warnings(script),
        stats,
    })
}

/// The lines of the script that are not empty and not a comment
fn commands(script: &str) -> impl Iterator<Item = &str> {
    let lines = script.lines().map(str::trim);
    lines.filter(|line| !line.is_empty() && !line.starts_with('#'))
}

/// The shell that the first line of the script names, or else bash
fn interpreter(script: &str) -> Result<&'static str> {
    let first = script.lines().next().unwrap_or_default();
    let Some(program) = first.strip_prefix("#!") else {
        return Ok("bash");
    };
    let mut words = program.split_whitespace();
    let mut shell = words.next().unwrap_or_default();
    if shell.ends_with("/env") {
        shell = words.next().unwrap_or_default();
    }
    let shell = shell.rsplit('/').next().unwrap_or_default();
    let shells = ["bash", "sh", "dash"];
    let Some(shell) = shells.into_iter().find(|known| *known == shell) else {
        return Err(Error::Unsupported(format!(
            "the first line is `{first}`, and from-bash only converts scripts for bash, sh and dash"
        )));
    };
    if let Some(option) = words.next() {
        return Err(Error::Unsupported(format!(
            "`{option}` in the first line `{first}` would get lost: use `set` in the script instead"
        )));
    }
    Ok(shell)
}

include!("from_bash_generate_2.rs");
