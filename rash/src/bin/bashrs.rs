use bashrs::cli::args::command_with_paiml_help;
use bashrs::cli::{execute_command, Cli};
use bashrs::models::Diagnostic;
use clap::FromArgMatches;
use std::error::Error;
use std::process;

const PRODUCT: sovereign_update::Product = sovereign_update::Product {
    bin: "bashrs",
    repo: "paiml/bashrs",
    version: env!("CARGO_PKG_VERSION"),
    build_sha: None,
    release_asset: Some("{bin}-{tag}-{target}.tar.gz"),
    nightly: false,
};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    // `update` is dispatched before the CLI parser so the running executable is always `bashrs`.
    if args.get(1).is_some_and(|a| a == "update") {
        std::process::exit(sovereign_update::update_main(&PRODUCT, &args[2..]));
    }
    sovereign_update::startup(&PRODUCT, &args);

    let cli = Cli::from_arg_matches(&command_with_paiml_help().get_matches())
        .unwrap_or_else(|e| e.exit());
    let result = execute_command(cli);
    if let Err(error) = result {
        // CommandFailed errors already have fully formatted output (e.g. parse diagnostics)
        if let bashrs::models::Error::CommandFailed { message } = &error {
            eprintln!("{message}");
        } else {
            // Create rich diagnostic from error (handles WithContext automatically)
            let diagnostic = Diagnostic::from_error(&error, None);
            eprintln!("{diagnostic}");
        }

        // Optional: Print original error chain for debugging
        if std::env::var("RASH_DEBUG").is_ok() {
            eprintln!("\nDebug trace:");
            eprintln!("  {error}");
            let mut source = error.source();
            while let Some(err) = source {
                eprintln!("  Caused by: {err}");
                source = err.source();
            }
        }

        // Issue #6: Different exit codes based on error type
        // Exit 1: General errors (lint failures, validation errors, etc.)
        // Exit 2: Tool failures (I/O errors, invalid arguments, etc.)
        // Unwrap WithContext to get the inner error for exit code matching
        let inner_error = match &error {
            bashrs::models::Error::WithContext { inner, .. } => inner.as_ref(),
            other => other,
        };

        let exit_code = match inner_error {
            bashrs::models::Error::Io(_) => 2, // File not found, permission denied, etc.
            bashrs::models::Error::Parse(_) => 2, // Invalid input
            bashrs::models::Error::Internal(_) => 2, // Tool failure
            _ => 1,                            // Lint failures, validation errors, etc.
        };

        process::exit(exit_code);
    }
}
