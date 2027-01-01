//! Pins `PosixEmitter::is_predicate_function` through `emit_test_expression`.
//!
//! A `CommandSubst` in test context whose program is a predicate is emitted as
//! the bare command (its exit status is the truth value). Any other program is
//! wrapped as `test -n "$(...)"`. Existing COV tests pin only one predicate name
//! and one non-predicate name, so each remaining arm is pinned here.

#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]

use super::posix::PosixEmitter;
use crate::ir::{Command, ShellValue};

// `[` is checked separately: escape_command_name quotes it, so its output is not the bare name.
const PREDICATES: [&str; 7] = [
    "rash_string_contains",
    "rash_string_starts_with",
    "rash_string_ends_with",
    "rash_fs_exists",
    "rash_fs_is_file",
    "rash_fs_is_dir",
    "test",
];

fn subst(program: &str) -> ShellValue {
    ShellValue::CommandSubst(Command {
        program: program.to_string(),
        args: vec![],
    })
}

#[test]
fn test_PREDICATE_001_each_predicate_name_emitted_bare() {
    let emitter = PosixEmitter::new();
    for name in PREDICATES {
        let out = emitter.emit_test_expression(&subst(name)).unwrap();
        assert_eq!(
            out, name,
            "predicate {name} must be emitted as a bare command"
        );
    }
}

#[test]
fn test_PREDICATE_005_bracket_is_not_wrapped() {
    let emitter = PosixEmitter::new();
    let out = emitter.emit_test_expression(&subst("[")).unwrap();
    assert!(out.contains('['), "got {out}");
    assert!(
        !out.starts_with("test -n"),
        "[ must be a bare predicate: {out}"
    );
}

#[test]
fn test_PREDICATE_002_non_predicate_names_wrapped_in_test_n() {
    let emitter = PosixEmitter::new();
    let out = emitter
        .emit_test_expression(&subst("compute_value"))
        .unwrap();
    assert_eq!(out, "test -n \"$(compute_value)\"");
    let out = emitter.emit_test_expression(&subst("load_config")).unwrap();
    assert_eq!(out, "test -n \"$(load_config)\"");
}

#[test]
fn test_PREDICATE_003_near_miss_names_are_not_predicates() {
    // One character or one suffix away from a predicate name must still be wrapped.
    let emitter = PosixEmitter::new();
    for name in [
        "rash_fs_is_directory",
        "rash_string_contain",
        "tests",
        "tes",
    ] {
        let out = emitter.emit_test_expression(&subst(name)).unwrap();
        assert_eq!(
            out,
            format!("test -n \"$({name})\""),
            "{name} is not a predicate"
        );
    }
}

#[test]
fn test_PREDICATE_004_predicate_with_args_is_not_wrapped() {
    let emitter = PosixEmitter::new();
    for name in ["rash_fs_is_dir", "test"] {
        let cmd = Command {
            program: name.to_string(),
            args: vec![ShellValue::String("/tmp".to_string())],
        };
        let out = emitter
            .emit_test_expression(&ShellValue::CommandSubst(cmd))
            .unwrap();
        assert!(out.starts_with(&format!("{name} ")), "got {out}");
        assert!(
            !out.contains("test -n"),
            "predicate {name} must not be wrapped: {out}"
        );
    }
}

#[test]
fn test_1387_the_trace_names_the_kind_of_a_value() {
    let status = Command {
        program: "true".to_string(),
        args: vec![],
    };
    for (value, choice) in [
        (ShellValue::Bool(true), "bool"),
        (ShellValue::CommandStatus(status), "cmd_status"),
    ] {
        let emitter = PosixEmitter::new_with_tracing();
        emitter.emit_shell_value(&value).unwrap();
        let trace = emitter.take_trace();
        assert!(trace.iter().any(|d| d.choice == choice), "{trace:?}");
    }
}
