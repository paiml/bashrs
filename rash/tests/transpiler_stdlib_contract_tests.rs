#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
#![allow(non_snake_case)]
//! Provable Contract Tests: transpiler-stdlib-v1.yaml
//!
//! Each test attempts to FALSIFY one stdlib claim by transpiling a small program
//! and reading the emitted shell. GH-293 (array_join, array_len) is covered by
//! `ir::pmat255_gh293_tests`, which also runs the script under dash.
//!
//! Reference: GH-148 (rash transpiler missing stdlib for real-world shell scripts)

use bashrs::stdlib::is_stdlib_function;

/// The shell `transpile` emits for the body of `fn main()`.
fn emit(body: &str) -> String {
    let source = format!("fn main() {{ {body} }}");
    bashrs::transpile(&source, &bashrs::Config::default())
        .unwrap_or_else(|e| panic!("transpile failed for {body:?}: {e}"))
}

#[test]
fn falsify_STDLIB_001_capture_whoami_is_a_command_substitution() {
    let out = emit(r#"let user = capture("whoami");"#);
    assert!(out.contains(r#"user="$(whoami)""#), "{out}");
}

#[test]
fn falsify_STDLIB_002_exit_zero_is_a_standalone_statement() {
    let out = emit("exit(0);");
    assert!(out.lines().any(|l| l.trim() == "exit 0"), "{out}");
}

#[test]
fn falsify_STDLIB_003_sleep_is_a_standalone_statement() {
    let out = emit("sleep(5);");
    assert!(out.lines().any(|l| l.trim() == "sleep 5"), "{out}");
}

#[test]
fn falsify_STDLIB_004_capture_splits_program_from_arguments() {
    let out = emit(r#"let d = capture("date +%Y");"#);
    assert!(out.contains("$(date "), "{out}");
    assert!(
        !out.contains("'date'"),
        "the program must not be quoted: {out}"
    );
    assert!(
        !out.contains("'date +%Y'"),
        "the program and its arguments are two words: {out}"
    );
}

#[test]
fn falsify_STDLIB_005_capture_exit_and_sleep_are_stdlib_functions() {
    for name in ["capture", "exit", "sleep"] {
        assert!(is_stdlib_function(name), "{name} must be a stdlib function");
    }
    assert!(!is_stdlib_function("no_such_stdlib_function"));
}

#[test]
fn falsify_STDLIB_006_exit_one_is_nonzero() {
    let out = emit("exit(1);");
    assert!(out.lines().any(|l| l.trim() == "exit 1"), "{out}");
}

#[test]
fn falsify_STDLIB_007_glob_in_a_for_loop_is_an_unquoted_pattern() {
    let out = emit(r#"for f in glob("*.txt") { println!("{}", f); }"#);
    assert!(out.contains("for f in *.txt"), "{out}");
    assert!(
        !out.contains("'*.txt'") && !out.contains("\"*.txt\""),
        "{out}"
    );
}

#[test]
fn falsify_STDLIB_008_glob_keeps_its_directory_prefix_unquoted() {
    let out = emit(r#"for f in glob("/etc/*.conf") { println!("{}", f); }"#);
    assert!(out.contains("for f in /etc/*.conf"), "{out}");
    assert!(
        !out.contains("'/etc/*.conf'") && !out.contains("\"/etc/*.conf\""),
        "{out}"
    );
}

#[test]
fn falsify_STDLIB_009_glob_is_a_stdlib_function() {
    assert!(is_stdlib_function("glob"));
}

#[test]
fn falsify_STDLIB_010_mkdir_is_idempotent() {
    let out = emit(r#"mkdir("/tmp/mydir");"#);
    // the emitter may quote the flag (`mkdir '-p' path`); both spellings are the same argv
    let line = out
        .lines()
        .find(|l| l.trim_start().starts_with("mkdir "))
        .expect("a mkdir line");
    assert!(line.contains("-p"), "{out}");
    assert!(line.contains("/tmp/mydir"), "{out}");
}

#[test]
fn falsify_STDLIB_011_mv_keeps_both_paths() {
    let out = emit(r#"mv("/tmp/a", "/tmp/b");"#);
    let line = out
        .lines()
        .find(|l| l.trim_start().starts_with("mv "))
        .expect("an mv line");
    assert!(line.contains("/tmp/a") && line.contains("/tmp/b"), "{out}");
}

#[test]
fn falsify_STDLIB_012_chmod_keeps_mode_and_path() {
    let out = emit(r#"chmod("755", "/tmp/script.sh");"#);
    assert!(out.contains("chmod 755 /tmp/script.sh"), "{out}");
}

#[test]
fn falsify_STDLIB_013_string_starts_with_is_a_case_prefix_check() {
    let out = emit(r#"if string_starts_with("hello", "he") { println!("yes"); }"#);
    assert!(out.contains("rash_string_starts_with()"), "{out}");
    assert!(out.contains(r#""$prefix"*) return 0"#), "{out}");
}

#[test]
fn falsify_STDLIB_014_string_ends_with_is_a_case_suffix_check() {
    let out = emit(r#"if string_ends_with("hello", "lo") { println!("yes"); }"#);
    assert!(out.contains("rash_string_ends_with()"), "{out}");
    assert!(out.contains(r#"*"$suffix") return 0"#), "{out}");
}

#[test]
fn falsify_STDLIB_015_only_the_used_string_function_is_emitted() {
    let out = emit(r#"if string_starts_with("hello", "he") { println!("yes"); }"#);
    assert!(out.contains("rash_string_starts_with()"), "{out}");
    assert!(!out.contains("rash_string_ends_with"), "{out}");
}

#[test]
fn falsify_STDLIB_016_capture_with_a_pipe_keeps_the_pipeline() {
    let out = emit(r#"let n = capture("ls /tmp | wc -l");"#);
    assert!(out.contains("sh"), "{out}");
    assert!(
        out.contains("ls /tmp | wc -l"),
        "the pipe must stay a pipe: {out}"
    );
}

#[test]
fn falsify_STDLIB_017_capture_without_a_pipe_has_no_sh_wrapper() {
    let out = emit(r#"let u = capture("whoami");"#);
    assert!(out.contains("$(whoami)"), "{out}");
    assert!(!out.contains("sh -c"), "{out}");
}

#[test]
fn falsify_STDLIB_018_capture_with_and_and_uses_an_sh_wrapper() {
    let out = emit(r#"let r = capture("true && echo ok");"#);
    assert!(out.contains("sh -c") || out.contains("sh '-c'"), "{out}");
    assert!(out.contains("&&"), "{out}");
}

/// F-STDLIB-021: a method call that has no lowering is refused with an error
/// that names the method; it never becomes a silent no-op.
///
/// The other half of PO-002, pinned so a change is visible: a call to an unknown
/// plain function (`no_such_stdlib_fn("x")`) is not refused; it is emitted as an
/// external command call, `$(no_such_stdlib_fn x)`, by design (bashrs#1260; see
/// `test_1260_unknown_plain_function_is_emitted_as_external_command`).
#[test]
fn falsify_STDLIB_021_unlowerable_method_is_refused_by_name() {
    for method in ["exec", "frobnicate"] {
        let source =
            format!("fn main() {{ let m = \"echo hi\"; m.{method}(); println!(\"{{}}\", m); }}");
        let err = bashrs::transpile(&source, &bashrs::Config::default())
            .expect_err("a method with no lowering must not transpile");
        assert!(
            err.to_string().contains(method),
            "the error must name the method {method}, got: {err}"
        );
    }
    // Control: the same program without the method call transpiles.
    assert!(bashrs::transpile(
        r#"fn main() { let m = "echo hi"; println!("{}", m); }"#,
        &bashrs::Config::default()
    )
    .is_ok());
    // Pinned boundary: an unknown plain function is passed through as a command.
    assert!(!is_stdlib_function("no_such_stdlib_fn"));
    let out = emit(r#"let r = no_such_stdlib_fn("x"); println!("{}", r);"#);
    assert!(out.contains("no_such_stdlib_fn x"), "{out}");
}

/// bashrs#1260: a call to a plain function that is neither a stdlib function
/// nor defined in the input is emitted as an external command call, by design.
/// The IR converter does not tell it apart from a user-defined function, and the
/// repo relies on the shape: tests call `echo(..)`, `curl(..)`, `wget(..)`,
/// `whoami()` and `date()`, and `calling_an_external_command_still_runs`
/// (stdlib_roundtrip_tests.rs) says so. Measured by making the lowering refuse
/// it: 57 of 16909 `--lib` tests and 40 of 18814 corpus entries stopped
/// transpiling (the corpus ones call `String::from`, `std::process::exit` and
/// the like, which are not commands either; emitting those is not by design, it
/// is the open defect bashrs#1294, and this test does not pin it as correct).
///
/// Pins both positions: a statement is a bare command, a `let` is `$(cmd args)`.
#[test]
fn test_1260_unknown_plain_function_is_emitted_as_external_command() {
    assert!(!is_stdlib_function("frobnicate"));

    let stmt = emit("frobnicate(1);");
    assert!(stmt.lines().any(|l| l.trim() == "frobnicate 1"), "{stmt}");
    assert!(!stmt.contains("$(frobnicate"), "{stmt}");

    let bound = emit(r#"let x = frobnicate(1); println!("{}", x);"#);
    assert!(
        bound.lines().any(|l| l.trim() == r#"x="$(frobnicate 1)""#),
        "{bound}"
    );
}
