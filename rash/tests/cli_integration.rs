#![allow(deprecated)]
#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
// Tests can use unwrap() for simplicity
// CLI Integration Tests for Rash v2.0.0
// Sprint 73 Phase 3: CLI Integration Tests
//
// Tests all CLI commands following EXTREME TDD methodology:
// - Uses assert_cmd (MANDATORY per CLAUDE.md)
// - Tests success cases, error cases, and edge cases
// - Validates all CLI commands and subcommands
// - End-to-end workflow testing
#![allow(non_snake_case)] // Test naming convention: test_<TASK_ID>_<feature>_<scenario>

use assert_cmd::Command;
use predicates::prelude::*;
use std::fs;
use std::io::Write;
use tempfile::{NamedTempFile, TempDir};

// ============================================================================
// Helper Functions
// ============================================================================

/// Create a bashrs command (MANDATORY pattern per CLAUDE.md)
#[allow(deprecated)]
fn bashrs_cmd() -> Command {
    assert_cmd::cargo_bin_cmd!("bashrs")
}

/// Create a temporary file carrying the extension the tool dispatches on.
///
/// The suffix is load-bearing: these helpers used to create extensionless temp
/// files, so `bashrs lint` could not tell Rust from shell and linted a `.rs`
/// fixture with SHELL rules — `let x = 42;` came back as SC1068 "don't put
/// spaces around the = in 'let' assignments".
fn create_temp_file_with_suffix(content: &str, suffix: &str) -> NamedTempFile {
    let mut file = tempfile::Builder::new()
        .suffix(suffix)
        .tempfile()
        .expect("Failed to create temp file");
    file.write_all(content.as_bytes())
        .expect("Failed to write to temp file");
    file
}

/// Create a temporary Rust file with given content
fn create_temp_rust_file(content: &str) -> NamedTempFile {
    create_temp_file_with_suffix(content, ".rs")
}

/// Create a temporary shell script with given content
fn create_temp_shell_file(content: &str) -> NamedTempFile {
    create_temp_file_with_suffix(content, ".sh")
}

/// Create a temporary Makefile with given content
fn create_temp_makefile(content: &str) -> NamedTempFile {
    create_temp_file_with_suffix(content, ".mk")
}

// ============================================================================
// Test: CLI_001 - Help and Version Commands
// ============================================================================

#[test]
fn test_CLI_001_help_flag() {
    bashrs_cmd()
        .arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains("bashrs"))
        .stdout(predicate::str::contains("Rust-to-Shell transpiler"));
}

#[test]
fn test_CLI_001_version_flag() {
    bashrs_cmd()
        .arg("--version")
        .assert()
        .success()
        .stdout(predicate::str::contains("bashrs"));
}

#[test]
fn test_CLI_001_help_subcommand() {
    bashrs_cmd()
        .arg("help")
        .assert()
        .success()
        .stdout(predicate::str::contains("bashrs"))
        .stdout(predicate::str::contains("Commands:"));
}

// ============================================================================
// Test: CLI_002 - Build Command (Rust → Shell Transpilation)
// ============================================================================

#[test]
fn test_CLI_002_build_basic() {
    let rust_code = r#"
fn main() {
    let message = "Hello, World!";
    println!(message);
}
"#;

    let input_file = create_temp_rust_file(rust_code);
    let output_dir = TempDir::new().expect("Failed to create temp dir");
    let output_file = output_dir.path().join("output.sh");

    bashrs_cmd()
        .arg("build")
        .arg(input_file.path())
        .arg("--output")
        .arg(&output_file)
        .assert()
        .success();

    // Verify output file was created
    assert!(output_file.exists(), "Output file should exist");

    // Verify output contains sh shebang
    let output_content = fs::read_to_string(&output_file).expect("Failed to read output");
    assert!(
        output_content.contains("#!/bin/sh") || output_content.contains("#!/bin/dash"),
        "Output should have POSIX shebang"
    );
}

#[test]
fn test_CLI_002_build_invalid_rust() {
    let invalid_rust = r#"
fn main() {
    let x = 10 +;  // Syntax error
}
"#;

    let input_file = create_temp_rust_file(invalid_rust);

    bashrs_cmd()
        .arg("build")
        .arg(input_file.path())
        .assert()
        .failure()
        .stderr(predicate::str::contains("error").or(predicate::str::contains("Error")));
}

