---
schema_version: "1.0"
kind: cli
entrypoints: [rash/src/bin/bashrs.rs]
contract_count: 31
---

<p align="center">
  <img src=".github/bashrs-hero.svg" width="800" alt="bashrs">
</p>

<h1 align="center">bashrs</h1>

<p align="center">
  <strong>Rust-to-POSIX Shell Transpiler</strong>
</p>

<p align="center">
  <a href="https://crates.io/crates/bashrs">
    <img src="https://img.shields.io/crates/v/bashrs.svg" alt="crates.io">
  </a>
  <a href="https://docs.rs/bashrs">
    <img src="https://docs.rs/bashrs/badge.svg" alt="docs.rs">
  </a>
  <a href="https://github.com/paiml/bashrs/actions">
    <img src="https://github.com/paiml/bashrs/actions/workflows/ci.yml/badge.svg"
         alt="CI">
  </a>
  <a href="LICENSE">
    <img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="MIT License">
  </a>
  <a href="https://blog.rust-lang.org/2025/10/30/Rust-1.91.0/">
    <img src="https://img.shields.io/badge/rust-1.91%2B-blue.svg" alt="Rust 1.91+">
  </a>
</p>

<p align="center">
  <a href="#installation">Installation</a> |
  <a href="#quick-start">Quick Start</a> |
  <a href="#features">Features</a> |
  <a href="https://paiml.github.io/bashrs/">Book</a> |
  <a href="https://docs.rs/bashrs">API Docs</a>
</p>

