//! # Rash - Rust to Shell Transpiler
// Allow uppercase TASK_IDs in test function names (EXTREME TDD naming convention)
#![cfg_attr(test, allow(non_snake_case))]
// Allow unwrap in test code - tests should panic on unexpected conditions
#![cfg_attr(test, allow(clippy::unwrap_used))]
// Allow indexing in test code - tests should panic on out-of-bounds
#![cfg_attr(test, allow(clippy::indexing_slicing))]
// Allow absurd extreme comparisons (defensive test assertions like usize >= 0)
#![allow(clippy::absurd_extreme_comparisons)]
// Rust 1.93: doc comments before dead-code-eliminated items trigger unused_doc_comments
#![allow(unused_doc_comments)]
// Allow multiple crate versions - transitive dependencies from different crates
#![allow(clippy::multiple_crate_versions)]
//!
//! Rash is a Rust-to-POSIX shell script transpiler that generates safe, deterministic,
//! and verifiable shell scripts from a restricted Rust subset.
//!
//! ## Features
//!
//! - **POSIX Compliance**: Generated scripts target POSIX `sh`. The tests run them with `dash`
//!   and `bash`
//! - **Safety**: Injection attack prevention, proper quoting, verified output
//! - **Determinism**: Same input always produces identical output
//! - **ShellCheck**: `bashrs corpus run` checks each generated script, and the README says how
//!   many have no error
//!
//! ## Quick Start
//!
//! ```rust
//! use bashrs::{transpile, Config};
//!
//! let rust_code = r#"
//!     fn main() {
//!         let greeting = "Hello, World!";
//!         echo(greeting);
//!     }
//!
//!     fn echo(msg: &str) {}
//! "#;
//!
//! let shell_script = transpile(rust_code, &Config::default()).unwrap();
//! assert!(shell_script.contains("#!/bin/sh"));
//! ```
//!
//! ## Main Functions
//!
//! - [`transpile`]: Convert Rust code to shell script
//! - [`check`]: Validate Rust code without generating output
//!
//! ## Configuration
//!
//! ```rust
//! use bashrs::{Config, transpile};
//! use bashrs::models::{ShellDialect, VerificationLevel};
//!
//! let config = Config {
//!     target: ShellDialect::Posix,
//!     verify: VerificationLevel::Strict,
//!     optimize: true,
//!     ..Config::default()
//! };
//!
//! let rust_code = "fn main() { let x = 42; }";
//! let result = transpile(rust_code, &config);
//! assert!(result.is_ok());
//! ```

// `#[contract]` on every function contracts/binding.yaml binds (CE-4, #1235).
#[macro_use]
extern crate provable_contracts_macros;