#[test]
fn test_CLI_002_build_nonexistent_file() {
    bashrs_cmd()
        .arg("build")
        .arg("nonexistent_file.rs")
        .assert()
        .failure()
        .stderr(predicate::str::contains("No such file"));
}

#[test]
fn test_CLI_002_build_with_emit_proof() {
    let rust_code = r#"
fn main() {
    let x = 42;
}
"#;

    let input_file = create_temp_rust_file(rust_code);
    let output_dir = TempDir::new().expect("Failed to create temp dir");
    let output_file = output_dir.path().join("output.sh");

    bashrs_cmd()
        .arg("build")
        .arg(input_file.path())
        .arg("--output")
        .arg(&output_file)
        .arg("--emit-proof")
        .assert()
        .success();
}

// ============================================================================
// Test: CLI_003 - Check Command
// ============================================================================

#[test]
fn test_CLI_003_check_valid_rust() {
    let rust_code = r#"
fn main() {
    let x = 42;
    println!(x);
}
"#;

    let input_file = create_temp_rust_file(rust_code);

    bashrs_cmd()
        .arg("check")
        .arg(input_file.path())
        .assert()
        .success();
}

#[test]
fn test_CLI_003_check_invalid_rust() {
    let invalid_rust = r#"
fn main() {
    unsafe { let ptr = std::ptr::null::<i32>(); }
}
"#;

    let input_file = create_temp_rust_file(invalid_rust);

    bashrs_cmd()
        .arg("check")
        .arg(input_file.path())
        .assert()
        .failure();
}

#[test]
fn test_CLI_003_check_nonexistent_file() {
    bashrs_cmd()
        .arg("check")
        .arg("nonexistent.rs")
        .assert()
        .failure()
        .stderr(predicate::str::contains("No such file"));
}

// ============================================================================
// Test: CLI_004 - Init Command
// ============================================================================

#[test]
fn test_CLI_004_init_new_project() {
    let temp_dir = TempDir::new().expect("Failed to create temp dir");

    bashrs_cmd()
        .arg("init")
        .arg(temp_dir.path())
        .arg("--name")
        .arg("test_project")
        .assert()
        .success();

    // Verify project structure was created
    // Note: Exact files depend on init implementation
}

#[test]
fn test_CLI_004_init_current_directory() {
    let temp_dir = TempDir::new().expect("Failed to create temp dir");

    // `init` requires an explicit PATH — its own help says so: "(required —
    // prevents accidental CWD mutation)". Asserting that a bare `init`
    // succeeds asserted the absence of that safety property.
    bashrs_cmd()
        .current_dir(temp_dir.path())
        .arg("init")
        .assert()
        .failure();

    bashrs_cmd()
        .current_dir(temp_dir.path())
        .arg("init")
        .arg("proj")
        .assert()
        .success();
}

// ============================================================================
// Test: CLI_005 - Verify Command
// ============================================================================

#[test]
fn test_CLI_005_verify_matching_files() {
    let rust_code = r#"
fn main() {
    println!("Hello");
}
"#;

    let rust_file = create_temp_rust_file(rust_code);
    let shell_file = create_temp_shell_file("");

    // `verify` compares the source against what the transpiler emits, so the
    // shell side has to BE that emission. Hand-writing it and hoping for a
    // match is why this carried a "may fail depending on the implementation"
    // note; transpile-then-verify is the property actually worth asserting.
    bashrs_cmd()
        .arg("build")
        .arg(rust_file.path())
        .arg("-o")
        .arg(shell_file.path())
        .assert()
        .success();

    bashrs_cmd()
        .arg("verify")
        .arg(rust_file.path())
        .arg(shell_file.path())
        .assert()
        .success();
}

#[test]
fn test_CLI_005_verify_nonexistent_rust() {
    let shell_script = "#!/bin/sh\necho hello\n";
    let shell_file = create_temp_shell_file(shell_script);

    bashrs_cmd()
        .arg("verify")
        .arg("nonexistent.rs")
        .arg(shell_file.path())
        .assert()
        .failure();
}

// ============================================================================
// Test: CLI_006 - Inspect Command
// ============================================================================

