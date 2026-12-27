//! GH-1293: one `-p` for `mkdir`. GH-1294: a Rust path is never a shell command.

use crate::{transpile, Config};
use proptest::prelude::*;

/// The body of `main()` in the shell that `fn main() { body }` becomes.
fn shell(body: &str) -> Result<String, String> {
    let script = transpile(&format!("fn main() {{ {body} }}"), &Config::default())
        .map_err(|e| e.to_string())?;
    let (_, rest) = script.split_once("\nmain() {\n").expect("a main function");
    let (body, _) = rest.split_once("\n}\n").expect("the end of main");
    Ok(body.lines().map(str::trim).collect::<Vec<_>>().join("\n"))
}

#[test]
fn test_1293_mkdir_has_one_parents_option() {
    for (rust, expected) in [
        (r#"mkdir("/tmp/y");"#, "mkdir '-p' /tmp/y"),
        (r#"mkdir("-p", "/tmp/x");"#, "mkdir '-p' /tmp/x"),
        (r#"mkdir("-pv", "/tmp/x");"#, "mkdir '-pv' /tmp/x"),
        (
            r#"mkdir("--parents", "/tmp/x");"#,
            "mkdir '--parents' /tmp/x",
        ),
        (r#"mkdir("-v", "/tmp/x");"#, "mkdir '-p' '-v' /tmp/x"),
        // `p` is in the name of a folder, or in the mode.
        (r#"mkdir("p");"#, "mkdir '-p' p"),
        (r#"mkdir("-mu=p", "x");"#, "mkdir '-p' '-mu=p' x"),
    ] {
        assert_eq!(shell(rust).as_deref(), Ok(expected), "{rust}");
    }
}

#[test]
fn test_1294_paths_with_an_exact_value() {
    for (rust, expected) in [
        (
            r#"let s = String::from("x"); echo(s);"#,
            "s='x'\necho \"$s\"",
        ),
        (r#"let s = String::new(); echo(s);"#, "s=''\necho \"$s\""),
        (r#"let b = Box::new("x"); echo(b);"#, "b='x'\necho \"$b\""),
        ("process::exit(3);", "exit 3"),
        ("std::process::exit(3);", "exit 3"),
        // The value is not used.
        ("String::new();", ":"),
        (r#"String::from("x");"#, ":"),
        // What makes the value still runs.
        ("String::from(work());", "work"),
    ] {
        assert_eq!(shell(rust).as_deref(), Ok(expected), "{rust}");
    }
}

#[test]
fn test_1294_other_paths_are_refused_by_name() {
    for (rust, name) in [
        (r#"foo::bar("x");"#, "foo::bar"),
        (r#"let z = foo::bar("x"); echo(z);"#, "foo::bar"),
        (r#"std::fs::remove_file("x");"#, "std::fs::remove_file"),
        ("let v = Vec::new();", "Vec::new"),
        (r#"echo(Box::new());"#, "Box::new"),
        (r#"if String::new("a") == "" { echo("x"); }"#, "String::new"),
    ] {
        let error = shell(rust).expect_err(rust);
        assert!(error.contains(&format!("`{name}(...)`")), "{rust}: {error}");
    }
}

proptest! {
    /// Whatever the path, the script calls no command with `::` in its name.
    #[test]
    fn prop_1294_no_path_reaches_the_shell(
        path in "[A-Za-z][a-z]{0,6}(::[a-z][a-z_]{0,6}){1,3}",
        value in any::<bool>(),
    ) {
        let call = format!("{path}(\"x\");");
        let body = if value { format!("let v = {call} echo(v);") } else { call };
        if let Ok(script) = shell(&body) {
            prop_assert!(!script.contains("::"), "{script}");
        }
    }
}
