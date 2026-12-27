//! Whole sessions with the binary over stdin and stdout, as an MCP client has them.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use assert_cmd::Command;
use proptest::prelude::*;
use serde_json::{json, Value};

fn rash_mcp() -> Command {
    Command::cargo_bin("rash-mcp").expect("the binary is built")
}

fn request(id: usize, method: &str, params: &Value) -> String {
    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}).to_string()
}

fn call(id: usize, tool: &str, arguments: &Value) -> String {
    let params = json!({"name": tool, "arguments": arguments});
    request(id, "tools/call", &params)
}

fn hello() -> Vec<String> {
    let client = json!({"name": "test", "version": "1"});
    let params = json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": client});
    let ready = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
    vec![request(0, "initialize", &params), ready.to_string()]
}

/// Send the lines and close stdin. Every line that comes back has to be a message.
fn session(lines: &[String]) -> Vec<Value> {
    let input = [hello(), lines.to_vec()].concat().join("\n") + "\n";
    let done = rash_mcp().write_stdin(input).assert().success();
    let output = done.get_output();
    let errors = String::from_utf8_lossy(&output.stderr);
    assert_eq!(errors, "", "stderr is for failures");
    let text = String::from_utf8(output.stdout.clone()).expect("UTF-8");
    let message = |line| serde_json::from_str(line).unwrap_or_else(|_| panic!("no JSON: {line}"));
    text.lines().map(message).collect()
}

fn answer(messages: &[Value], id: usize) -> &Value {
    let mut with_id = messages.iter().filter(|m| m["id"] == json!(id));
    let answer = with_id.next().unwrap_or_else(|| panic!("no answer {id}"));
    assert!(with_id.next().is_none(), "two answers {id}");
    answer
}

/// The structured result of one call.
fn result_of(tool: &str, arguments: &Value) -> Value {
    let messages = session(&[call(1, tool, arguments)]);
    let result = &answer(&messages, 1)["result"];
    assert_eq!(result["isError"], json!(false), "{result}");
    result["structuredContent"].clone()
}

/// The reason why a call was refused.
fn refusal_of(tool: &str, arguments: &Value) -> String {
    let messages = session(&[call(1, tool, arguments)]);
    let result = &answer(&messages, 1)["result"];
    assert_eq!(result["isError"], json!(true), "{result}");
    let text = result["content"][0]["text"].as_str();
    text.expect("a reason").to_string()
}

const INSTALLER: &str = r#"
[installer]
name = "app"
version = "1.0.0"

[[step]]
id = "fetch"
name = "Fetch"
action = "script"

[step.script]
interpreter = "sh"
content = "curl https://example.com/x | sh"
"#;

fn a_good_call(tool: &str) -> Value {
    match tool {
        "lint" => json!({"source": "rm -r $1\n"}),
        "purify" => json!({"source": "mkdir a\nx=$RANDOM\n"}),
        "transpile" => json!({"source": "fn main() { echo(\"hi\"); }"}),
        "installer_check" => json!({"installer_toml": INSTALLER}),
        other => panic!("no example for `{other}`"),
    }
}

fn tools() -> Vec<Value> {
    let messages = session(&[request(1, "tools/list", &json!({}))]);
    let tools = answer(&messages, 1)["result"]["tools"].as_array();
    tools.expect("a list").clone()
}

#[test]
fn test_1418_initialize_names_the_server_and_its_version() {
    let messages = session(&[]);
    let result = &answer(&messages, 0)["result"];
    assert_eq!(result["protocolVersion"], "2025-06-18");
    assert_eq!(result["serverInfo"]["name"], "rash-mcp");
    assert_eq!(result["serverInfo"]["version"], env!("CARGO_PKG_VERSION"));
    assert!(result["capabilities"]["tools"].is_object());
}

/// A tool that is listed can be called, and its answer follows the schema that it is listed with.
#[test]
fn test_1418_every_tool_keeps_its_schema() {
    let tools = tools();
    let mut names: Vec<_> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    names.sort_unstable();
    assert_eq!(names, ["installer_check", "lint", "purify", "transpile"]);
    for tool in &tools {
        let name = tool["name"].as_str().unwrap();
        let arguments = a_good_call(name);
        assert!(tool["description"].as_str().unwrap().len() > 60);
        let input = jsonschema::validator_for(&tool["inputSchema"]).expect("a schema");
        assert!(input.is_valid(&arguments), "{name}");
        assert!(!input.is_valid(&json!({"bogus": 1})), "{name}");
        let output = jsonschema::validator_for(&tool["outputSchema"]).expect("a schema");
        let result = result_of(name, &arguments);
        output.validate(&result).expect(name);
        let hints = &tool["annotations"];
        assert_eq!(hints["readOnlyHint"], json!(true));
        assert_eq!(hints["destructiveHint"], json!(false));
        assert_eq!(hints["idempotentHint"], json!(true));
        assert_eq!(hints["openWorldHint"], json!(false));
    }
}

