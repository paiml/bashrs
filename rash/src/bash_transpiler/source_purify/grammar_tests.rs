//! The rule list in `grammar_rules.yaml` covers every node of the syntax tree,
//! and `purify` does what the list says (F-PURIFY-016).

use super::purify_source;
use crate::bash_parser::shell_ast::{Kind, Part};
use crate::bash_parser::shell_parse::parse_for_purify;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::process::{Command, Stdio};

#[derive(Deserialize)]
struct RuleList {
    rules: Vec<Rule>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Rule {
    pub(super) id: String,
    /// The syntax-tree node this rule stands for
    tree: Option<String>,
    pub(super) status: Status,
    /// Refused only outside functions, translated in one
    #[serde(default)]
    pub(super) outside_functions: bool,
    /// What a refusal has to mention
    pub(super) names: Option<String>,
    pub(super) scripts: Vec<String>,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum Status {
    Translated,
    Refused,
    Unparsed,
}

impl Rule {
    /// How the error starts for a form on `line` that is not translated
    pub(super) fn error_prefix(&self, line: usize) -> String {
        match self.status {
            Status::Unparsed => format!("line {line}: cannot parse: "),
            _ => format!("No POSIX sh equivalent: line {line}: "),
        }
    }
}

pub(super) fn rules() -> Vec<Rule> {
    let list: RuleList = serde_saphyr::from_str(include_str!("grammar_rules.yaml")).unwrap();
    list.rules
}

/// Lists the nodes of a syntax-tree type. The `match` has no catch-all, so a
/// new node does not compile until it is added here, and then needs a rule.
macro_rules! tree_nodes {
    ($list:ident, $check:ident, $type:ident, $($variant:ident => $tag:literal),+ $(,)?) => {
        const $list: &[&str] = &[$($tag),+];
        fn $check(node: &$type) -> &'static str {
            match node { $($type::$variant { .. } => $tag),+ }
        }
    };
}

tree_nodes!(COMMANDS, command_tag, Kind,
    Simple => "simple", Pipeline => "pipeline", AndOr => "and_or",
    Background => "background", Subshell => "subshell", Group => "group",
    If => "if", Loop => "loop", For => "for", Select => "select", Case => "case",
    Function => "function", Coproc => "coproc", ArithCmd => "arith_cmd",
    ArithFor => "arith_for", Cond => "cond", Redirected => "redirected",
);

tree_nodes!(PARTS, part_tag, Part,
    Lit => "lit", Single => "single", Double => "double", AnsiC => "ansi_c",
    Param => "param", Arith => "arith", CmdSubst => "cmd_subst",
    ProcSubst => "proc_subst",
);

/// The names of all the nodes in a script, read from the JSON of its tree.
fn nodes_in(script: &str) -> BTreeSet<String> {
    fn walk(value: &serde_json::Value, out: &mut BTreeSet<String>) {
        match value {
            serde_json::Value::Array(items) => items.iter().for_each(|v| walk(v, out)),
            serde_json::Value::Object(fields) => {
                for key in ["type", "kind"] {
                    if let Some(tag) = fields.get(key).and_then(|t| t.as_str()) {
                        out.insert(tag.to_string());
                    }
                }
                fields.values().for_each(|v| walk(v, out));
            }
            _ => {}
        }
    }
    let (program, _) = parse_for_purify(script, false).unwrap();
    let mut out = BTreeSet::new();
    walk(&serde_json::to_value(&program).unwrap(), &mut out);
    out
}

#[test]
fn test_1357_grammar_every_tree_node_has_a_rule_that_uses_it() {
    let rules = rules();
    let mut by_node: BTreeMap<&str, &Rule> = BTreeMap::new();
    for rule in &rules {
        if let Some(node) = &rule.tree {
            assert!(by_node.insert(node, rule).is_none(), "two rules: {node}");
        }
    }
    let known: BTreeSet<&str> = COMMANDS.iter().chain(PARTS).copied().collect();
    let ruled: BTreeSet<&str> = by_node.keys().copied().collect();
    assert_eq!(known, ruled);
    for (node, rule) in by_node {
        for script in &rule.scripts {
            assert!(nodes_in(script).contains(node), "{node} not in: {script}");
        }
    }
}

#[test]
fn test_1357_grammar_node_names_match_the_json_of_the_tree() {
    for rule in rules().iter().filter(|r| r.status != Status::Unparsed) {
        for script in &rule.scripts {
            let (program, _) = parse_for_purify(script, false).unwrap();
            for node in &program {
                assert!(nodes_in(script).contains(command_tag(&node.kind)));
                if let Kind::Simple(simple) = &node.kind {
                    for part in simple.argv.iter().flat_map(|w| &w.parts) {
                        assert!(nodes_in(script).contains(part_tag(part)));
                    }
                }
            }
        }
    }
}

#[test]
fn test_1357_grammar_rule_ids_are_unique_and_refusals_name_the_form() {
    let mut seen = BTreeSet::new();
    for rule in rules() {
        assert!(!rule.scripts.is_empty(), "{} has no script", rule.id);
        assert_eq!(
            rule.names.is_some(),
            rule.status != Status::Translated,
            "{}",
            rule.id
        );
        assert!(seen.insert(rule.id.clone()), "{} is listed twice", rule.id);
    }
}

/// What a script prints and its exit status, run in a new empty directory.
fn run(shell: &str, script: &str) -> (String, Option<i32>) {
    let dir = tempfile::tempdir().unwrap();
    let output = Command::new(shell)
        .args(["-c", script])
        .current_dir(dir.path())
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let text = [output.stdout, output.stderr].concat();
    (
        String::from_utf8_lossy(&text).into_owned(),
        output.status.code(),
    )
}

/// F-PURIFY-016
#[test]
fn falsify_PURIFY_016_every_grammar_rule_does_what_the_list_says() {
    let mut wrong = Vec::new();
    for rule in rules() {
        for script in &rule.scripts {
            let source = format!("#!/bin/bash\n{script}\n");
            let result = purify_source(&source).map_err(|e| e.to_string());
            match (rule.status, result) {
                (Status::Translated, Ok(purified)) => {
                    let (before, after) = (run("bash", &source), run("sh", &purified.code));
                    if before != after {
                        wrong.push(format!(
                            "{}: {script}\n  {before:?} became {after:?}\n{}",
                            rule.id, purified.code
                        ));
                    }
                }
                (Status::Refused | Status::Unparsed, Err(error)) => {
                    let names = rule.names.as_deref().unwrap_or_default();
                    let prefix = rule.error_prefix(2);
                    if !error.starts_with(&prefix) || !error.contains(names) {
                        wrong.push(format!("{}: {script}\n  refused with: {error}", rule.id));
                    }
                }
                (_, result) => wrong.push(format!(
                    "{}: {script}\n  not as listed: {result:?}",
                    rule.id
                )),
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Where a line continuation can go: not in `'...'` or a comment, where it is
/// text, and not after a `\`, which it would change.
fn places_for_a_continuation(script: &str) -> Vec<usize> {
    let mut places = Vec::new();
    let (mut inside, mut escaped, mut before) = (None, false, '\n');
    for (at, c) in script.char_indices() {
        let is_text = matches!(inside, Some('\'' | '#'));
        if at > 0 && !is_text && !escaped {
            places.push(at);
        }
        if !escaped {
            inside = inside_after(inside, before, c);
        }
        escaped = c == '\\' && !is_text && !escaped;
        before = c;
    }
    places
}

/// The quote or the `#` of the comment that the text after `c` is in.
fn inside_after(inside: Option<char>, before: char, c: char) -> Option<char> {
    match (inside, c) {
        (Some('#'), '\n') | (Some('\''), '\'') | (Some('"'), '"') => None,
        (None, '\'' | '"') => Some(c),
        (None, '#') if before.is_whitespace() => Some('#'),
        _ => inside,
    }
}

/// F-PURIFY-020: a `\` at the end of a line changes nothing, wherever it is. Either
/// `purify` refuses the script, or it writes what it writes without the `\`.
#[test]
fn falsify_PURIFY_020_a_line_continuation_changes_no_rule() {
    let purified = |script: &str| {
        let purified = purify_source(&format!("#!/bin/bash\n{script}\n"));
        // Blanks next to a `{` or a `)` have no meaning here
        let without = [("\\\n", ""), ("(){", "() {"), ("\n)", ")")];
        purified.map(|purified| {
            let code = purified.code;
            without
                .iter()
                .fold(code, |code, (from, to)| code.replace(from, to))
        })
    };
    let translated = rules().into_iter().filter(|rule| {
        // The end of a here-document is on a line of its own
        rule.status == Status::Translated && !rule.scripts.iter().any(|s| s.contains("<<'"))
    });
    let (mut same, mut refused, mut wrong) = (0, 0, Vec::new());
    for script in translated.flat_map(|rule| rule.scripts) {
        let Ok(expected) = purified(&script) else {
            continue;
        };
        for at in places_for_a_continuation(&script) {
            let continued = format!("{}\\\n{}", &script[..at], &script[at..]);
            match purified(&continued) {
                Ok(code) if code == expected => same += 1,
                Ok(code) => wrong.push(format!("{continued}\n  became\n{code}")),
                Err(_) => refused += 1,
            }
        }
    }
    eprintln!("{same} the same, {refused} refused, {} wrong", wrong.len());
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(same > 3 * refused, "{same} the same, {refused} refused");
}

/// F-PURIFY-011: no translated rule leaves a feature that POSIX sh does not have,
/// which shellcheck reports as SC3xxx. What else it reports is about style, and
/// the original has it too. It also reports a `[^` that is plain text.
#[test]
fn falsify_PURIFY_011_no_rule_leaves_a_bash_feature() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let mut files = Vec::new();
    for rule in rules() {
        for (n, script) in rule.scripts.iter().enumerate() {
            // A refused rule gives no script
            let Ok(purified) = purify_source(&format!("#!/bin/bash\n{script}\n")) else {
                continue;
            };
            let file = dir.path().join(format!("{}.{n}", rule.id));
            std::fs::write(&file, purified.code).expect("the script is written");
            files.push(file);
        }
    }
    assert!(files.len() > 100, "only {} purified scripts", files.len());

    let found = assert_cmd::Command::new("shellcheck")
        .args(["-s", "sh", "-f", "gcc"])
        .args(&files)
        .output()
        .expect("shellcheck must be installed to check the contract");
    let found = String::from_utf8_lossy(&found.stdout);
    assert!(found.contains("[SC"), "shellcheck finds nothing at all");
    let is_text = |l: &&str| l.contains("/word.caret_as_text.") && l.contains("[SC3026]");
    let bash_only = found.lines().filter(|l| l.contains("[SC3") && !is_text(l));
    let bash_only: Vec<&str> = bash_only.collect();
    assert!(bash_only.is_empty(), "{bash_only:#?}");
}