#[test]
fn test_CLI_006_inspect_ast_json() {
    // The real TinyAst schema is an externally-tagged enum; `{"type":"Program"}`
    // was never a shape this tool accepted.
    let ast_json =
        r#"{"Sequence":{"commands":[{"ExecuteCommand":{"command_name":"echo","args":["hi"]}}]}}"#;

    bashrs_cmd()
        .arg("inspect")
        .arg(ast_json)
        .arg("--format")
        .arg("json")
        .assert()
        .success();
}

#[test]
fn test_CLI_006_inspect_markdown_output() {
    // The real TinyAst schema is an externally-tagged enum; `{"type":"Program"}`
    // was never a shape this tool accepted.
    let ast_json =
        r#"{"Sequence":{"commands":[{"ExecuteCommand":{"command_name":"echo","args":["hi"]}}]}}"#;

    bashrs_cmd()
        .arg("inspect")
        .arg(ast_json)
        .arg("--format")
        .arg("markdown")
        .assert()
        .success();
}

#[test]
fn test_CLI_006_inspect_with_detailed_traces() {
    // The real TinyAst schema is an externally-tagged enum; `{"type":"Program"}`
    // was never a shape this tool accepted.
    let ast_json =
        r#"{"Sequence":{"commands":[{"ExecuteCommand":{"command_name":"echo","args":["hi"]}}]}}"#;

    bashrs_cmd()
        .arg("inspect")
        .arg(ast_json)
        .arg("--detailed")
        .assert()
        .success();
}

// ============================================================================
// Test: CLI_007 - Compile Command
// ============================================================================

#[test]
fn test_CLI_007_compile_to_binary() {
    let rust_code = r#"
fn main() {
    println!("Hello");
}
"#;

    let input_file = create_temp_rust_file(rust_code);
    let output_dir = TempDir::new().expect("Failed to create temp dir");
    let output_file = output_dir.path().join("binary");

    bashrs_cmd()
        .arg("compile")
        .arg(input_file.path())
        .arg("--output")
        .arg(&output_file)
        .assert()
        .success();
}

include!("fragments/cli_integration_tests_CLI_2.rs");

// ============================================================================
// #1423: commands that reported a result that they did not have
// ============================================================================

/// The compiled script piped the program into another shell, which got no arguments and no input
#[test]
fn test_1423_a_compiled_script_gets_arguments_input_and_status() {
    let source = create_temp_rust_file(
        "fn main() {\n    let name = std::env::args().nth(1).unwrap_or(\"nobody\");\n    \
         println!(\"got {}\", name);\n    exec(\"cat\");\n    exec(\"exit 7\");\n}\n",
    );
    let folder = TempDir::new().unwrap();
    let script = folder.path().join("it's a script");
    let mut bashrs = bashrs_cmd();
    bashrs
        .arg("compile")
        .arg(source.path())
        .arg("-o")
        .arg(&script);
    bashrs.assert().success();
    let mut sh = Command::new("sh");
    let sh = sh
        .arg(&script)
        .args(["a  b", "c"])
        .write_stdin("the input\n");
    sh.assert().code(7).stdout("got a  b\nthe input\n");
}

/// The image that it wrote never ran the script
#[test]
fn test_1423_compile_refuses_a_container() {
    let source = create_temp_rust_file("fn main() {}\n");
    let folder = TempDir::new().unwrap();
    let image = folder.path().join("image.tar");
    let mut bashrs = bashrs_cmd();
    bashrs
        .arg("compile")
        .arg(source.path())
        .arg("-o")
        .arg(&image);
    let assert = bashrs.arg("--container").assert().failure();
    assert.stderr(predicate::str::contains("`--container` is not implemented"));
    assert!(!image.exists());
}

#[test]
fn test_1423_mutate_names_options_without_effect() {
    let script = create_temp_shell_file("#!/bin/sh\ntrue && echo ok\n");
    let config = create_temp_shell_file("");
    let mutate = |args: &[&str]| {
        let mut bashrs = bashrs_cmd();
        bashrs.arg("mutate").arg(script.path()).args(args).assert()
    };
    let missing = mutate(&["--config", "/nonexistent/mutate.toml"]).failure();
    missing.stderr(predicate::str::contains("cannot read --config"));
    let path = config.path().to_str().unwrap();
    let ignored = mutate(&["--config", path, "--show-survivors", "--format", "json"]).success();
    ignored
        .stderr(predicate::str::contains("`--config` has no effect"))
        .stderr(predicate::str::contains("`--show-survivors` has no effect"));
    let listed = mutate(&["--show-survivors"]).success();
    listed
        .stdout(predicate::str::contains("Line 2: Swap AND/OR"))
        .stderr(predicate::str::contains("has no effect").not());
}