/// Action script generator (`action-contract/v1` to a work-step script)
#[cfg(not(target_arch = "wasm32"))]
pub mod action_build;
/// Typed action contract (`action-contract/v1`): parser and validation
#[cfg(not(target_arch = "wasm32"))]
pub mod action_contract;
/// Abstract syntax tree types and validation
pub mod ast;
/// Bash script parsing and AST generation
pub mod bash_parser;
/// Bash quality tools (test generation, coverage, formatting, scoring)
#[cfg(not(target_arch = "wasm32"))]
pub mod bash_quality;
/// Bash script transpilation and purification
pub mod bash_transpiler;
/// build.rs integration with auto-discovery
#[cfg(not(target_arch = "wasm32"))]
pub mod build_rs;
/// Command-line interface for bashrs
#[cfg(all(not(target_arch = "wasm32"), feature = "clap"))]
pub mod cli;
/// Configuration types and error handling
pub mod clock;
/// Rust compiler integration for transpilation
#[cfg(all(not(target_arch = "wasm32"), feature = "compile"))]
pub mod compiler;
/// Shell artifact compliance system (SPEC-COMPLY-2026-001)
#[cfg(not(target_arch = "wasm32"))]
pub mod comply;
/// Shell configuration file management and analysis
pub mod config;
/// Container and sandbox support
#[cfg(all(not(target_arch = "wasm32"), feature = "compile"))]
pub mod container;
/// Corpus-driven transpilation quality measurement (Popperian falsification)
#[cfg(not(target_arch = "wasm32"))]
pub mod corpus;
pub mod drift_verdict;
/// Shell script code emission
pub mod emitter;
pub mod equivalence_verdict;
/// Formal verification and proof generation
#[cfg(not(target_arch = "wasm32"))]
pub mod formal;
/// Shell script formatting
pub mod formatter;
/// Allowlist (`gate-allowlist/v1`): parser and contract check
#[cfg(not(target_arch = "wasm32"))]
pub mod gate_allowlist;
/// Gate script generator: validated contract in, script text out
#[cfg(not(target_arch = "wasm32"))]
pub mod gate_build;
/// Typed gate contract: parser and validation
#[cfg(not(target_arch = "wasm32"))]
pub mod gate_contract;
/// Quality gate configuration and enforcement
#[cfg(not(target_arch = "wasm32"))]
pub mod gates;
/// TDD-first installer framework
#[cfg(not(target_arch = "wasm32"))]
pub mod installer;
/// Intermediate representation for transpilation
pub mod ir;
/// Bounded symbolic values for Kani harnesses (see GH-212)
#[cfg(kani)]
pub mod kani_bounded;
/// Shell script linting with ShellCheck-equivalent rules
pub mod linter;
#[cfg(feature = "lsp")]
pub mod lsp;
/// Makefile parsing and purification
pub mod make_parser;
pub mod models;
/// Quality gates with rich reporting and fault localization (ML-001 to ML-012)
#[cfg(not(target_arch = "wasm32"))]
pub mod quality;
/// Interactive REPL: runs, purifies, lints, parses and explains commands
#[cfg(all(not(target_arch = "wasm32"), feature = "rustyline"))]
pub mod repl;
/// Parser and compiler services
pub mod services;
/// Standard library function mappings
pub mod stdlib;
/// Stdlib function metadata (extracted for file-size discipline)
pub mod stdlib_metadata;
/// Test case generation from shell scripts
#[cfg(not(target_arch = "wasm32"))]
pub mod test_generator;
/// Tracing infrastructure for diagnostics and debugging
pub mod tracing;
/// Builder API for programmatic transpilation
pub mod transpiler;
/// Type system with taint tracking for injection safety
pub mod types;
/// AST and output validation
pub mod validation;
/// Output verification and shellcheck integration
#[cfg(not(target_arch = "wasm32"))]
pub mod verifier;

/// Terminal User Interface (TUI) with ratatui
#[cfg(feature = "tui")]
pub mod tui;

#[cfg(test)]
pub mod testing;

#[cfg(test)]
#[path = "coverage_integration_tests.rs"]
mod coverage_integration_tests;

// CE-5 (#1236): `ci / test` runs library tests only; the build-script contract
// tests under tests/ are compiled into this target so that job runs them.
// Each of those files loads build_support/binding_{check,yaml}.rs itself, as it must when it
// is built as its own test target, so here the two files are loaded once per test file.
#[cfg(all(test, repo_checkout))]
#[allow(clippy::duplicate_mod)]
#[path = "../tests/build_binding_check.rs"]
mod build_binding_check;
#[cfg(all(test, repo_checkout))]
#[allow(clippy::duplicate_mod)]
#[path = "../tests/build_binding_yaml.rs"]
mod build_binding_yaml;
#[cfg(all(test, repo_checkout))]
#[allow(clippy::duplicate_mod)]
#[path = "../tests/build_contract_conditions.rs"]
mod build_contract_conditions;
#[cfg(all(test, repo_checkout))]
#[allow(clippy::duplicate_mod)]
#[path = "../tests/build_contract_macros.rs"]
mod build_contract_macros;

// GH-1399: `build.rs` sets `repo_checkout` beside `contracts/`. Without it none of these tests
// would run, so a checkout that lost it has to fail.
#[cfg(test)]
#[test]
fn test_1399_a_checkout_runs_the_repository_tests() {
    let contracts = concat!(env!("CARGO_MANIFEST_DIR"), "/../contracts/binding.yaml");
    assert_eq!(
        cfg!(repo_checkout),
        std::path::Path::new(contracts).exists()
    );
}

