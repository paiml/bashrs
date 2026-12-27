//! Where a script runs `read`, shared by SC2162, BRS0023 and REL003 (#1454).
//!
//! The word `read` in a message, or as an argument of another command, reads nothing.

use super::shell_words::{Script, ShellWord};

/// A `read` command.
pub(super) struct ReadCommand {
    /// 1-based line and byte column of the word `read`.
    pub(super) line: usize,
    pub(super) col: usize,
    /// The letters of its options.
    pub(super) flags: String,
    /// The first name it reads into, if that is the word right after `read`.
    pub(super) name: Option<String>,
    pub(super) has_arguments: bool,
}

/// Options of `read` that take an argument.
const WITH_ARGUMENT: &str = "pnNdtuia";

pub(super) fn read_commands(source: &str) -> Vec<ReadCommand> {
    let script = Script::new(source);
    let reads = script.commands_that_run().filter(|c| c.is_named("read"));
    reads
        .filter_map(|c| {
            let at = c.words().iter().position(|w| w.literal == "read")?;
            let (word, args) = c.words().get(at..)?.split_first()?;
            let (line, col) = script.position(word.col - 1);
            Some(ReadCommand {
                line,
                col,
                flags: flags(args),
                name: args
                    .first()
                    .map(|w| w.raw.clone())
                    .filter(|n| super::arrays::is_name(n)),
                has_arguments: !args.is_empty(),
            })
        })
        .collect()
}

fn flags(args: &[ShellWord]) -> String {
    let mut out = String::new();
    let mut words = args.iter();
    while let Some(w) = words.next() {
        let Some(cluster) = w.literal.strip_prefix('-').filter(|f| !f.starts_with('-')) else {
            break;
        };
        for (at, flag) in cluster.char_indices() {
            out.push(flag);
            if WITH_ARGUMENT.contains(flag) {
                // `-t5` holds its argument; `-t 5` takes the next word.
                if at + 1 == cluster.len() {
                    words.next();
                }
                break;
            }
        }
    }
    out
}

#[cfg(test)]
#[path = "read_command_tests.rs"]
mod tests;
