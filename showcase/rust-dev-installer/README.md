# Rust Development Environment Installer

A complete Rust development environment setup using the bashrs installer framework.

## What's Installed

This installer sets up:

### Toolchains
- **Rustup** - Rust toolchain manager
- **Rust Stable** - Default stable toolchain with clippy and rustfmt
- **Rust Nightly** - Nightly toolchain with miri for testing

### Cargo Tools
- **cargo-watch** - Watch for file changes and run commands
- **cargo-nextest** - Next-generation test runner
- **cargo-audit** - Security vulnerability scanner
- **cargo-deny** - Dependency policy enforcement
- **cargo-llvm-cov** - Code coverage using LLVM
- **cargo-mutants** - Mutation testing
- **sccache** - Build caching for faster compilation

### System Dependencies
- build-essential (gcc, make, etc.)
- pkg-config
- libssl-dev
- curl

## Usage

### Dry Run (Preview)

```bash
bashrs installer run ./showcase/rust-dev-installer --dry-run
```

### Full Installation

```bash
bashrs installer run ./showcase/rust-dev-installer
```

### Audit the Installer

```bash
bashrs installer audit ./showcase/rust-dev-installer
```

The audit fails with a critical finding, SEC007: the step `install-rustup` runs what `curl` downloads from https://sh.rustup.rs without a check of it. This is how rustup is installed. To accept it, add `--ignore SEC007`.

## Features Demonstrated

- **Postconditions**: A command after each step checks that it worked, and a failure stops the run
- **Dependencies**: `depends_on` names the steps that must come before
- **Idempotency**: Safe to run multiple times

## Step Graph

```
install-deps
     │
     ▼
install-rustup
     │
     ├──────────────────┬────────────────┐
     ▼                  ▼                ▼
install-stable    configure-shell   (parallel)
     │
     ├──────────────────┬────────────────┐
     ▼                  ▼                ▼
install-nightly   install-cargo-tools   install-sccache
     │                  │                │
     └──────────────────┴────────────────┘
                        │
                        ▼
              verify-installation
```

## Customization

Edit `installer.toml` to customize:

- Add/remove cargo tools in step `install-cargo-tools`
- Modify shell configuration in step `configure-shell`
- Add project-specific dependencies