// CE-6 (#1237): the contract falsification tests under tests/ are compiled into this
// target too, so `ci / test` runs the test every `falsification_tests[].test` names.
// They are integration tests and say `use bashrs::...`; this alias lets the same
// source file build here and as its own test target.
#[cfg(test)]
extern crate self as bashrs;
#[cfg(all(test, repo_checkout))]
#[path = "../tests/corpus_registry_contract_tests.rs"]
mod corpus_registry_contract_tests;
#[cfg(all(test, repo_checkout))]
#[path = "../tests/dogfood_selflint_ratchet_contract_tests.rs"]
mod dogfood_selflint_ratchet_contract_tests;
#[cfg(all(test, repo_checkout))]
#[path = "../tests/encoder_roundtrip_contract_tests.rs"]
mod encoder_roundtrip_contract_tests;
#[cfg(all(test, repo_checkout))]
#[path = "../tests/linter_coverage_contract_tests.rs"]
mod linter_coverage_contract_tests;
#[cfg(all(test, repo_checkout))]
#[path = "../tests/linter_det_idem_contract_tests.rs"]
mod linter_det_idem_contract_tests;
#[cfg(all(test, repo_checkout))]
#[path = "../tests/linter_docker_make_contract_tests.rs"]
mod linter_docker_make_contract_tests;
#[cfg(all(test, repo_checkout))]
#[path = "../tests/linter_security_contract_tests.rs"]
mod linter_security_contract_tests;
#[cfg(all(test, repo_checkout))]
#[path = "../tests/module_tree_contract_tests.rs"]
mod module_tree_contract_tests;
#[cfg(all(test, repo_checkout))]
#[path = "../tests/parse_json_contract_tests.rs"]
mod parse_json_contract_tests;
#[cfg(all(test, repo_checkout))]
#[path = "../tests/parser_soundness_contract_tests.rs"]
mod parser_soundness_contract_tests;
#[cfg(all(test, repo_checkout))]
#[path = "../tests/property_falsification_tests.rs"]
mod property_falsification_tests;
#[cfg(all(test, repo_checkout))]
#[path = "../tests/purification_contract_tests.rs"]
mod purification_contract_tests;
#[cfg(all(test, repo_checkout))]
#[path = "../tests/transpiler_core_contract_tests.rs"]
mod transpiler_core_contract_tests;
#[cfg(all(test, repo_checkout))]
#[path = "../tests/transpiler_stdlib_contract_tests.rs"]
mod transpiler_stdlib_contract_tests;

// WebAssembly support removed - use probar/simular/jugar instead

pub use emitter::{DecisionTrace, TranspilerDecision};
pub use models::{Config, Error, Result};
pub use transpiler::Transpiler;

