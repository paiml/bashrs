#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
#![allow(non_snake_case)]
//! Provable Contract Tests: bash-parse-json-v1.yaml, in process.
//!
//! `cli_parse_json.rs` drives the `bashrs parse --format json` binary, so the
//! library test target (`ci / test`) cannot run it. These tests call the two
//! functions the command is made of, `parse_script` and `document`, and check
//! the same four claims: every shell form yields its command, wrappers are peeled,
//! unmodelled input is refused, and `commands` is the `simple` nodes of `ast`.
//! Bad UTF-8 is refused one layer up, in `parse_command`, and stays covered by
//! `cli_parse_json.rs` only.

use bashrs::bash_parser::shell_extract::document;
use bashrs::bash_parser::shell_parse::parse_script;
use serde_json::Value;

const RM: [&str; 4] = ["docker", "rm", "-f", "x"];

fn doc(src: &str) -> Value {
    let program =
        parse_script(src).unwrap_or_else(|e| panic!("{src:?}: {} (line {})", e.reason, e.line));
    document(&program)
}

fn commands(src: &str) -> Vec<Value> {
    doc(src)["commands"]
        .as_array()
        .expect("commands array")
        .clone()
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap_or("<dyn>").to_string())
        .collect()
}

/// The commands whose argv is `docker rm -f x`.
fn rms(src: &str) -> Vec<Value> {
    commands(src)
        .into_iter()
        .filter(|c| strings(&c["argv"]) == RM)
        .collect()
}

/// `src` refuses to parse, naming a line and a reason.
fn refused(src: &str) -> bool {
    parse_script(src).is_err_and(|e| e.line >= 1 && !e.reason.is_empty())
}

#[test]
fn falsify_PJ_001_each_shell_form_yields_its_command_with_its_context() {
    let forms: [(&str, &str, usize); 12] = [
        ("select v in a b; do docker rm -f x; done\n", "select", 1),
        (
            "coproc docker rm -f x\ncoproc NAME { docker rm -f x; }\n",
            "coproc",
            2,
        ),
        (
            "while read l; do\n  docker rm -f x\ndone <<EOF\none\nEOF\n",
            "while",
            1,
        ),
        (
            "case $1 in\n  done) docker rm -f x ;;\n  *) docker rm -f x\nesac\n",
            "case",
            2,
        ),
        ("echo `echo a\ndocker rm -f x`\n", "backtick", 1),
        (
            "echo \"$(docker rm -f x)\" \"a ${B:-$(docker rm -f x)}\"\n",
            "cmdsubst",
            2,
        ),
        ("diff <(docker rm -f x) >(docker rm -f x)\n", "procsub", 2),
        (
            "f() { docker rm -f x; }\nfunction g { docker rm -f x; }\n",
            "function",
            2,
        ),
        ("docker ps | docker rm -f x\n", "pipeline", 1),
        ("( docker rm -f x )\n", "subshell", 1),
        ("if a; then b; elif c; then docker rm -f x; fi\n", "if", 1),
        ("cat <<EOF\n$(docker rm -f x)\nEOF\n", "heredoc", 1),
    ];
    for (src, context, count) in forms {
        let hits = rms(src);
        assert_eq!(hits.len(), count, "{src:?}: {hits:?}");
        assert!(
            hits.iter()
                .all(|c| strings(&c["context"]).contains(&context.to_string())),
            "{src:?} must run docker rm -f x in context {context}: {hits:?}"
        );
    }
    // a quoted heredoc is text, not a command
    assert!(rms("cat <<'EOF'\n$(docker rm -f x)\nEOF\n").is_empty());
    // the command after a heredoc body keeps its source line
    assert_eq!(rms("cat <<EOF\none\nEOF\ndocker rm -f x\n")[0]["line"], 4);
}