// ============================================================================
// Test: #1423 - a command does not report what it did not do
// ============================================================================

/// Runs bashrs in `dir`, and returns its exit status, stdout and stderr.
fn run_1423(dir: &TempDir, args: &[&str]) -> (i32, String, String) {
    let output = bashrs_cmd()
        .current_dir(dir.path())
        .args(args)
        .output()
        .unwrap();
    (
        output.status.code().unwrap(),
        String::from_utf8(output.stdout).unwrap(),
        String::from_utf8(output.stderr).unwrap(),
    )
}

fn folder_1423(files: &[(&str, &str)]) -> TempDir {
    let dir = TempDir::new().unwrap();
    for (name, text) in files {
        fs::write(dir.path().join(name), text).unwrap();
    }
    dir
}

#[test]
fn test_1423_full_validate_strict_fails_on_a_warning_in_every_format() {
    let dir = folder_1423(&[(
        "Dockerfile",
        "FROM ubuntu:22.04\nRUN apt-get install -y curl\n",
    )]);
    for format in ["human", "json", "markdown"] {
        let args = [
            "dockerfile",
            "full-validate",
            "Dockerfile",
            "--format",
            format,
        ];
        let (status, out, _) = run_1423(&dir, &args);
        assert_eq!(status, 0, "{out}");
        assert!(!out.contains("All checks passed"), "{out}");

        let (status, out, _) = run_1423(&dir, &[&args[..], &["--strict"]].concat());
        assert_ne!(status, 0, "{format}: {out}");
        let verdict = ["Validation failed", "\"passed\": false", "**FAILED**"];
        assert!(verdict.iter().any(|text| out.contains(text)), "{out}");
    }
    let args = [
        "dockerfile",
        "full-validate",
        "Dockerfile",
        "--profile",
        "coursera",
    ];
    let (_, out, _) = run_1423(&dir, &args);
    assert!(!out.contains("Ready for Coursera"), "{out}");
}

#[test]
fn test_1423_dockerfile_purify_with_output_keeps_the_input() {
    let text = "FROM ubuntu\nRUN apt-get install -y curl\n";
    let dir = folder_1423(&[("Dockerfile", text)]);
    let args = [
        "dockerfile",
        "purify",
        "Dockerfile",
        "--fix",
        "--no-backup",
        "-o",
        "out",
    ];
    assert_eq!(run_1423(&dir, &args).0, 0);
    assert_eq!(
        fs::read_to_string(dir.path().join("Dockerfile")).unwrap(),
        text
    );
    assert_ne!(fs::read_to_string(dir.path().join("out")).unwrap(), text);
}

#[test]
fn test_1423_a_filter_with_an_unknown_rule_is_refused() {
    let dir = folder_1423(&[
        ("Dockerfile", "FROM ubuntu\n"),
        ("Makefile", "all:\n\tmkdir x\n"),
    ]);
    for (command, file, known) in [
        ("dockerfile", "Dockerfile", "DOCKER002"),
        ("make", "Makefile", "MAKE002"),
    ] {
        let (status, out, _) = run_1423(&dir, &[command, "lint", file, "--rules", known]);
        assert!(out.contains(known), "{status} {out}");
        let rules = format!("{known},NOPE");
        let (status, out, err) = run_1423(&dir, &[command, "lint", file, "--rules", &rules]);
        assert_ne!(status, 0);
        assert!(!out.contains("No "), "{out}");
        assert!(err.contains("does not run: NOPE"), "{err}");
        // A filter without a name hides nothing (#758).
        let (all, findings, _) = run_1423(&dir, &[command, "lint", file]);
        assert!(findings.contains(known), "{findings}");
        for none in ["", " , "] {
            let (status, out, _) = run_1423(&dir, &[command, "lint", file, "--rules", none]);
            assert_eq!((status, &out), (all, &findings));
        }
    }
}

