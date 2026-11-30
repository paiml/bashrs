//! `bashrs surface`: machine-readable map of the CLI (command names and their verbs). #685
//!
//! Walks the clap command tree, so the listing cannot drift from the real parser.
//! Flags per verb are a follow-up.

use crate::cli::Cli;
use crate::models::Result;
use clap::{CommandFactory, ValueEnum};

/// Output format for `bashrs surface`
#[derive(Clone, Copy, Debug, Default, ValueEnum)]
pub enum SurfaceFormat {
    /// One command per line, verbs after a colon
    #[default]
    Text,
    /// `{"commands":[{"name":"...","verbs":["..."]}]}`
    Json,
}

/// Print every top-level command with its subcommand names.
pub(crate) fn handle_surface_command(format: SurfaceFormat) -> Result<()> {
    let root = Cli::command();
    let commands: Vec<(String, Vec<String>)> = root
        .get_subcommands()
        .map(|c| {
            (
                c.get_name().to_string(),
                c.get_subcommands()
                    .map(|s| s.get_name().to_string())
                    .collect(),
            )
        })
        .collect();

    match format {
        SurfaceFormat::Text => {
            for (name, verbs) in &commands {
                if verbs.is_empty() {
                    println!("{name}");
                } else {
                    println!("{name}: {}", verbs.join(" "));
                }
            }
        }
        SurfaceFormat::Json => {
            let items: Vec<serde_json::Value> = commands
                .iter()
                .map(|(name, verbs)| serde_json::json!({ "name": name, "verbs": verbs }))
                .collect();
            println!("{}", serde_json::json!({ "commands": items }));
        }
    }
    Ok(())
}
