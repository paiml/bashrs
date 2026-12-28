//! #1387: a command as a condition is judged by its exit status, a function of the program comes
//! before a builtin with its name, and the CLI names each command that nobody declares.
//!
//! Contract: `.pmat-work/1387/contract.json`.
#![allow(clippy::unwrap_used, clippy::expect_used, deprecated)]

use assert_cmd::Command;
use predicates::prelude::*;

/// Builds `source`, runs the script under dash in an empty directory, and gives its stdout.
fn output_of(source: &str) -> String {
    let script = bashrs::transpile(source, &bashrs::Config::default()).expect(source);
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.sh"), &script).unwrap();
    let mut dash = std::process::Command::new("dash");
    let output = dash.arg("a.sh").current_dir(dir.path()).output().unwrap();
    assert!(output.status.success(), "{output:?}\n{script}");
    assert!(output.stderr.is_empty(), "{output:?}\n{script}");
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn test_1387_a_command_as_a_condition_is_judged_by_its_exit_status() {
    let run = |condition: &str| {
        output_of(&format!(
            r#"fn main() {{ if {condition} {{ println!("yes"); }} else {{ println!("no"); }} }}"#
        ))
    };
    for (condition, expected) in [
        (r#"exec("true")"#, "yes\n"),
        (r#"exec("false")"#, "no\n"),
        (r#"!exec("false")"#, "yes\n"),
        (r#"!exec("true")"#, "no\n"),
        (r#"exec("true") && exec("test -d /")"#, "yes\n"),
        (r#"exec("true") && exec("false")"#, "no\n"),
        (r#"exec("false") || exec("true")"#, "yes\n"),
        (r#"1 < 2 && exec("false")"#, "no\n"),
        (r#"!(exec("true") && 1 > 2)"#, "yes\n"),
        (r#"grep("-q", "root", "/etc/passwd")"#, "yes\n"),
        (r#"grep("-q", "no such user", "/etc/passwd")"#, "no\n"),
        (r#"mkdir("a")"#, "yes\n"),
        // These give a value and are not commands.
        (r#"capture("echo x") == "x""#, "yes\n"),
        (r#"fs_exists("nothing")"#, "no\n"),
        (r#"!fs_is_dir("/")"#, "no\n"),
        (r#"string_starts_with("abc", "ab")"#, "yes\n"),
    ] {
        assert_eq!(run(condition), expected, "{condition}");
    }
}

#[test]
fn test_1387_what_a_condition_prints_does_not_decide() {
    let printed =
        r#"fn main() { if exec("echo x; false") { println!("yes"); } else { println!("no"); } }"#;
    assert_eq!(output_of(printed), "x\nno\n");
}

#[test]
fn test_1387_a_command_in_while_and_in_a_bool() {
    let source = r#"fn main() {
        let mut n = 0;
        while exec("test ! -e done") { n += 1; if n == 2 { exec("touch done"); } }
        println!("{}", n);
        while !exec("test ! -e done") { exec("rm done"); n += 1; }
        println!("{}", n);
        let ok = !exec("true");
        println!("{}", ok);
        let both = exec("true") && !exec("false");
        println!("{}", both);
    }"#;
    assert_eq!(output_of(source), "2\n3\nfalse\ntrue\n");
}

#[test]
fn test_1387_a_function_that_only_declares_a_builtin_does_not_hide_it() {
    let source = r#"
        fn env(name: &str) -> String { String::new() }
        fn string_starts_with(a: &str, b: &str) -> bool { false }
        fn string_len(a: &str) -> u32 { return 0; }
        fn main() {
            println!("{}", env("LC_ALL"));
            println!("{}", string_len("abc"));
            if string_starts_with("abc", "a") { println!("yes"); }
        }"#;
    assert_eq!(output_of(source), "C\n3\nyes\n");
}

/// `x=$(rash_fs_exists /)` was empty, and with a missing file it ended the script.
#[test]
fn test_1387_the_value_of_a_predicate_is_a_bool() {
    let source = r#"
        fn is_there(path: &str) -> bool { fs_exists(path) }
        fn main() {
            let yes = fs_exists("/");
            let no = fs_exists("/no/such/file");
            println!("{}", yes);
            println!("{}", no);
            if yes { println!("a"); }
            if !no { println!("b"); }
            if is_there("/") && !is_there("/no") { println!("c"); }
            let mut has = string_contains("abc", "z");
            has = string_ends_with("abc", "bc");
            println!("{}", has);
            println!("{}", !string_contains("abc", "b"));
            if fs_is_dir("/") == true { println!("d"); }
            let all = fs_is_dir("/") && fs_is_file("/");
            println!("{}", all);
        }"#;
    assert_eq!(
        output_of(source),
        "true\nfalse\na\nb\nc\ntrue\nfalse\nd\nfalse\n"
    );
}

#[test]
fn test_1387_the_unusual_commands_of_a_program() {
    for (source, expected) in [
        (
            r#"fn main() { b("x"); a("y"); b("z"); git("status"); }"#,
            vec!["a", "b"],
        ),
        (
            r#"fn f() { a(1); } fn g() { b(1); } fn main() { f(); }"#,
            vec!["a"],
        ),
        (
            r#"fn a(x: u32) {} fn main() { a(1); capture("ls"); println!("{:4}", 1); }"#,
            vec![],
        ),
        (
            r#"fn main() { let x = if t(1) { u(2) } else { 3 }; }"#,
            vec!["t", "u"],
        ),
    ] {
        assert_eq!(
            bashrs::unusual_commands(source).unwrap(),
            expected,
            "{source}"
        );
    }
    assert!(bashrs::unusual_commands("fn main( {").is_err());
}

fn bashrs(command: &str, source: &str) -> assert_cmd::assert::Assert {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("a.rs");
    let output = dir.path().join("a.sh");
    std::fs::write(&input, source).unwrap();
    let mut bashrs = Command::cargo_bin("bashrs").unwrap();
    bashrs.arg(command).arg(&input);
    if command == "build" {
        bashrs.arg("-o").arg(&output);
    }
    let assert = bashrs.assert().success();
    assert_eq!(output.exists(), command == "build");
    assert
}

#[test]
fn test_1387_build_and_check_name_a_command_that_nobody_declares() {
    let source = r#"fn main() { if 1 < 2 { mkdir_p("a"); } git("status"); let x = aptget("y"); mkdir_p("b"); }"#;
    for command in ["build", "check"] {
        bashrs(command, source)
            .stderr(predicate::str::contains("warning: `mkdir_p`").count(1))
            .stderr(predicate::str::contains("warning: `aptget`").count(1))
            .stderr(predicate::str::contains("warning: ").count(2));
    }
}

#[test]
fn test_1387_no_warning_for_what_the_program_declares_or_does_not_run() {
    let source = r#"
        fn deploy(name: &str) { println!("{}", name); }
        fn helm(name: &str) {}
        fn unused() { kubectl("x"); }
        fn main() {
            deploy("a"); helm("b"); curl("-V"); mkdir("a");
            let n = string_len("abc"); println!("{}", n);
            let s = format!("{:3}", n); println!("{}", s);
        }"#;
    for command in ["build", "check"] {
        bashrs(command, source).stderr(predicate::str::contains("warning: ").not());
    }
}
