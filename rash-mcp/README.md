# rash-mcp

The [Model Context Protocol](https://modelcontextprotocol.io) server of
[bashrs](https://github.com/paiml/bashrs). An AI client can lint, purify and
transpile shell scripts with it, before it hands them to you.

- mcp-name: io.github.paiml/rash

## Install

From a checkout of the repository:

```bash
cargo install --path rash-mcp
```

```bash
claude mcp add bashrs -- rash-mcp
```

Version 1.0.0 on crates.io is no server. It prints an example and ends.

## Tools

| Tool | What it does |
|---|---|
| `lint` | Finds defects in a shell script, Makefile or Dockerfile, with a fix where there is one |
| `purify` | Turns bash into POSIX sh that gives the same result on each run and can run twice |
| `transpile` | Turns a program in a small subset of Rust into POSIX sh |
| `installer_check` | Validates and audits the text of a bashrs `installer.toml` |

Every tool has an input schema and an output schema. None of them runs a script,
reads or writes a file, or opens a network connection. The same text gives the
same answer.

The [chapter in the book](https://paiml.github.io/bashrs/reference/mcp-server.html)
has the details.

## Try it without a client

```bash
cargo run -p rash-mcp --example session
```

## How it is built

- [pmcp](https://crates.io/crates/pmcp) speaks the protocol and makes the schemas
  from the Rust types.
- `src/stdio.rs` is the transport. The one of pmcp 2.27.3 ends the server at the
  first line that it cannot read.
- Each call runs on a thread of its own. A panic or a deeply nested text ends
  that call, not the server.

```bash
cargo test -p rash-mcp
```

```bash
cargo mutants -p rash-mcp --test-package rash-mcp
```
