//! A session with the server, inside one process.
//!
//! ```bash
//! cargo run -p rash-mcp --example session
//! ```
#![allow(clippy::expect_used)]

use rash_mcp::stdio::Lines;
use serde_json::{json, Value};
use tokio::io::{duplex, AsyncBufReadExt, AsyncWriteExt, BufReader};

fn requests() -> Vec<Value> {
    let client = json!({"name": "example", "version": "1"});
    let hello = json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": client});
    let bash = "#!/bin/bash\nmkdir work\nrm -r $1\n";
    let call = |tool: &str| json!({"name": tool, "arguments": {"source": bash}});
    vec![
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": hello}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": call("lint")}),
        json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": call("purify")}),
    ]
}

#[tokio::main]
async fn main() -> pmcp::Result<()> {
    let (mut to_server, input) = duplex(1024 * 1024);
    let (output, from_server) = duplex(1024 * 1024);
    let transport = Lines::new(BufReader::new(input), output);
    let served = tokio::spawn(rash_mcp::server()?.run(transport));

    for request in requests() {
        println!("-> {request}");
        let line = format!("{request}\n");
        to_server.write_all(line.as_bytes()).await?;
    }
    // The end of the input ends the session, after the last answer.
    drop(to_server);

    let mut answers = BufReader::new(from_server).lines();
    while let Some(line) = answers.next_line().await? {
        let answer: Value = serde_json::from_str(&line)?;
        println!("<- {}", serde_json::to_string_pretty(&answer)?);
    }
    served.await.expect("the server does not panic")
}
