//! The bashrs MCP server.
//!
//! It gives an MCP client the checks of the `bashrs` command line: [`lint`](tools::lint),
//! [`purify`](tools::purify), [`transpile`](tools::transpile) and
//! [`installer_check`](tools::installer). Every tool reads the text it is given and nothing else.
//! No tool runs a script, opens a file or writes one, and the same text gives the same answer.
//!
//! A tool that cannot do its work answers with `isError: true` and the reason, so that the model
//! sees it and can correct the script. The answer of a tool follows the `outputSchema` that
//! `tools/list` shows.
//!
//! ```
//! let server = rash_mcp::server().expect("the server is built");
//! # let _ = server;
//! ```
#![forbid(unsafe_code)]

pub mod stdio;
pub mod tools;

use pmcp::Server;

/// The server with all its tools, not yet connected to a transport.
///
/// # Errors
///
/// If pmcp refuses the definition of the server.
pub fn server() -> pmcp::Result<Server> {
    let builder = Server::builder()
        .name("rash-mcp")
        .version(env!("CARGO_PKG_VERSION"));
    tools::add_to(builder).build()
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};
    use tokio::io::{duplex, AsyncReadExt, AsyncWriteExt, BufReader};

    /// What the server answers to `lines`. The end of the input ends it.
    async fn session(lines: &[Value]) -> Vec<Value> {
        let (mut to_server, input) = duplex(1 << 20);
        let (output, mut from_server) = duplex(1 << 20);
        let transport = crate::stdio::Lines::new(BufReader::new(input), output);
        let server = crate::server().expect("a server");
        let served = tokio::spawn(server.run(transport));
        for line in lines {
            let line = format!("{line}\n");
            to_server.write_all(line.as_bytes()).await.expect("written");
        }
        drop(to_server);
        let mut text = String::new();
        let read = from_server.read_to_string(&mut text).await;
        read.expect("UTF-8");
        served.await.expect("no panic").expect("no error");
        let message = |line| serde_json::from_str(line).expect("JSON");
        text.lines().map(message).collect()
    }

    fn request(id: usize, method: &str, params: &Value) -> Value {
        json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
    }

    #[tokio::test]
    async fn test_1418_a_client_can_list_and_call_every_tool() {
        let client = json!({"name": "test", "version": "1"});
        let hello = json!({
            "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": client
        });
        let script = json!({"source": "mkdir a\n"});
        let calls = [
            ("installer_check", json!({"installer_toml": ""})),
            ("lint", script.clone()),
            ("purify", script),
            ("transpile", json!({"source": "fn main() {}"})),
        ];
        let mut lines = vec![
            request(8, "initialize", &hello),
            request(9, "tools/list", &json!({})),
        ];
        for (id, (tool, arguments)) in calls.iter().enumerate() {
            let params = json!({"name": tool, "arguments": arguments});
            lines.push(request(id, "tools/call", &params));
        }
        let answers = session(&lines).await;
        assert_eq!(answers.len(), 6);
        let of = |id: usize| {
            let answer = answers.iter().find(|a| a["id"] == json!(id));
            &answer.expect("an answer")["result"]
        };
        assert_eq!(of(8)["serverInfo"]["name"], "rash-mcp");
        assert_eq!(of(8)["serverInfo"]["version"], env!("CARGO_PKG_VERSION"));
        let listed = of(9)["tools"].as_array().expect("a list");
        let mut listed: Vec<_> = listed.iter().map(|t| t["name"].as_str()).collect();
        listed.sort_unstable();
        assert_eq!(listed, calls.each_ref().map(|(tool, _)| Some(*tool)));
        for id in 0..calls.len() {
            assert_eq!(of(id)["isError"], json!(false), "{}", of(id));
            assert!(of(id)["structuredContent"].is_object());
        }
    }

    #[test]
    fn test_1418_the_registry_file_fits_the_crate() {
        let file: Value = serde_json::from_str(include_str!("../server.json")).expect("JSON");
        let version = env!("CARGO_PKG_VERSION");
        let package = &file["packages"][0];
        assert_eq!(
            (&file["version"], &package["version"]),
            (&json!(version), &json!(version))
        );
        assert_eq!(package["identifier"], env!("CARGO_PKG_NAME"));
        assert_eq!(package["registryType"], "cargo");
        assert_eq!(package["transport"]["type"], "stdio");
        let description = file["description"].as_str().expect("a text");
        assert!(description.len() <= 100, "the registry takes no more");
        // The registry looks for this line in the README on crates.io.
        let name = file["name"].as_str().expect("a name");
        let line = format!("- mcp-name: {name}\n");
        assert!(include_str!("../README.md").contains(&line));
    }
}