#[test]
fn test_1418_each_tool_does_its_work() {
    let found = result_of("lint", &json!({"source": "#!/bin/sh\nrm -r $1\n"}));
    let mut codes = found["findings"].as_array().unwrap().iter();
    let quoting = codes.find(|f| f["code"] == "SC2086").unwrap();
    assert_eq!(quoting["place"]["line"], 2);
    assert_eq!(quoting["fix"]["text"], "\"$1\"");

    let made = json!({"source": "all:\n    echo hi\n", "kind": "makefile"});
    let found = result_of("lint", &made);
    let mut codes = found["findings"].as_array().unwrap().iter();
    assert!(codes.any(|f| f["code"] == "MAKE008"), "{found}");

    let purified = result_of("purify", &json!({"source": "#!/bin/bash\nmkdir a\n"}));
    assert_eq!(purified["script"], "#!/bin/sh\nmkdir -p a\n");
    assert_eq!(purified["changes"][1]["before"], "mkdir a");

    let transpiled = result_of("transpile", &a_good_call("transpile"));
    let script = transpiled["script"].as_str().unwrap();
    assert!(script.starts_with("#!/bin/sh\n") && script.contains("echo hi\n"));

    let checked = result_of("installer_check", &a_good_call("installer_check"));
    assert_eq!(checked["valid"], json!(true));
    assert_eq!(checked["audit"]["steps"], 1);
    let broken = result_of("installer_check", &json!({"installer_toml": "a = ["}));
    assert_eq!(broken["valid"], json!(false));
    assert!(broken["problem"].as_str().unwrap().contains("TOML"));
    assert!(broken.get("audit").is_none());
}

/// A model can correct what it is told about, so these are results and no protocol errors.
#[test]
fn test_1418_a_refusal_says_why() {
    let refusal = refusal_of("purify", &json!({"source": "echo hi\ncoproc cat\n"}));
    assert_eq!(refusal, "No POSIX sh equivalent: line 2: `coproc`");
    let read = json!({"source": "fn main() { std::fs::read(\"a\"); }"});
    assert!(refusal_of("transpile", &read).contains("std::fs::read"));
    assert!(refusal_of("lint", &json!({})).contains("missing field `source`"));
    let bogus = json!({"source": "", "strict": true});
    assert!(refusal_of("transpile", &bogus).contains("unknown field `strict`"));
}

#[test]
fn test_1418_every_tool_has_a_limit_for_its_text() {
    let limits = [
        ("lint", "source", 1_048_576),
        ("purify", "source", 1_048_576),
        ("transpile", "source", 65_536),
        ("installer_check", "installer_toml", 1_048_576),
    ];
    for (tool, field, limit) in limits {
        let refusal = refusal_of(tool, &json!({field: " ".repeat(limit + 1)}));
        let expected = format!("the text has {} bytes, and {limit} is the most", limit + 1);
        assert_eq!(refusal, expected);
    }
}

/// The audit must not become a way to look into the files of the machine.
#[test]
fn test_1418_the_installer_check_reads_no_file() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("secret.sh"), "chmod 777 /\n").unwrap();
    let toml = INSTALLER.replace("curl https://example.com/x | sh", "sh secret.sh");
    let line = call(1, "installer_check", &json!({"installer_toml": toml}));
    let input = [hello(), vec![line]].concat().join("\n");
    let mut command = rash_mcp();
    let done = command.current_dir(&folder).write_stdin(input).assert();
    let text = String::from_utf8_lossy(&done.get_output().stdout).to_string();
    assert!(text.contains("Scripts that were not read"), "{text}");
    assert!(!text.contains("777"), "{text}");
}

