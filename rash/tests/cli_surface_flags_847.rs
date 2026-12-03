#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
#![allow(non_snake_case)]
// Issue #847 (UG-5i): `bashrs surface --format json` lists every command, noun, verb and flag.
// The expected set is read from `bashrs <path> --help`, walked recursively, so the test cannot
// drift from the real parser the way a hand-kept list would.

use std::collections::BTreeMap;

/// Create a bashrs command (MANDATORY pattern per CLAUDE.md)
#[allow(deprecated)]
fn bashrs_cmd() -> assert_cmd::Command {
    assert_cmd::cargo_bin_cmd!("bashrs")
}

/// Help text of `bashrs <path...> --help`.
fn help_of(path: &[String]) -> String {
    let out = bashrs_cmd()
        .args(path)
        .arg("--help")
        .output()
        .expect("run bashrs --help");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// The subcommands and long flags one help page names.
///
/// Clap lists subcommands under a `Commands:` heading and flags under an `Options:` heading. Entries
/// are indented two spaces; wrapped descriptions are indented further and are skipped.
fn parse_help(text: &str) -> (Vec<String>, Vec<String>) {
    let mut subcommands = Vec::new();
    let mut flags = Vec::new();
    let mut section = String::new();
    for line in text.lines() {
        if let Some(heading) = heading_of(line) {
            section = heading;
        } else if let Some(body) = entry_body(line) {
            if section.ends_with("commands") {
                subcommands.extend(subcommand_name(body));
            } else if section.ends_with("options") {
                flags.extend(flags_in_spec(body));
            }
        }
    }
    (subcommands, flags)
}

/// A section heading such as `Options:`, lower-cased without the colon.
fn heading_of(line: &str) -> Option<String> {
    let trimmed = line.trim_end();
    (!line.starts_with(' ') && trimmed.ends_with(':'))
        .then(|| trimmed.trim_end_matches(':').to_ascii_lowercase())
}

/// The text of a two-space-indented entry, without wrapped descriptions (deeper indent).
fn entry_body(line: &str) -> Option<&str> {
    line.strip_prefix("  ")
        .filter(|body| !body.starts_with(' '))
}

fn subcommand_name(body: &str) -> Option<String> {
    body.split_whitespace()
        .next()
        .filter(|name| *name != "help")
        .map(str::to_string)
}

/// Long flags in an entry's spec. The spec ends where the description starts, after two spaces.
fn flags_in_spec(body: &str) -> Vec<String> {
    let spec = body.split("  ").next().unwrap_or("");
    spec.split_whitespace()
        .filter_map(|token| token.strip_prefix("--"))
        .map(|rest| {
            rest.chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
                .collect::<String>()
        })
        .filter(|name| !name.is_empty())
        .map(|name| format!("--{name}"))
        .collect()
}

/// Walk the command tree through `--help`, recording each command path with its flags.
fn walk(path: &mut Vec<String>, seen: &mut BTreeMap<Vec<String>, Vec<String>>) {
    let (subcommands, flags) = parse_help(&help_of(path));
    seen.insert(path.clone(), flags);
    for sub in subcommands {
        path.push(sub);
        walk(path, seen);
        path.pop();
    }
}

/// `surface --format json` `nodes`: every command path with its long flags.
fn listed_nodes() -> BTreeMap<Vec<String>, Vec<String>> {
    let out = bashrs_cmd()
        .args(["surface", "--format", "json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let v: serde_json::Value = serde_json::from_slice(&out).expect("surface output is JSON");
    let strings = |value: &serde_json::Value| -> Vec<String> {
        value
            .as_array()
            .expect("array")
            .iter()
            .map(|x| x.as_str().expect("string").to_string())
            .collect()
    };
    v["nodes"]
        .as_array()
        .expect("nodes array")
        .iter()
        .map(|n| (strings(&n["path"]), strings(&n["flags"])))
        .collect()
}

#[test]
fn test_SURFACE_847_json_lists_every_command_and_flag_in_help() {
    let mut help_tree = BTreeMap::new();
    walk(&mut Vec::new(), &mut help_tree);
    assert!(
        help_tree.keys().any(|p| p.len() >= 3),
        "help walk reached no depth-3 command; the walk itself is broken"
    );

    let listed = listed_nodes();
    let mut missing = Vec::new();
    for (path, flags) in &help_tree {
        let label = if path.is_empty() {
            "bashrs".to_string()
        } else {
            path.join(" ")
        };
        match listed.get(path) {
            None => missing.push(format!("command {label}")),
            Some(have) => {
                for flag in flags {
                    if !have.contains(flag) {
                        missing.push(format!("flag {flag} of {label}"));
                    }
                }
            }
        }
    }
    assert!(
        missing.is_empty(),
        "missing from surface --format json:\n{}",
        missing.join("\n")
    );
}