#[test]
fn test_1423_gate_names_what_it_did_not_check() {
    let gates = |tier1: &str| {
        format!("[gates]\n[gates.satd]\nenabled = true\npatterns = [\"TODO\"]\n[tiers]\ntier1_gates = [{tier1}]\n")
    };
    let dir = folder_1423(&[(".pmat-gates.toml", &gates("\"satd\", \"coverage\""))]);
    let (status, _, err) = run_1423(&dir, &["gate"]);
    assert_eq!(status, 0, "{err}");
    assert!(err.contains("Not checked: satd, coverage"), "{err}");
    assert!(!err.contains("PASS") && !err.contains("Passed"), "{err}");

    let dir = folder_1423(&[(".pmat-gates.toml", &gates("\"tets\""))]);
    let (status, _, err) = run_1423(&dir, &["gate"]);
    assert_ne!(status, 0, "{err}");
    assert!(err.contains("a gate that does not exist: tets"), "{err}");
}

/// `pmat` exits with 0 for a function over the limit, unless it is told to fail
#[test]
#[cfg(unix)]
fn test_1423_the_complexity_gate_can_fail() {
    use std::os::unix::fs::PermissionsExt;
    let gates = "[gates]\ncheck_complexity = true\nmax_complexity = 7\n[tiers]\ntier1_gates = [\"complexity\"]\n";
    let pmat = "#!/bin/sh\n[ \"$*\" = \"$EXPECTED\" ] && exit 1\nexit 0\n";
    let dir = folder_1423(&[(".pmat-gates.toml", gates), ("pmat", pmat)]);
    let program = dir.path().join("pmat");
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!(
        "{}:{}",
        dir.path().display(),
        std::env::var("PATH").unwrap()
    );
    let expected = "analyze complexity --fail-on-violation --max-cyclomatic 7";
    let gate = |expected: &str| {
        let mut bashrs = bashrs_cmd();
        let bashrs = bashrs.current_dir(dir.path()).env("PATH", &path);
        bashrs.env("EXPECTED", expected).arg("gate").assert()
    };
    gate(expected)
        .code(1)
        .stderr(predicate::str::contains("Failed: complexity"));
    gate("")
        .success()
        .stderr(predicate::str::contains("Passed"));
}

#[test]
fn test_1423_playbook_and_simulate_say_what_they_did() {
    let dir = folder_1423(&[
        ("p.yaml", "version: [[[ {{{\n"),
        ("s.sh", "#!/bin/sh\ncurl x\n"),
    ]);
    for format in ["human", "json", "junit"] {
        let (_, out, _) = run_1423(
            &dir,
            &["playbook", "p.yaml", "--verbose", "--format", format],
        );
        assert!(
            !out.contains("validated") && !out.contains("validation"),
            "{out}"
        );
    }
    let args = ["simulate", "s.sh", "--mock-externals", "--seed", "7"];
    let (_, out, err) = run_1423(&dir, &args);
    assert!(!out.contains("MOCKED"), "{out}");
    assert!(err.contains("`--mock-externals` has no effect"), "{err}");
    assert!(err.contains("`--seed` has no effect"), "{err}");
}