/// Transpile Rust source code to POSIX shell script.
///
/// This is the main entry point for the Rash transpiler. It takes Rust source code
/// and converts it to a POSIX-compliant shell script with full validation.
///
/// # Arguments
///
/// * `input` - Rust source code as a string
/// * `config` - Configuration options for transpilation
///
/// # Returns
///
/// * `Ok(String)` - Generated shell script
/// * `Err(Error)` - Transpilation error (parse, validation, emission)
///
/// # Examples
///
/// ## Basic Usage
///
/// ```rust
/// use bashrs::{transpile, Config};
///
/// let rust_code = r#"
///     fn main() {
///         let message = "Hello from Rash";
///         echo(message);
///     }
///     fn echo(msg: &str) {}
/// "#;
///
/// let shell_script = transpile(rust_code, &Config::default()).unwrap();
/// assert!(shell_script.contains("#!/bin/sh"));
/// assert!(shell_script.contains("message="));
/// ```
///
/// ## With Custom Configuration
///
/// ```rust
/// use bashrs::{transpile, Config};
/// use bashrs::models::{ShellDialect, VerificationLevel};
///
/// let config = Config {
///     target: ShellDialect::Bash,
///     verify: VerificationLevel::Paranoid,
///     optimize: true,
///     ..Config::default()
/// };
///
/// let rust_code = "fn main() { let x = 1 + 2; }";
/// let result = transpile(rust_code, &config);
/// assert!(result.is_ok());
/// ```
///
/// ## Variable Assignment
///
/// ```rust
/// use bashrs::{transpile, Config};
///
/// let rust_code = r#"
///     fn main() {
///         let name = "Alice";
///         let age = 30;
///         let active = true;
///     }
/// "#;
///
/// let shell_script = transpile(rust_code, &Config::default()).unwrap();
/// assert!(shell_script.contains("name="));
/// assert!(shell_script.contains("age="));
/// ```
///
/// ## Function Calls
///
/// ```rust
/// use bashrs::{transpile, Config};
///
/// let rust_code = r#"
///     fn main() {
///         greet("World");
///     }
///     fn greet(name: &str) {}
/// "#;
///
/// let shell_script = transpile(rust_code, &Config::default()).unwrap();
/// assert!(shell_script.contains("greet"));
/// ```
///
/// # Errors
///
/// Returns `Err` if:
/// - Input cannot be parsed as valid Rust
/// - AST validation fails (unsupported features)
/// - IR generation fails
/// - Shell code emission fails
/// - Output validation fails (shellcheck, safety checks)
#[contract("transpiler-core-v1", equation = "transpilation")]
pub fn transpile(input: &str, config: &Config) -> Result<String> {
    let validation_pipeline = validation::pipeline::ValidationPipeline::new(config);

    let ast = services::parser::parse(input)?;
    ast::validate(&ast)?;
    validation_pipeline.validate_ast(&ast)?;

    let ir = ir::from_source_ast(&ast)?;
    validation_pipeline.validate_ir(&ir)?;

    let optimized = ir::optimize(ir, config)?;
    let shell_code = emitter::emit(&optimized)?;

    validation_pipeline.validate_output(&shell_code)?;

    Ok(shell_code)
}

/// Transpile Rust source code to POSIX shell script with decision tracing.
///
/// Same pipeline as [`transpile`], but collects a trace of emitter decisions
/// for fault localization via the SBFL module.
///
/// # Returns
///
/// * `Ok((String, DecisionTrace))` - Generated shell script and decision trace
/// * `Err(Error)` - Transpilation error
pub fn transpile_with_trace(input: &str, config: &Config) -> Result<(String, DecisionTrace)> {
    let validation_pipeline = validation::pipeline::ValidationPipeline::new(config);

    let ast = services::parser::parse(input)?;
    ast::validate(&ast)?;
    validation_pipeline.validate_ast(&ast)?;

    let ir = ir::from_source_ast(&ast)?;
    validation_pipeline.validate_ir(&ir)?;

    let optimized = ir::optimize(ir, config)?;
    let (shell_code, trace) = emitter::emit_with_trace(&optimized)?;

    validation_pipeline.validate_output(&shell_code)?;

    Ok((shell_code, trace))
}

/// Transpile Rust source code to POSIX shell script with lint validation.
///
/// Like [`transpile`], but additionally runs the built-in linter on the generated
/// shell output. Returns both the shell script and any lint diagnostics found.
///
/// # Arguments
///
/// * `input` - Rust source code as a string
/// * `config` - Configuration options for transpilation
///
/// # Returns
///
/// * `Ok((String, LintResult))` - Generated shell script and lint results
/// * `Err(Error)` - Transpilation error
pub fn transpile_with_lint(input: &str, config: &Config) -> Result<(String, linter::LintResult)> {
    let shell_code = transpile(input, config)?;
    let lint_result = linter::rules::lint_shell(&shell_code);
    Ok((shell_code, lint_result))
}

