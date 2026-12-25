#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
#![allow(non_snake_case)]
//! Makefile Transpilation Integration Tests
//!
//! Tests the Rust DSL -> Makefile transpilation pipeline.
//! Uses assert_cmd for CLI testing (MANDATORY per CLAUDE.md).

use assert_cmd::Command;
use std::io::Write;
use tempfile::NamedTempFile;

/// Create a bashrs command (MANDATORY pattern per CLAUDE.md)
#[allow(deprecated)]
fn bashrs_cmd() -> Command {
    assert_cmd::cargo_bin_cmd!("bashrs")
}

/// Create a temporary Rust file with given content
fn create_temp_rust_file(content: &str) -> NamedTempFile {
    let mut file = NamedTempFile::new().expect("Failed to create temp file");
    file.write_all(content.as_bytes())
        .expect("Failed to write to temp file");
    file
}

#[test]
fn test_MAKE_BUILD_001_basic_generation() {
    // Test that transpile_makefile produces valid output with variables
    let rust_code = r#"
        fn main() {
            let cc = "gcc";
            let cflags = "-O2 -Wall";
        }
    "#;

    let result = bashrs::transpile_makefile(rust_code, &bashrs::Config::default()).unwrap();
    assert!(
        result.contains("CC := gcc"),
        "Expected 'CC := gcc' in generated Makefile: {}",
        result
    );
    assert!(
        result.contains("CFLAGS := -O2 -Wall"),
        "Expected 'CFLAGS := -O2 -Wall' in generated Makefile"
    );
}

#[test]
fn test_MAKE_BUILD_002_variables_uppercase() {
    // Variable names should be uppercased
    let rust_code = r#"
        fn main() {
            let my_var = "value";
        }
    "#;

    let result = bashrs::transpile_makefile(rust_code, &bashrs::Config::default()).unwrap();
    assert!(
        result.contains("MY_VAR :="),
        "Variable names should be uppercased: {}",
        result
    );
}

#[test]
fn test_MAKE_BUILD_003_cli_make_build() {
    // Test CLI: bashrs make build <file.rs> -o Makefile
    let rust_code = r#"
        fn main() {
            let cc = "gcc";
        }
    "#;

    let input_file = create_temp_rust_file(rust_code);
    let output_file = NamedTempFile::new().unwrap();

    bashrs_cmd()
        .arg("make")
        .arg("build")
        .arg(input_file.path())
        .arg("-o")
        .arg(output_file.path())
        .assert()
        .success();

    // Verify output file contains a Makefile
    let output = std::fs::read_to_string(output_file.path()).unwrap();
    assert!(
        output.contains("CC := gcc"),
        "CLI should produce valid Makefile: {}",
        output
    );
}

#[test]
fn test_MAKE_BUILD_004_determinism() {
    let rust_code = r#"
        fn main() {
            let cc = "gcc";
            let cflags = "-O2";
        }
    "#;

    let config = bashrs::Config::default();
    let result1 = bashrs::transpile_makefile(rust_code, &config).unwrap();
    let result2 = bashrs::transpile_makefile(rust_code, &config).unwrap();
    assert_eq!(
        result1, result2,
        "Makefile transpilation must be deterministic"
    );
}

/// #1423: `make build` dropped what it could not turn into a Makefile, and reported a success
#[test]
fn test_1423_make_build_refuses_what_it_would_leave_out() {
    for (body, part) in [
        (r#"let x = "hi"; echo(x);"#, "the call of `echo`"),
        ("", "an empty `main`"),
        (r#"for i in 0..3 { target("a", &[], &["b"]); }"#, "`for`"),
        (r#"if true { exec("a := 1"); }"#, "`if`"),
        (r#"let n = 3; println!("N := {}", n);"#, "the value of `n`"),
        (
            r#"println!("a:"); target("b", &[], &["c"]);"#,
            "the call of `target`",
        ),
        (
            r#"target("a", &[], &["b"], "c");"#,
            "the fourth argument of `target`",
        ),
        (
            r#"exec("a := 1", "b := 2");"#,
            "the second argument of `exec`",
        ),
    ] {
        let source = create_temp_rust_file(&format!("fn main() {{ {body} }}\n"));
        let folder = tempfile::tempdir().unwrap();
        let makefile = folder.path().join("Makefile");
        let mut bashrs = bashrs_cmd();
        let bashrs = bashrs.args(["make", "build"]).arg(source.path()).arg("-o");
        let assert = bashrs.arg(&makefile).assert().failure();
        let error = String::from_utf8_lossy(&assert.get_output().stderr).to_string();
        assert!(error.contains(part), "{body}: {error}");
        assert!(!makefile.exists(), "{body}");
    }
}