#[test]
fn falsify_PJ_002_wrappers_are_peeled_and_sh_c_is_parsed() {
    for (src, wrappers) in [
        ("sudo -u root docker rm -f x\n", vec!["sudo"]),
        ("env -i -u HOME A=1 docker rm -f x\n", vec!["env"]),
        ("command -p docker rm -f x\n", vec!["command"]),
        ("exec -a name docker rm -f x\n", vec!["exec"]),
        ("nohup docker rm -f x\n", vec!["nohup"]),
        ("timeout -k 1 -s KILL 5s docker rm -f x\n", vec!["timeout"]),
        ("xargs -n1 -P 4 -I{} docker rm -f x\n", vec!["xargs"]),
        (
            "sudo env A=1 nohup timeout 3 xargs -r docker rm -f x\n",
            vec!["sudo", "env", "nohup", "timeout", "xargs"],
        ),
    ] {
        let hits = rms(src);
        assert_eq!(hits.len(), 1, "{src:?}");
        assert_eq!(strings(&hits[0]["wrappers"]), wrappers, "{src:?}");
    }
    for (src, context) in [
        ("sh -c 'docker rm -f x'\n", "sh-c"),
        ("sudo bash -o pipefail -c 'a | docker rm -f x'\n", "sh-c"),
        ("sh -c 'sh -c \"docker rm -f x\"'\n", "sh-c"),
        ("eval 'docker rm -f x'\n", "eval"),
    ] {
        let hits = rms(src);
        assert!(!hits.is_empty(), "{src:?}");
        assert!(
            strings(&hits[0]["context"]).contains(&context.to_string()),
            "{src:?}"
        );
    }
}

#[test]
fn falsify_PJ_003_unmodelled_input_fails_closed() {
    for src in [
        "docker rm 'x\n",
        "echo $(docker rm -f x\n",
        "if a; then b\n",
        "cat <<EOF\nnever closed\n",
        "fi\n",
        "a &&\n",
        "sudo --weird docker rm -f x\n",
        "xargs --bogus docker rm -f x\n",
        "sh -c\n",
        "sh $OPT -c 'docker rm -f x'\n",
        "f() docker rm -f x\n",
        "echo a\0b\n",
    ] {
        assert!(
            refused(src),
            "{src:?} must be refused with a line and a reason"
        );
    }
    let late = parse_script("echo a\necho b\ndocker rm 'x\n").unwrap_err();
    assert!(
        late.line >= 3,
        "the failing line is reported, got {}",
        late.line
    );
    // accepted input is not refused
    assert!(!refused("docker rm -f x\n"));
}

/// Lines of every `simple` node with a command in the JSON tree.
fn simple_lines(v: &Value, lines: &mut Vec<u64>) {
    match v {
        Value::Object(m) => {
            let named = m.get("type").and_then(Value::as_str) == Some("simple");
            if named && !m["argv"].as_array().is_none_or(Vec::is_empty) {
                lines.push(m["line"].as_u64().unwrap());
            }
            m.values().for_each(|x| simple_lines(x, lines));
        }
        Value::Array(a) => a.iter().for_each(|x| simple_lines(x, lines)),
        _ => {}
    }
}

#[test]
fn falsify_PJ_004_commands_is_the_simple_nodes_of_the_ast() {
    let corpus = [
        "a; b | c && d || e &\n",
        "if a; then b; elif c; then d; else e; fi\n",
        "while a; do b; done <<EOF\nx\nEOF\n",
        "for i in $(a) `b`; do c; done\n",
        "coproc p { a; b; }\n",
        "case $(a) in x) b ;; *) c;; esac\n",
        "f() { a | { b; c; }; }\nfunction g { ( d ) ; }\n",
        "A=$(a) b <(c) >(d) \"$(e)\" `f` 2>&1\n",
        "[[ $(a) == b ]] && c\n",
        "x=(a $(b) c); d\n",
    ];
    for src in corpus {
        let d = doc(src);
        let mut from_ast = Vec::new();
        simple_lines(&d["ast"], &mut from_ast);
        let mut from_commands: Vec<u64> = d["commands"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["line"].as_u64().unwrap())
            .collect();
        from_ast.sort_unstable();
        from_commands.sort_unstable();
        assert!(!from_ast.is_empty(), "{src:?} walks no simple node");
        assert_eq!(from_ast, from_commands, "ast vs commands for {src:?}");
    }
}
