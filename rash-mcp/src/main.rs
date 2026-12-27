//! `rash-mcp`: the bashrs MCP server over stdin and stdout.
#![forbid(unsafe_code)]

use std::process::ExitCode;

use rash_mcp::stdio::stdio;

const HELP: &str = "\
The bashrs MCP server. It speaks the Model Context Protocol over stdin and stdout
and ends when stdin closes. An MCP client starts it, for example:

    claude mcp add bashrs -- rash-mcp

Usage: rash-mcp [--help | --version]
";

fn main() -> ExitCode {
    let arguments: Vec<_> = std::env::args_os().skip(1).collect();
    match arguments.as_slice() {
        [] => serve(),
        [one] if one == "--help" || one == "-h" => {
            print!("{HELP}");
            ExitCode::SUCCESS
        }
        [one] if one == "--version" || one == "-V" => {
            println!("rash-mcp {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        [first, ..] => {
            eprintln!("rash-mcp: unexpected argument {first:?}\n\n{HELP}");
            ExitCode::from(2)
        }
    }
}

/// Only protocol messages go to stdout. What went wrong goes to stderr.
fn serve() -> ExitCode {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_time()
        .build();
    let served = runtime.map_err(pmcp::Error::from).and_then(|runtime| {
        let served = runtime.block_on(async { rash_mcp::server()?.run(stdio()).await });
        // A read of stdin or a tool that still runs must not keep the process.
        runtime.shutdown_background();
        served
    });
    match served {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("rash-mcp: {error}");
            ExitCode::FAILURE
        }
    }
}
