//! `bashrs surface`: machine-readable map of the CLI (commands, verbs and long flags). #685, #847
//!
//! Walks the clap command tree, so the listing cannot drift from the real parser.
//! Clap's own `help` subcommand is listed at the top level, as `--help` shows it.
//! Verbs and flags are reported for the two levels `--help` shows for each command.

use crate::cli::Cli;
use crate::models::Result;
use clap::{Command, CommandFactory, ValueEnum};

/// Output format for `bashrs surface`
#[derive(Clone, Copy, Debug, Default, ValueEnum)]
pub enum SurfaceFormat {
    /// One command per line, verbs after a colon
    #[default]
    Text,
    /// `{"commands":[{"name":"...","verbs":["..."],"flags":["--x"],"verb_flags":{"verb":["--y"]}}],"global_flags":["--z"]}`
    Json,
}

/// Long flags a command accepts, as `--name`. Clap's `--help` and `--version` are omitted.
fn long_flags(cmd: &Command) -> Vec<String> {
    cmd.get_arguments()
        .filter(|a| !a.is_positional())
        .filter_map(|a| a.get_long())
        .filter(|long| *long != "help" && *long != "version")
        .map(|long| format!("--{long}"))
        .collect()
}

/// Verb (subcommand) names of a command, without clap's generated `help`.
fn verbs_of(cmd: &Command) -> Vec<&Command> {
    cmd.get_subcommands()
        .filter(|s| s.get_name() != "help")
        .collect()
}

/// Surface view of the clap tree: names, verbs and long flags.
fn surface_value(root: &Command) -> serde_json::Value {
    let commands: Vec<serde_json::Value> = root
        .get_subcommands()
        .map(|c| {
            let verbs = verbs_of(c);
            let verb_flags: serde_json::Map<String, serde_json::Value> = verbs
                .iter()
                .map(|v| (v.get_name().to_string(), serde_json::json!(long_flags(v))))
                .collect();
            serde_json::json!({
                "name": c.get_name(),
                "verbs": verbs.iter().map(|v| v.get_name()).collect::<Vec<_>>(),
                "flags": long_flags(c),
                "verb_flags": verb_flags,
            })
        })
        .collect();
    serde_json::json!({
        "commands": commands,
        "global_flags": long_flags(root),
    })
}

/// Print every top-level command with its verbs (text) or the full surface (json).
pub(crate) fn handle_surface_command(format: SurfaceFormat) -> Result<()> {
    let mut root = Cli::command();
    // Adds clap's generated `help` subcommand, so the listing matches `--help`.
    root.build();

    match format {
        SurfaceFormat::Text => {
            for c in root.get_subcommands() {
                let verbs = verbs_of(c);
                if verbs.is_empty() {
                    println!("{}", c.get_name());
                } else {
                    let names: Vec<&str> = verbs.iter().map(|v| v.get_name()).collect();
                    println!("{}: {}", c.get_name(), names.join(" "));
                }
            }
        }
        SurfaceFormat::Json => {
            println!("{}", surface_value(&root));
        }
    }
    Ok(())
}