/// Transpile Rust source code to a Makefile.
///
/// Converts a Rust DSL into a valid Makefile using conventions:
/// - `let` bindings -> Makefile variables (`CC := gcc`)
/// - `target("name", &["deps"], &["recipes"])` -> Make targets
/// - `phony_target("name", ...)` -> `.PHONY` targets
///
/// Other statements of `main`, such as `for` or a call of another function, are left out of the
/// Makefile without an error, and an empty `main` gives a recipe that does not work. The command
/// `bashrs make build` refuses both.
///
/// # Arguments
///
/// * `input` - Rust source code using the Makefile DSL
/// * `config` - Has no effect yet
///
/// # Returns
///
/// * `Ok(String)` - Generated Makefile content
/// * `Err(Error)` - Transpilation error
pub fn transpile_makefile(input: &str, config: &Config) -> Result<String> {
    let _validation_pipeline = validation::pipeline::ValidationPipeline::new(config);

    let ast = services::parser::parse(input)?;
    ast::validate(&ast)?;

    emitter::makefile::emit_makefile(&ast)
}

/// Transpile Rust source code to a Dockerfile.
///
/// Converts a Rust DSL into a valid Dockerfile using conventions:
/// - `from_image("rust", "1.75-alpine")` -> `FROM rust:1.75-alpine`
/// - `run(&["cmd1", "cmd2"])` -> `RUN cmd1 && cmd2`
/// - `copy("src", "dst")` -> `COPY src dst`
/// - `workdir("/app")` -> `WORKDIR /app`
/// - `user("65534")` -> `USER 65534`
/// - `entrypoint(&["/app"])` -> `ENTRYPOINT ["/app"]`
///
/// # Arguments
///
/// * `input` - Rust source code using the Dockerfile DSL
/// * `config` - Has no effect yet
///
/// # Returns
///
/// * `Ok(String)` - Generated Dockerfile content
/// * `Err(Error)` - Transpilation error
pub fn transpile_dockerfile(input: &str, config: &Config) -> Result<String> {
    let _validation_pipeline = validation::pipeline::ValidationPipeline::new(config);

    let ast = services::parser::parse(input)?;
    ast::validate(&ast)?;

    emitter::dockerfile::emit_dockerfile(&ast)
}

/// Check if the given Rust code is valid for transpilation without generating output.
///
/// This function parses and validates the input Rust code but does not generate
/// shell script output. Useful for quick validation or IDE integration.
///
/// # Arguments
///
/// * `input` - Rust source code as a string
///
/// # Returns
///
/// * `Ok(())` - Code is valid and can be transpiled
/// * `Err(Error)` - Code has syntax or validation errors
///
/// # Examples
///
/// ## Valid Code
///
/// ```rust
/// use bashrs::check;
///
/// let valid_code = r#"
///     fn main() {
///         let x = 42;
///         let y = "hello";
///     }
/// "#;
///
/// assert!(check(valid_code).is_ok());
/// ```
///
/// ## Invalid Syntax
///
/// ```rust
/// use bashrs::check;
///
/// let invalid_code = "fn main( { }"; // Missing closing paren
/// assert!(check(invalid_code).is_err());
/// ```
///
/// ## Unsupported Features
///
/// ```rust
/// use bashrs::check;
///
/// let unsupported = r#"
///     fn main() {
///         let v = vec![1, 2, 3]; // Vec not supported in v1.0
///     }
/// "#;
///
/// // This may fail validation depending on the restricted subset
/// let result = check(unsupported);
/// ```
///
/// # Use Cases
///
/// - **IDE Integration**: Fast syntax checking without full transpilation
/// - **CI/CD Validation**: Verify Rash code before transpilation
/// - **Development**: Quick feedback loop for code validity
pub fn check(input: &str) -> Result<()> {
    let ast = services::parser::parse(input)?;
    ast::validate(&ast)?;
    Ok(())
}

/// The names that the script of a program calls as commands though nobody declares them, in
/// alphabetical order.
///
/// `git("status")` is a command of the system, and [`transpile`] cannot know which of them the
/// machine has. A typo looks the same. This leaves out the functions of the program, the builtins
/// of bashrs, and the commands that most systems have.
///
/// ```rust
/// let source = r#"fn main() { mkdir_p("/tmp/a"); git("status"); }"#;
/// assert_eq!(bashrs::unusual_commands(source).unwrap(), ["mkdir_p"]);
/// ```
///
/// # Errors
///
/// Returns `Err` if the input does not parse.
pub fn unusual_commands(input: &str) -> Result<Vec<String>> {
    Ok(ir::unusual_commands(&services::parser::parse(input)?))
}