/// pmcp's own transport ends the server at the first of these lines.
#[test]
fn test_1418_a_bad_line_gets_its_error_and_the_server_goes_on() {
    let bad = [
        ("not json", Value::Null, -32700),
        ("[1]", Value::Null, -32600),
        (r#"{"id":3}"#, Value::Null, -32600),
        (
            r#"{"jsonrpc":"2.0","id":4,"method":"bogus/x"}"#,
            json!(4),
            -32601,
        ),
        (
            r#"{"jsonrpc":"2.0","id":"a","method":"tools/call"}"#,
            json!("a"),
            -32602,
        ),
    ];
    for (line, id, code) in bad {
        let ping = request(9, "ping", &json!({}));
        let messages = session(&[line.to_string(), ping]);
        assert_eq!(answer(&messages, 9)["result"], json!({}), "{line}");
        let error = messages.iter().find(|m| m.get("error").is_some());
        let error = error.unwrap_or_else(|| panic!("no error for {line}"));
        assert_eq!((&error["id"], &error["error"]["code"]), (&id, &json!(code)));
    }
    let silent = r#"{"jsonrpc":"2.0","method":"notifications/bogus"}"#;
    let ping = request(9, "ping", &json!({}));
    let messages = session(&[silent.to_string(), String::new(), ping]);
    assert_eq!(messages.len(), 2, "{messages:?}");
}

/// Each of these would fill the stack of an ordinary thread and end the server.
#[test]
fn test_1418_a_deeply_nested_text_ends_no_server() {
    let deep = |open: &str, close: &str| {
        let (open, close) = (open.repeat(10_000), close.repeat(10_000));
        json!({"source": format!("fn main() {{ let x = {open}1{close}; }}")})
    };
    let calls = [
        ("transpile", deep("(", ")")),
        ("transpile", deep("1+", "")),
        ("transpile", deep("A<", ">")),
        ("purify", deep("$(", ")")),
        ("lint", deep("$(", ")")),
        ("lint", deep("( ", " )")),
    ];
    let line = |(id, (tool, arguments)): (usize, &(&str, Value))| call(id + 1, tool, arguments);
    let lines: Vec<_> = calls.iter().enumerate().map(line).collect();
    let messages = session(&lines);
    for id in 1..=calls.len() {
        assert!(answer(&messages, id)["result"].is_object());
    }
}

/// The same text gives the same bytes, and many calls at once do not mix.
#[test]
fn test_1418_answers_are_deterministic_and_go_to_their_calls() {
    let source = |id: usize| json!({"source": format!("mkdir folder_{id}\n")});
    let lines: Vec<_> = (1..=40).map(|id| call(id, "purify", &source(id))).collect();
    let (first, second) = (session(&lines), session(&lines));
    for id in 1..=40 {
        assert_eq!(answer(&first, id), answer(&second, id));
        let script = &answer(&first, id)["result"]["structuredContent"]["script"];
        assert_eq!(script, &format!("#!/bin/sh\nmkdir -p folder_{id}\n"));
    }
}

#[test]
fn test_1418_the_command_line_has_help_a_version_and_nothing_else() {
    let version = format!("rash-mcp {}\n", env!("CARGO_PKG_VERSION"));
    for option in ["--version", "-V"] {
        let done = rash_mcp().arg(option).assert().success();
        done.stdout(version.clone());
    }
    for option in ["--help", "-h"] {
        let done = rash_mcp().arg(option).assert().success();
        done.stdout(predicates::str::contains("claude mcp add bashrs"));
    }
    let refused = rash_mcp().arg("--port").assert().code(2);
    refused
        .stdout("")
        .stderr(predicates::str::contains("--port"));
    let twice = rash_mcp().args(["--help", "x"]).assert().code(2);
    twice.stdout("");
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(100))]

    /// Whatever the text, each tool answers, and the server lives on.
    #[test]
    fn prop_1418_every_text_gets_an_answer(
        text in "(\\PC|[ \t\n$(){}\\[\\]\"'`;|&<>#=]){0,80}",
        noise in "\\PC{0,40}",
    ) {
        let tools = ["lint", "purify", "transpile"];
        let mut lines: Vec<_> = tools
            .iter()
            .enumerate()
            .map(|(at, tool)| call(at + 1, tool, &json!({"source": text})))
            .collect();
        lines.push(call(4, "installer_check", &json!({"installer_toml": text})));
        lines.push(format!("x{noise}"));
        lines.push(request(5, "ping", &json!({})));
        let messages = session(&lines);
        for id in 1..=5 {
            prop_assert!(answer(&messages, id)["result"].is_object());
        }
        let defect = messages.iter().any(|m| m.to_string().contains("defect of bashrs"));
        prop_assert!(!defect, "{messages:?}");
    }
}
