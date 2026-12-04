//! `bashrs surface`: machine-readable map of the CLI (command names and their verbs). #685
//!
//! Walks the clap command tree, so the listing cannot drift from the real parser.
//! JSON also carries `nodes`: every command at any depth with its long flags (#847).

use crate::cli::Cli;
use crate::models::Result;
use clap::{CommandFactory, ValueEnum};

/// Output format for `bashrs surface`
#[derive(Clone, Copy, Debug, Default, ValueEnum)]
pub enum SurfaceFormat {
    /// One command per line, verbs after a colon
    #[default]
    Text,
    /// `{"commands":[{"name":"...","verbs":["..."]}],"nodes":[{"path":["..."],"flags":["--..."]}]}`
    Json,
}

/// Append one node per command, at any depth: its path from the root and its long flags.
fn collect_nodes(cmd: &clap::Command, path: &mut Vec<String>, out: &mut Vec<serde_json::Value>) {
    let flags: Vec<String> = cmd
        .get_arguments()
        .filter_map(|a| a.get_long())
        .map(|long| format!("--{long}"))
        .collect();
    out.push(serde_json::json!({ "path": path.clone(), "flags": flags }));
    for sub in cmd.get_subcommands() {
        path.push(sub.get_name().to_string());
        collect_nodes(sub, path, out);
        path.pop();
    }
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
            // Built copy, so clap adds --help/--version and propagates global flags.
            // The unbuilt `root` above keeps `commands` unchanged.
            let mut built = Cli::command();
            built.build();
            let mut nodes = Vec::new();
            collect_nodes(&built, &mut Vec::new(), &mut nodes);
            println!(
                "{}",
                serde_json::json!({ "commands": items, "nodes": nodes })
            );
        }
    }
    Ok(())
}
