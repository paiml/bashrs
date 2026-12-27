# MCP Server

`rash-mcp` is a server for the [Model Context Protocol](https://modelcontextprotocol.io). It gives an AI client the checks of bashrs, so that the client can test a script before it hands it to you.

## Install

From a checkout of the repository:

```bash
cargo install --path rash-mcp
```

Then tell your client to start `rash-mcp`. In Claude Code:

```bash
claude mcp add bashrs -- rash-mcp
```

In a client with a JSON file:

```json
{
  "mcpServers": {
    "bashrs": { "command": "rash-mcp" }
  }
}
```

`rash-mcp` 1.0.0 on crates.io is no server. It prints an example and ends. Use 8.3.0 or later.

## Tools

| Tool | Input | Answer |
|---|---|---|
| `lint` | `source`, and `kind`: `shell` (default), `makefile` or `dockerfile` | the findings, each with code, severity, place and fix |
| `purify` | `source` | the POSIX sh script, each changed line with its reason, and warnings |
| `transpile` | `source`, one Rust file with `fn main` | the POSIX sh script |
| `installer_check` | `installer_toml` | whether it is valid, and what the audit finds |

They call the same code as `bashrs lint`, `purify`, `build` and `installer audit`.

## What it does not do

- It runs no script, and it reads and writes no file. Send the text itself. `installer_check` therefore cannot read a script file that a step names, and says so.
- It opens no network connection.
- It takes at most 1 MiB of text in a call, and 64 KiB of Rust.

## When something is wrong

A tool that cannot do its work answers with `isError: true` and the reason, so the model can correct its input:

```text
No POSIX sh equivalent: line 2: `coproc`
```

A line that is no valid message gets a JSON-RPC error, and the server goes on. When stdin closes, it first gives the answers that it still owes, for at most 30 seconds, and ends.
