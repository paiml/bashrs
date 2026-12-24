//! Drafts an `installer.toml` from a bash script (#115, #1417)
//!
//! No command of the script is changed or left out. If each line stands on its own, each one
//! becomes a step. If one line needs another, such as a `cd`, a variable or an `if`, the whole
//! script becomes one step, which runs a copy of it in `templates/script.sh`.
//!
//! ```bash
//! # install.sh
//! apt-get update
//! apt-get install -y docker-ce
//! ```
//!
//! ```toml
//! # installer.toml
//! [[step]]
//! id = "step-1"
//! name = "apt-get update"
//! action = "script"
//!
//! [step.script]
//! interpreter = "bash"
//! content = "apt-get update"
//! ```

use crate::models::{Error, Result};
use std::path::Path;

/// Result of converting a bash script to installer format
#[derive(Debug, Clone)]
pub struct ConversionResult {
    /// Generated installer.toml content
    pub installer_toml: String,
    /// The script itself, if it became one step
    pub templates: Vec<TemplateFile>,
    /// What to look at by hand
    pub warnings: Vec<String>,
    /// What the script contains
    pub stats: ConversionStats,
}

/// A file in the folder `templates` of the project
#[derive(Debug, Clone)]
pub struct TemplateFile {
    /// Filename for the template
    pub name: String,
    /// Content of the template
    pub content: String,
}

/// What the converted script contains
#[derive(Debug, Clone, Default)]
pub struct ConversionStats {
    /// Number of steps generated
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
/// * `ConversionResult` with the generated installer.toml
pub fn convert_bash_to_installer(script: &str, name: &str) -> Result<ConversionResult> {
    let interpreter = interpreter(script)?;
    let mut warnings = generate_warnings(script);
    let mut templates = Vec::new();
    let mut steps: Vec<&str> = commands(script).map(|(_, line)| line).collect();
    let whole = format!("{interpreter} templates/script.sh");
    if let Some((number, line)) = first_shared_line(script) {
        steps = vec![&whole];
        templates.push(TemplateFile {
            name: "script.sh".to_string(),
            content: script.to_string(),
        });
        let what = "The script became one step, which runs templates/script.sh.";
        let reason = format!("Line {number} is not independent of the other lines: {line}");
        warnings.insert(0, format!("{what} {reason}"));
    }
    let installer_toml = generate_installer_toml(&steps, interpreter, name);
    super::spec::InstallerSpec::parse(&installer_toml)?;

    let installs = |line: &str| {
        let words = line.strip_prefix("sudo ").unwrap_or(line);
        let words: Vec<&str> = words.split_whitespace().take(2).collect();
        matches!(words[..], ["apt-get" | "apt", "install"])
    };
    let count =
        |test: &dyn Fn(&str) -> bool| commands(script).filter(|(_, line)| test(line)).count();
    let stats = ConversionStats {
        steps_generated: steps.len(),
        apt_installs: count(&installs),
        sudo_patterns: count(&|line| line.starts_with("sudo ")),
        ..ConversionStats::default()
    };
    Ok(ConversionResult {
        installer_toml,
        templates,
        warnings,
        stats,
    })
}

/// The lines of the script that are not empty and not a comment, with their numbers
fn commands(script: &str) -> impl Iterator<Item = (usize, &str)> {
    let lines = script.split('\n').enumerate();
    let lines = lines.map(|(index, line)| (index + 1, line.trim_matches([' ', '\t'])));
    lines.filter(|(_, line)| !line.is_empty() && !line.starts_with('#'))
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

/// Keywords, and the builtins that change the shell in which the next line runs or look at it.
/// That is each builtin of bash and dash but `:`, `echo`, `false`, `pwd` and `true`.
const SHARED: &str = ". [ [[ alias bg bind break builtin caller case cd chdir command compgen \
    complete compopt continue coproc declare dirs disown do done elif else enable esac eval exec \
    exit export fc fg fi for function getopts hash help history if jobs kill let local logout \
    mapfile popd printf pushd read readarray readonly return select set shift shopt source \
    suspend test then time times trap type typeset ulimit umask unalias unset until wait while";

/// The first line that may need another one, or that another one may need. It is no harm if a
/// line is named that does not: the script then stays in one piece.
fn first_shared_line(script: &str) -> Option<(usize, &str)> {
    commands(script).find(|(_, line)| !stands_alone(line))
}

fn stands_alone(line: &str) -> bool {
    let words = line.replace(['"', '\''], "");
    let mut words = words.split(|c: char| c.is_whitespace() || ";&|>".contains(c));
    // `a=1`, `a+=1` and `a[1 + 1]=1`, but not `--prefix=/usr`
    let may_assign = |word: &str| word.contains('=') && !word.starts_with('-');
    let is_shared = |word: &str| SHARED.split(' ').any(|known| known == word) || may_assign(word);
    is_complete(line) && !words.any(is_shared)
}

/// The line ends its command, and has nothing in it that takes a parser to read.
fn is_complete(line: &str) -> bool {
    let is_special = |c: char| "$`\\(){}<#".contains(c) || (c.is_control() && c != '\t');
    let has_job = line.replace("&&", "").contains('&');
    if line.contains(is_special) || has_job || line.ends_with(['&', '|']) {
        return false;
    }
    let mut open = None;
    for quote in line.chars().filter(|c| matches!(c, '"' | '\'')) {
        match open {
            None => open = Some(quote),
            Some(start) if start == quote => open = None,
            Some(_) => {}
        }
    }
    open.is_none()
}

include!("from_bash_generate_2.rs");
