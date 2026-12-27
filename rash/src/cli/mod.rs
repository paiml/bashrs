pub mod args;
pub mod args_corpus;
pub mod args_corpus_analysis;
pub mod args_corpus_analysis_diag;
pub mod args_corpus_analysis_gates;
pub mod args_corpus_analysis_pipeline;
pub mod args_corpus_diagnostics;
pub mod args_corpus_operations;
pub mod args_corpus_scoring;
#[cfg(test)]
mod args_effect_tests;
pub mod args_ext;
pub mod args_tools;
pub mod bench;
pub mod color;
pub mod commands;
pub mod dockerfile_commands;
pub mod dockerfile_profile_commands;
pub mod dockerfile_validate_commands;
pub(crate) mod escape;
pub mod installer_commands;
pub mod logic;
pub(crate) mod no_effect;
#[cfg(feature = "showcase")]
mod showcase;
pub mod surface_commands;
pub mod update_check;

#[cfg(test)]
mod tests;

pub use args::{Cli, Commands, ConfigCommands, ConfigOutputFormat};
pub use args_ext::CommandsExt;
pub use commands::execute_command;