#[test]
#[cfg(unix)]
fn test_1423_reports_are_valid_for_every_file_name() {
    let name = "a\"b<c>&d.sh";
    let dir = folder_1423(&[(name, "#!/bin/sh\nx=$RANDOM\nfoo() {\n  echo hi\n}\n")]);
    for args in [
        &["simulate", name, "--format", "json"][..],
        &["comply", "check", "--format", "json"],
    ] {
        let (_, out, _) = run_1423(&dir, args);
        let json: serde_json::Value =
            serde_json::from_str(&out).unwrap_or_else(|e| panic!("{e}: {out}"));
        assert!(json.to_string().contains(r#"a\"b<c>&d.sh"#), "{json}");
    }
    let (_, out, _) = run_1423(&dir, &["coverage", name, "--format", "html"]);
    assert!(out.contains("a&quot;b&lt;c&gt;&amp;d.sh"), "{out}");
    assert!(!out.contains("b<c>"), "{out}");
}

#[test]
fn test_1423_a_file_that_does_not_exist_is_an_error() {
    let dir = folder_1423(&[("s.sh", "#!/bin/sh\necho hi\n")]);
    for args in [
        &["lint", "s.sh", "--ignore-file", "nope"][..],
        &["classify", "s.sh", "--model", "nope"],
        &["classify", "s.sh", "--probe", "nope", "--model", "."],
        &["classify", "s.sh", "--mlp-probe", "nope", "--model", "."],
    ] {
        let (status, _, err) = run_1423(&dir, args);
        assert_ne!(status, 0, "{args:?}: {err}");
        assert!(err.contains("nope"), "{args:?}: {err}");
    }
}

#[test]
fn test_1423_options_without_effect_print_a_warning() {
    let dir = folder_1423(&[
        ("s.sh", "#!/bin/sh\necho hi\n"),
        ("m.rs", "fn main() {\n    println!(\"hi\");\n}\n"),
        ("Makefile", "all:\n\techo hi\n"),
    ]);
    for (args, option) in [
        (
            &["score", "s.sh", "--runtime"][..],
            "--runtime` without `--dockerfile",
        ),
        (
            &["score", "s.sh", "--profile", "coursera"],
            "--profile` without `--dockerfile",
        ),
        (
            &["purify", "s.sh", "--property-tests"],
            "--property-tests` without `--with-tests",
        ),
        (
            &["make", "purify", "Makefile", "--property-tests"],
            "--property-tests` without `--with-tests",
        ),
        (
            &["classify", "s.sh", "--model", "."],
            "--model has no effect without",
        ),
        (
            &["--target", "dash", "build", "m.rs", "-o", "m.sh"],
            "`--target` has no effect",
        ),
        (
            &["--verify", "none", "build", "m.rs", "-o", "m.sh"],
            "`--verify` has no effect",
        ),
        (
            &["--strict", "build", "m.rs", "-o", "m.sh"],
            "`bashrs --strict <COMMAND>` has no effect",
        ),
    ] {
        let (status, _, err) = run_1423(&dir, args);
        assert_eq!(status, 0, "{args:?}: {err}");
        assert!(err.contains(option), "{args:?}: {err}");
    }
    let (_, _, err) = run_1423(&dir, &["build", "m.rs", "-o", "m.sh", "--emit-proof"]);
    assert!(!err.contains("has no effect"), "{err}");
    let record = fs::read_to_string(dir.path().join("m.proof")).unwrap();
    let record: serde_json::Value = serde_json::from_str(&record).unwrap();
    assert_eq!(record["properties"], serde_json::json!([]));
}

#[test]
#[cfg(unix)]
fn test_1423_the_project_of_init_can_be_built_and_run() {
    let dir = TempDir::new().unwrap();
    assert_eq!(run_1423(&dir, &["init", "demo"]).0, 0);
    assert!(!dir.path().join("demo/.rash.toml").exists());
    let build = ["build", "demo/src/main.rs", "-o", "install.sh"];
    let (status, _, err) = run_1423(&dir, &build);
    assert_eq!(status, 0, "{err}");

    // The script installs the program `demo` of the folder where it runs
    let folder = folder_1423(&[("demo", "the program")]);
    let install = || {
        let mut sh = Command::new("sh");
        sh.current_dir(folder.path())
            .env("PREFIX", folder.path().join("target"))
            .arg(dir.path().join("install.sh"))
            .assert()
    };
    install()
        .success()
        .stdout(predicate::str::contains("Installed"));
    let installed = folder.path().join("target/bin/demo");
    assert_eq!(fs::read_to_string(installed).unwrap(), "the program");

    fs::remove_file(folder.path().join("demo")).unwrap();
    let missing = install().code(1);
    missing.stderr(predicate::str::contains("There is no demo in this folder"));
}

#[test]
fn test_1423_repl_says_what_the_next_command_does_not_see() {
    let dir = folder_1423(&[("f.sh", "greet() {\n  echo hi\n}\n")]);
    let output = bashrs_cmd()
        .current_dir(dir.path())
        .env("HOME", dir.path())
        .arg("repl")
        .write_stdin(":source f.sh\ncd /\necho hi\nquit\n")
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&output.stdout);
    assert!(out.contains("a command cannot call them"), "{out}");
    assert_eq!(
        out.matches("The next command does not see it").count(),
        1,
        "{out}"
    );
}
