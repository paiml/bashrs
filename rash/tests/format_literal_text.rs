//! #1463: the literal text of a format string, and of an `env_var_or` default,
//! is data. A built script prints it byte for byte.

#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
#![allow(non_snake_case)]

use bashrs::models::Config;
use proptest::prelude::*;
use std::process::Command;

/// Build `source` and run the script with `V` set to `v`, or unset. The working
/// directory holds one file, so an unquoted `*` shows.
fn run(shell: &str, source: &str, v: Option<&str>) -> String {
    let script = bashrs::transpile(source, &Config::default())
        .unwrap_or_else(|e| panic!("build refused {source}: {e}"));
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(dir.path().join("a_file"), "").expect("write a_file");
    let mut command = Command::new(shell);
    command
        .args(["-c", &script])
        .current_dir(dir.path())
        .env_remove("V");
    if let Some(v) = v {
        command.env("V", v);
    }
    let out = command.output().expect("run the script");
    assert!(
        out.status.success() && out.stderr.is_empty(),
        "{shell} failed: {}\n{script}",
        String::from_utf8_lossy(&out.stderr)
    );
    let files = std::fs::read_dir(dir.path()).expect("read dir").count();
    assert_eq!(files, 1, "the script wrote a file:\n{script}");
    String::from_utf8(out.stdout).expect("utf-8")
}

fn assert_prints(source: &str, v: Option<&str>, expected: &str) {
    for shell in ["dash", "bash"] {
        assert_eq!(run(shell, source, v), expected, "{shell}: {source}");
    }
}

/// Text of a format string, with `{` and `}` written twice.
fn format_literal(text: &str) -> String {
    format!("{:?}", text.replace('{', "{{").replace('}', "}}"))
}

const HOSTILE: &[&str] = &[
    "cost $",
    "$HOME ",
    "$1 $99 $$ $? $# ",
    "${x} ",
    "say \"hi\" ",
    "\" ; echo RAN ; : \" ",
    "\" > made_file \" ",
    "a \\ b \\\\ \\$ \\\" ",
    "it's 'quoted' ",
    "a  b * ? [a-z] ~ ! # ",
];

#[test]
fn test_FORMAT_LITERAL_001_text_around_a_value_is_printed_as_written() {
    for text in HOSTILE {
        let literal = format_literal(&format!("{text}{{}}")).replace("{{}}", "{}");
        let source = format!("fn main() {{ let x = 1; println!({literal}, x); }}");
        // `{{}}` above is the one placeholder; no hostile text holds `{}`.
        assert_prints(&source, None, &format!("{text}1\n"));
    }
}

#[test]
fn test_FORMAT_LITERAL_002_a_formatted_string_keeps_its_text() {
    let source =
        r#"fn main() { let x = 1; let s = format!("$x and \"{}\"", x); println!("{} $", s); }"#;
    assert_prints(source, None, "$x and \"1\" $\n");
}

#[test]
fn test_FORMAT_LITERAL_003_an_env_default_is_text() {
    for text in [
        "a\"b", "a}b", "a $HOME", "it's", "b c", "{x}", "a\\b", "*", "",
    ] {
        let default = format!("{text:?}");
        for value in ["{}", "{} x"] {
            let source =
                format!("fn main() {{ println!(\"{value}\", env_var_or(\"V\", {default})); }}");
            let set = value.replace("{}", "p  q *");
            let unset = value.replace("{}", text);
            assert_prints(&source, None, &format!("{unset}\n"));
            assert_prints(&source, Some("p  q *"), &format!("{set}\n"));
        }
    }
}

#[test]
fn test_FORMAT_LITERAL_004_a_value_with_a_default_is_not_split() {
    for read in [
        r#"std::env::var("V").unwrap_or("b")"#,
        r#"std::env::var("V").unwrap_or("b \"c\" }")"#,
        r#"std::env::var("V").unwrap()"#,
        r#"std::env::var("V").expect("no V")"#,
        r#"std::env::var("V").unwrap_or_default()"#,
    ] {
        let source = format!("fn main() {{ println!(\"<{{}}> x\", {read}); }}");
        assert_prints(&source, Some("p  q *"), "<p  q *> x\n");
    }
}

#[test]
fn test_FORMAT_LITERAL_007_doubled_braces_are_one_brace_without_a_value() {
    let source = r#"fn main() {
        println!("{{");
        println!("  \"a\": {{}} }}");
        let s = format!("{{x}} $HOME");
        println!("{}", s);
        print!("}}");
    }"#;
    assert_prints(source, None, "{\n  \"a\": {} }\n{x} $HOME\n}");
}

#[test]
fn test_FORMAT_LITERAL_005_rustc_agrees() {
    let source = r#"fn main() { let x = 1; println!("$HOME \"{}\" \\ ${} 'a' {{}} $$", x, x); }"#;
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(dir.path().join("p.rs"), source).expect("write");
    let built = Command::new("rustc")
        .args(["p.rs", "-o", "p"])
        .current_dir(dir.path())
        .status()
        .expect("run rustc");
    assert!(built.success());
    let out = Command::new(dir.path().join("p")).output().expect("run p");
    let expected = String::from_utf8(out.stdout).expect("utf-8");
    assert_prints(source, None, &expected);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(200))]

    /// Any text that `build` accepts is printed as written.
    #[test]
    fn prop_FORMAT_LITERAL_006_accepted_text_is_printed_as_written(
        text in r#"[ -~]{0,24}"#
    ) {
        let literal = format_literal(&text);
        let source = format!(
            "fn main() {{ let x = 1; println!({}{{}}\", x); }}",
            &literal[..literal.len() - 1]
        );
        if bashrs::transpile(&source, &Config::default()).is_ok() {
            prop_assert_eq!(run("dash", &source, None), format!("{}1\n", text));
        }
    }
}
