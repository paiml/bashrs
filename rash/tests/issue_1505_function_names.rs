//! #1505: a function named like a word of the shell builds no wrong script.
//!
//! Contract: `.pmat-work/1505/contract.json`.
#![allow(clippy::unwrap_used)]

use bashrs::{transpile, Config};

fn build(name: &str, body: &str) -> Result<String, String> {
    let source = format!(
        "fn {name}(a: i32) -> i32 {{ {body} }}
fn main() {{
    let mut t = {name}(4);
    for i in 1..4 {{ t = t + i; }}
    println!(\"{{}}\", t);
}}
"
    );
    transpile(&source, &Config::default()).map_err(|e| e.to_string())
}

#[test]
fn test_1505_a_word_of_the_shell_is_refused() {
    let names = "case coproc done elif esac fi function local select source then time until";
    for name in names.split(' ') {
        let error = build(name, "a * 2").unwrap_err();
        let wanted = format!("Unsupported function name `{name}`: it is a word of the shell");
        assert!(error.contains(&wanted), "{name}: {error}");
    }
}

#[test]
fn test_1505_a_command_of_the_script_is_refused() {
    for name in ["echo", "printf", "rm", "seq"] {
        let error = build(name, "a * 2").unwrap_err();
        let wanted = format!("Unsupported function name `{name}`: the script itself uses");
        assert!(error.contains(&wanted), "{name}: {error}");
    }
    let declared = "fn echo(msg: &str) {}\nfn main() { echo(\"hi\"); }";
    let script = transpile(declared, &Config::default()).unwrap();
    assert!(
        script.contains("echo hi") || script.contains("echo 'hi'"),
        "{script}"
    );
}

#[test]
fn test_1505_another_name_builds_and_runs() {
    for name in ["cat", "sort", "command", "done_now"] {
        let script = build(name, "a * 2").unwrap();
        let mut sh = assert_cmd::Command::new("sh");
        sh.args(["-c", &script]).assert().success().stdout("14\n");
    }
}