A bidirectional shell safety tool that transpiles Rust to deterministic
POSIX shell scripts and purifies legacy bash into safe, portable shell.
Also known as **Rash** (the library crate). Part of the PAIML Sovereign
AI Stack transpiler family alongside
[depyler](https://github.com/paiml/depyler) and
[decy](https://github.com/paiml/decy).

---

## Table of Contents

- [What is bashrs?](#what-is-bashrs)
- [Installation](#installation)
- [Quick Start](#quick-start)
- [Features](#features)
- [Architecture](#architecture)
- [Quality](#quality)
- [Sovereign AI Stack](#sovereign-ai-stack)
- [Documentation](#documentation)
- [Verify](#verify)
- [Contracts](#contracts)
- [Contributing](#contributing)
- [License](#license)

## What is bashrs?

Shell scripts power CI/CD pipelines, deployment automation, and system
configuration across every production environment. They are also
notoriously fragile -- unquoted variables, non-idempotent operations,
and injection vulnerabilities are the norm, not the exception.

bashrs solves this in two directions:

1. **Rust to Shell** -- Write type-safe Rust, transpile to
   deterministic POSIX shell with automatic safety guarantees.
2. **Shell to Shell** -- Purify existing bash scripts by rewriting
   unsafe patterns at the AST level, not just warning about them.

Generated scripts run on any POSIX-compliant system with zero runtime
dependencies. Same input always produces identical output.

## Installation

### CLI

```console
cargo install bashrs
```

### MCP server

[`rash-mcp`](rash-mcp/README.md) gives an AI client the tools `lint`, `purify`,
`transpile` and `installer_check`. From a checkout:

```console
cargo install --path rash-mcp
claude mcp add bashrs -- rash-mcp
```

### Library

Add to your `Cargo.toml`:

```toml
[dependencies]
bashrs = "8.3"
```

## Quick Start

### Write Rust, Get Safe Shell

```rust
// install.rs
fn main() {
    let version = env_var_or("VERSION", "1.0.0");
    let prefix = env_var_or("PREFIX", "/usr/local");
    let bin = format!("{}/bin", prefix);

    println!("Installing MyApp {} to {}", version, bin);

    if fs_exists("myapp") {
        mkdir(bin);
        cp("myapp", bin);
        println!("Installed");
    } else {
        eprintln!("There is no myapp in this folder");
        exit(1);
    }
}
```

Transpile to safe POSIX shell:

```console
bashrs build install.rs -o install.sh
```

### Purify Existing Bash

**Before** (bash):
```text
#!/bin/bash
set -euo pipefail
release=$1
if [[ $release == v* && -n $APP_DIR ]]; then
  mkdir $APP_DIR/releases/$release
  rm $APP_DIR/current
  ln -s $APP_DIR/releases/$release $APP_DIR/current
  echo -e "installed\t$release"
fi
```

**After** (what `bashrs purify` writes, for any POSIX `sh`):
```text
#!/bin/sh
set -eu
release="$1"
if case "$release" in v*) true ;; *) false ;; esac && [ -n "$APP_DIR" ]; then
  mkdir -p "$APP_DIR"/releases/"$release"
  rm -f "$APP_DIR"/current
  ln -s "$APP_DIR"/releases/"$release" "$APP_DIR"/current
  printf '%b\n' "installed\t$release"
fi
```

Quoting an argument, replacing `$RANDOM` and adding `-p` or `-f` can change what
the script does, so each prints a warning with the line. `mkdir lock || exit 1`
stays as written, because there the script needs the error. A bash feature that
cannot be written in `sh`, such as an array, is an error: `purify` translates
it or refuses it, and does not guess. The book lists
[what it cannot check](https://paiml.github.io/bashrs/concepts/purification.html).

### CLI Usage

```console
# Transpile Rust to shell
bashrs build input.rs -o output.sh

# Purify legacy bash scripts
bashrs purify messy.sh -o clean.sh

# Lint shell scripts (including Dockerfiles)
bashrs lint script.sh

# Quality scoring
bashrs score script.sh

# Interactive REPL
bashrs repl

# List the places that a mutation test would change
bashrs mutate script.sh --show-survivors
```

## Features

- **POSIX Compliance** -- Generated scripts target POSIX `sh`. The tests
  run them with `dash` and `bash`.
- **Injection Prevention** -- Automatic variable quoting, word-split
  protection, and glob expansion suppression at the AST level.
- **ShellCheck** -- 16,678 of the 16,680 scripts that the corpus
  transpiles from Rust have no ShellCheck error.
- **Dockerfile/Makefile Transpilation** -- Transpile and lint
  Dockerfiles and Makefiles alongside shell scripts.
- **Built-in Linter** -- 100+ lint rules with auto-fix, severity
  levels, and `.bashrsignore` support.
- **Built-in Formatter** -- Changes only the layout of a script, with
  settings in a TOML file. A script it cannot read stays as it is.
- **Deterministic Output** -- Same input always produces identical
  scripts. Verified across 18,814 corpus entries.
- **Mutation Sites** -- `bashrs mutate` counts the places in a script that
  10 mutation operators would change. It does not run the changed scripts.

### Next to ShellCheck

ShellCheck finds problems. `bashrs purify` also writes the changed script:

| In the script | ShellCheck | `bashrs purify` |
|---------------|------------|-----------------|
| `rm $dir/x` | Warns: not quoted | `rm -f "$dir"/x`, with a warning |
| `[[ $x == v* ]]` run by `sh` | Warns: not in POSIX `sh` | A `case` that means the same |
| `mkdir build` | -- | `mkdir -p build`, with a warning |
| `x=$RANDOM` | -- | `x=0`, with a warning |

## Architecture

bashrs is a workspace of six crates:

| Crate | Purpose |
|-------|---------|
| `bashrs` (rash) | Core library: parser, transpiler, linter, formatter |
| `bashrs-specs` | Formal verification specs and benchmarks |
| `bashrs-oracle` | ML-powered error classification |
| `bashrs-wasm` | Browser-compatible WASM build |
| `bashrs-showcase` | The browser page that purifies as you type |
| `bashrs-runtime` | Runtime support for transpiled scripts |

The transpilation pipeline:

```
Rust Source --> Parse (syn) --> Rash IR --> POSIX Shell AST --> Emit
                                  |
                                  +--> Makefile AST --> Emit
                                  |
                                  +--> Dockerfile AST --> Emit
```

The purification pipeline:

```
Bash Source --> Parse (AST) --> Safety Analysis --> Rewrite --> Emit
```

## Quality

| What | Measured |
|------|----------|
| Library tests | 17,812 pass |
| `purify` corpus | of 219 scripts, 133 do the same, 86 are refused, 0 do something else |
| Rust and build-file corpus | of 18,814 entries, 18,524 transpile, same bytes each time, and 290 are refused |

For the entries that are Rust programs, the second corpus also compares what
the script does with what the program does. [The book](https://paiml.github.io/bashrs/transpiler/corpus.html)
says what its score means.

A release needs at least 95% line coverage (`make coverage-gate`).

Falsification tests for `purify` and Makefile line preservation run
against real shells (`bash` and `sh`) and property-generated inputs:

```console
# Contract falsification tests for purification and Makefile line preservation
cargo test -p bashrs --lib falsify_PURIFY_
```

### Performance

Measured with the two example scripts above, in a release build:

| Command | CPU time | Peak memory |
|---------|----------|-------------|
| `build`, `purify`, `format` | about 4 ms | about 10 MB |
| `lint` | about 0.1 s | 25 MB |

## Sovereign AI Stack

bashrs is part of the PAIML Sovereign AI Stack -- a pure-Rust ecosystem
for privacy-preserving ML infrastructure.

| Layer | Crate | Purpose |
|-------|-------|---------|
| Compute | [aprender-compute](https://crates.io/crates/aprender-compute) | SIMD/GPU primitives (AVX2/AVX-512/NEON) |
| ML | [aprender](https://crates.io/crates/aprender) | ML algorithms, APR v2 model format |
| Training | [aprender-train](https://crates.io/crates/aprender-train) | Autograd, LoRA/QLoRA, quantization |
| Inference | [aprender-serve](https://crates.io/crates/aprender-serve) | LLM inference, GPU kernels |
| Distribution | [aprender-distribute](https://crates.io/crates/aprender-distribute) | Distributed compute (CPU/GPU/Remote) |
| Orchestration | [aprender-orchestrate](https://crates.io/crates/aprender-orchestrate) | Stack coordination and CLI |
| Transpilers | **bashrs**, [depyler](https://crates.io/crates/depyler), [decy](https://crates.io/crates/decy) | Rust to Shell and Shell purification (`bashrs`); Python/C to Rust (`depyler`, `decy`) |
| Verification | [aprender-contracts](https://crates.io/crates/aprender-contracts) | YAML contract verification |

## Documentation

- **The Rash Book**: [paiml.github.io/bashrs](https://paiml.github.io/bashrs/) -- canonical documentation with tested examples
- **API Reference**: [docs.rs/bashrs](https://docs.rs/bashrs)
- **Cookbook**: [bashrs-cookbook](https://github.com/paiml/bashrs-cookbook) -- examples and recipes
- **Changelog**: [CHANGELOG.md](CHANGELOG.md)

## Verify

This README is a checked document. CI turns it into one `readme:Readme`
node and validates it against the SHACL shape in
[`contracts/readme-root.yaml`](contracts/readme-root.yaml). Every command
in a `bash` fence must be one a merge-path CI job runs; fences labelled
`console` or `text` are illustration. No CI job runs the shape check yet:
`pv-readme` is not on the runners. Until it is, these are run by hand:

```text
pv-readme --check
sh tests/readme-shape-falsifier.sh
```

The second command plants four defects in a copy of this file and requires
each to be refused.

## Contracts

bashrs carries <!-- CONTRACT_COUNT_START -->21<!-- CONTRACT_COUNT_END -->
contract files under [`contracts/`](contracts/). `pv-readme --write` renders
that number by walking the directory for regular `*.yaml` files; the 10
symlinked contracts from `provable-contracts` are not followed. The
frontmatter `contract_count:` is `contracts/census.json` `n_files`, which
counts the symlinked contracts too. `sh tests/readme-count-falsifier.sh`
checks both numbers and this paragraph.

## Contributing

1. Fork the repository
2. Make changes on a feature branch and open a pull request against `main`
3. Run quality gates: `make lint && make test`
4. Run coverage: `make coverage`
5. Submit a pull request

## License

MIT License. See [LICENSE](LICENSE) for details.

---

<div align="center">
<sub>Part of the <a href="https://github.com/paiml">PAIML</a> Sovereign AI Stack</sub>
</div>
