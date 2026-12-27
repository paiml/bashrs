//! Every option of `bashrs` does something (#1419).
#![allow(clippy::unwrap_used)]

use super::args::Cli;
use clap::{error::ErrorKind, Command, CommandFactory, Parser};

/// The options, values and commands that did nothing or were always refused.
/// The last word of each line is the one that is gone.
const REMOVED: &str = "
bashrs --target
bashrs --verify
bashrs --strict
bashrs inspect echo-example --detailed
bashrs compile a.rs -o a.sh --runtime
bashrs compile a.rs -o a.sh --self-extracting
bashrs compile a.rs -o a.sh --container
bashrs compile a.rs -o a.sh --container-format
bashrs lint a.sh --graded
bashrs repl --debug
bashrs repl --sandboxed
bashrs repl --max-memory
bashrs repl --timeout
bashrs repl --max-depth
bashrs corpus label --format
bashrs explain-error e --shell
bashrs mutate a.sh --config
bashrs mutate a.sh --output
bashrs simulate a.sh --seed
bashrs simulate a.sh --mock-externals
bashrs simulate a.sh --verify
bashrs playbook a.yaml --run
bashrs playbook a.yaml --dry-run
bashrs lint a.sh --profile dev-container
bashrs dockerfile purify Dockerfile --report
bashrs dockerfile purify Dockerfile --format
bashrs dockerfile purify Dockerfile --skip-bash-purify
bashrs dockerfile profile Dockerfile --workload
bashrs dockerfile profile Dockerfile --duration
bashrs dockerfile size-check Dockerfile --verify
bashrs dockerfile size-check Dockerfile --docker-verify
bashrs dockerfile full-validate Dockerfile --graded
bashrs dockerfile full-validate Dockerfile --runtime
bashrs installer run . --hermetic
bashrs installer run . --verify-signatures
bashrs installer run . --parallel
bashrs installer test . --matrix
bashrs installer test . --coverage
bashrs installer resume
bashrs installer golden-capture
bashrs installer golden-compare
bashrs installer audit . --format sarif
";

#[test]
fn test_1419_removed_options_are_unknown() {
    let oracle = cfg!(feature = "oracle");
    let known = |line: &&str| oracle || !line.starts_with("bashrs explain-error");
    for line in REMOVED.trim().lines().filter(known) {
        let words: Vec<_> = line.split(' ').collect();
        let error = Cli::try_parse_from(&words).err().unwrap();
        let expected = match (words.last().unwrap().starts_with("--"), words.len()) {
            (true, _) => ErrorKind::UnknownArgument,
            (false, 3) => ErrorKind::InvalidSubcommand,
            (false, _) => ErrorKind::InvalidValue,
        };
        assert_eq!(error.kind(), expected, "{line}: {error}");
    }
}

/// The help of `command` and all below it that admits to do nothing.
fn idle(command: &Command, path: &str, found: &mut Vec<String>) {
    let mut look = |name: String, help: Option<String>| {
        let help = help.unwrap_or_default();
        if help.contains("no effect") || help.starts_with("Refused") {
            found.push(format!("{path} {name}: {help}"));
        }
    };
    look(String::new(), command.get_about().map(ToString::to_string));
    for arg in command.get_arguments() {
        let name = arg.get_id().to_string();
        look(name.clone(), arg.get_help().map(ToString::to_string));
        for value in arg.get_possible_values() {
            let help = value.get_help().map(ToString::to_string);
            look(format!("{name}={}", value.get_name()), help);
        }
    }
    for sub in command.get_subcommands() {
        idle(sub, &format!("{path} {}", sub.get_name()), found);
    }
}

#[test]
fn test_1419_no_help_admits_that_an_option_is_idle() {
    let mut found = Vec::new();
    idle(&Cli::command(), "bashrs", &mut found);
    assert!(found.is_empty(), "{found:#?}");
}
