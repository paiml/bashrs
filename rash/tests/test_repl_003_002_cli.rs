#![allow(deprecated)]
#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
// Tests can use unwrap() for simplicity
// REPL CLI Integration Tests
//
// Task: REPL-003-002 - Basic REPL loop CLI integration
// Test Approach: EXTREME TDD - GREEN phase (assert_cmd integration tests)
//
// Quality targets:
// - Integration tests: CLI interaction with assert_cmd
// - Test REPL startup and banner
// - Test CLI argument parsing
#![allow(non_snake_case)] // Test naming convention: test_<TASK_ID>_<feature>_<scenario>

use assert_cmd::Command;
use predicates::prelude::*;

#[allow(deprecated)]
fn bashrs_cmd() -> Command {
    assert_cmd::cargo_bin_cmd!("bashrs")
}

/// Test: REPL-003-002-CLI-001 - REPL help message
#[test]
fn test_REPL_003_002_cli_help() {
    // ACT & ASSERT: bashrs repl --help should show REPL documentation
    bashrs_cmd()
        .arg("repl")
        .arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains("Interactive REPL"));
}

/// #1417: the REPL has no option, so it warns about none
#[test]
fn test_1417_the_repl_starts_without_a_warning() {
    let mut repl = bashrs_cmd();
    let success = repl.arg("repl").write_stdin("quit\n").assert().success();
    success.stderr(predicate::str::contains("no effect").not());
}

// NOTE: Full interactive REPL testing
//
// The tests above verify CLI argument parsing works correctly.
// Testing interactive REPL behavior (commands, quit, help, etc.) requires:
//
// 1. **PTY Testing** (recommended for v1.1):
//    - Use `rexpect` crate or similar
//    - Create pseudoterminal
//    - Send commands, verify output
//    - Example:
//      ```rust
//      use rexpect::spawn;
//      let mut repl = spawn("bashrs repl", Some(5000)).unwrap();
//      repl.exp_string("bashrs>").unwrap();
//      repl.send_line("help").unwrap();
//      repl.exp_string("bashrs REPL Commands").unwrap();
//      repl.send_line("quit").unwrap();
//      ```
//
// 2. **Programmatic Testing** (alternative):
//    - Extract REPL core logic to testable function
//    - Create mock stdin/stdout
//    - Test logic without actual terminal
//
// 3. **E2E Testing** (comprehensive):
//    - Use expect-style testing
//    - Test real terminal interactions
//    - Verify across different terminal emulators
//
// Current status: CLI argument parsing tested
// Next step (v1.1): Add PTY-based interactive tests
