//! CE-4b (#1235): conditions in `contracts/binding.yaml` reach `#[contract]`,
//! and the hand-written `contract_pre_*` helpers are gone.
//!
//! Contract: `.pmat-work/1235/contract.json` (COND-001 to COND-004). These tests
//! include the same files `build.rs` includes and run the same functions.
#![allow(non_snake_case, clippy::unwrap_used, clippy::expect_used, dead_code)]

#[path = "../build_support/binding_check.rs"]
mod binding_check;
#[path = "../build_support/binding_yaml.rs"]
mod binding_yaml;

use binding_check::{check_repo, Verdict};
use binding_yaml::parse_bindings;
use std::path::Path;

const HEAD: &str = "version: 1.0.0\ntarget_crate: bashrs\nbindings:\n";
const ENTRY: &str =
    "- contract: c-v1.yaml\n  equation: a\n  status: implemented\n  file: rash/src/m.rs\n  function: real\n  module_path: bashrs::m\n";
const SOURCE: &str = "#[contract(\"c-v1\", equation = \"a\")]\nfn real() {}\n";
const PENDING_B: &str = "- contract: c-v1.yaml\n  equation: b\n  status: pending\n  ticket: '#1'\n";

fn read(entry_tail: &str) -> Result<Vec<binding_yaml::Binding>, String> {
    parse_bindings(&format!("{HEAD}{ENTRY}{entry_tail}"))
}

#[test]
fn test_CE_004_cond_lists_are_read_in_file_order() {
    let tail = "  requires:\n    - x > 0\n    - '!v.is_empty()'\n  ensures:\n    - 'ret.starts_with(\"a: b\")'  # note\n";
    let got = read(tail).unwrap();
    assert_eq!(got[0].requires, ["x > 0", "!v.is_empty()"]);
    assert_eq!(got[0].ensures, ["ret.starts_with(\"a: b\")"]);
    let none = read("").unwrap();
    assert!(none[0].requires.is_empty() && none[0].ensures.is_empty());
}

#[test]
fn test_CE_004_cond_item_indent_may_match_the_key() {
    // YAML allows a block list at the column of its key.
    let got = read("  ensures:\n  - ret > 0\n  requires:\n  - x > 0\n").unwrap();
    assert_eq!(got[0].ensures, ["ret > 0"]);
    assert_eq!(got[0].requires, ["x > 0"]);
}

#[test]
fn test_CE_004_cond_refused_shapes_are_read_errors() {
    let bad = [
        ("value on the key line", "  requires: x > 0\n"),
        ("flow list", "  requires: [x > 0]\n"),
        // Review round 1 on PR #1250: a null on the key line is a value too.
        (
            "null on the key line before items",
            "  requires: null\n    - x > 0\n",
        ),
        (
            "tilde on the key line before items",
            "  ensures: ~\n    - x > 0\n",
        ),
        // Review round 1 on PR #1250: items of one list share a column.
        (
            "deeper second item",
            "  ensures:\n    - x > 0\n         - y\n",
        ),
        (
            "shallower second item",
            "  ensures:\n      - x > 0\n    - y\n",
        ),
        // Review round 2 on PR #1250: YAML ends a line at a lone carriage
        // return and at U+0085 / U+2028, and keeps U+00A0 in a plain scalar.
        (
            "lone carriage return between two items",
            "  requires:\n    - x == 1\r    - y\n",
        ),
        (
            "lone carriage return inside an item",
            "  requires:\n    - b\rc\n",
        ),
        (
            "next-line character inside an item",
            "  requires:\n    - x == 1\u{85}    - y\n",
        ),
        (
            "line separator inside an item",
            "  requires:\n    - x == 1\u{2028}    - y\n",
        ),
        (
            "no-break space after an item",
            "  requires:\n    - x > 0\u{a0}\n",
        ),
        ("empty list", "  requires:\n"),
        (
            "empty list before another key",
            "  ensures:\n  ticket: '#1'\n",
        ),
        ("null item", "  requires:\n    - ~\n"),
        // Review round 3 on PR #1250: a comment after a null does not make it
        // a string, an empty string is no condition, and a plain scalar may
        // not start with a flow indicator.
        ("null item with a comment", "  requires:\n    - null # c\n"),
        ("tilde item with a comment", "  requires:\n    - ~ # c\n"),
        (
            "upper-case null with a comment",
            "  requires:\n    - NULL # c\n",
        ),
        ("empty single-quoted item", "  requires:\n    - ''\n"),
        ("empty double-quoted item", "  requires:\n    - \"\"\n"),
        ("blank quoted item", "  requires:\n    - '  '\n"),
        (
            "item starting with a closing bracket",
            "  requires:\n    - ]\n",
        ),
        (
            "item starting with a closing brace",
            "  requires:\n    - }x\n",
        ),
        ("item starting with a comma", "  requires:\n    - , x\n"),
        ("bare dash", "  requires:\n    -\n"),
        ("line that is not an item", "  requires:\n    x > 0\n"),
        (
            "nested mapping",
            "  requires:\n    - x > 0\n      more: y\n",
        ),
        (
            "repeated key",
            "  requires:\n    - x > 0\n  requires:\n    - y > 0\n",
        ),
        ("block scalar item", "  ensures:\n    - |\n"),
        ("unquoted colon-space", "  ensures:\n    - a: b\n"),
    ];
    for (why, tail) in bad {
        assert!(read(tail).is_err(), "{why} must be refused:\n{tail}");
    }
}

fn planted(source: &str, entries: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("contracts")).unwrap();
    std::fs::create_dir_all(root.join("rash/src")).unwrap();
    std::fs::create_dir_all(root.join("other/src")).unwrap();
    std::fs::write(
        root.join("contracts/c-v1.yaml"),
        "equations:\n  a:\n    formula: x\n  b:\n    formula: x\n",
    )
    .unwrap();
    std::fs::write(root.join("rash/src/m.rs"), source).unwrap();
    std::fs::write(root.join("other/src/m.rs"), source).unwrap();
    std::fs::write(
        root.join("contracts/binding.yaml"),
        format!("{HEAD}{entries}"),
    )
    .unwrap();
    dir
}

fn env_of(dir: &tempfile::TempDir) -> Vec<(String, String)> {
    match check_repo(dir.path()) {
        Verdict::Bound { env, .. } => env,
        other => panic!("expected a bound tree, got {other:?}"),
    }
}

fn problems_of(dir: &tempfile::TempDir) -> Vec<String> {
    match check_repo(dir.path()) {
        Verdict::Problems(p) => p,
        other => panic!("expected problems, got {other:?}"),
    }
}

fn pair(k: &str, v: &str) -> (String, String) {
    (k.to_string(), v.to_string())
}

#[test]
fn test_CE_004_cond_build_prints_counts_and_expressions() {
    let entries = format!(
        "{ENTRY}  requires:\n    - x > 0\n    - y > 0\n  ensures:\n    - '!ret.is_empty()'\n{PENDING_B}"
    );
    let env = env_of(&planted(SOURCE, &entries));
    let want = [
        pair("CONTRACT_C_V1_A", "implemented"),
        pair("CONTRACT_C_V1_A_PRE_COUNT", "2"),
        pair("CONTRACT_C_V1_A_PRE_0", "x > 0"),
        pair("CONTRACT_C_V1_A_PRE_1", "y > 0"),
        pair("CONTRACT_C_V1_A_POST_COUNT", "1"),
        pair("CONTRACT_C_V1_A_POST_0", "!ret.is_empty()"),
        pair("CONTRACT_C_V1_B", "pending"),
    ];
    assert_eq!(env, want);
}

#[test]
fn test_CE_004_cond_build_prints_none_for_an_entry_without_conditions() {
    let entries = format!("{ENTRY}  ensures:\n    - ret > 0\n{PENDING_B}");
    let env = env_of(&planted(SOURCE, &entries));
    assert!(env.iter().all(|(k, _)| !k.contains("_PRE_")), "{env:?}");
    let plain = env_of(&planted(SOURCE, &format!("{ENTRY}{PENDING_B}")));
    assert_eq!(
        plain,
        [
            pair("CONTRACT_C_V1_A", "implemented"),
            pair("CONTRACT_C_V1_B", "pending")
        ]
    );
}

#[test]
fn test_CE_004_cond_on_an_entry_the_macro_never_reads_is_reported() {
    let pending = "- contract: c-v1.yaml\n  equation: a\n  status: pending\n  ticket: '#1'\n  requires:\n    - x > 0\n";
    let outside = "- contract: c-v1.yaml\n  equation: a\n  status: implemented\n  file: other/src/m.rs\n  function: real\n  module_path: other::m\n  ensures:\n    - ret > 0\n";
    for (why, entries) in [("pending", pending), ("outside rash/src", outside)] {
        let found = problems_of(&planted(SOURCE, &format!("{entries}{PENDING_B}")));
        assert!(
            found
                .iter()
                .any(|p| p.contains("c-v1.yaml#a") && p.contains("condition")),
            "{why}: {found:?}"
        );
    }
    // The same entry without conditions is accepted outside rash/src.
    let fine = "- contract: c-v1.yaml\n  equation: a\n  status: implemented\n  file: other/src/m.rs\n  function: real\n  module_path: other::m\n";
    assert_eq!(
        env_of(&planted(SOURCE, &format!("{fine}{PENDING_B}"))).len(),
        2
    );
}

fn rust_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            rust_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

#[test]
fn test_CE_004_cond_no_hand_written_helper_is_left() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    for gone in [
        "rash/src/generated_contracts.rs",
        "src/generated_contracts.rs",
    ] {
        assert!(!repo.join(gone).exists(), "{gone} still exists");
    }
    let mut files = Vec::new();
    for dir in ["rash/src", "src", "bashrs-oracle/src"] {
        rust_files(&repo.join(dir), &mut files);
    }
    assert!(files.len() > 500, "scanned only {} files", files.len());
    let needles = [concat!("contract_", "pre_"), concat!("contract_", "post_")];
    let hits: Vec<_> = files
        .iter()
        .filter(|f| {
            let text = std::fs::read_to_string(f).unwrap();
            needles.iter().any(|n| text.contains(n))
        })
        .collect();
    assert!(hits.is_empty(), "helper names left in: {hits:?}");
}

#[test]
fn test_CE_004_cond_committed_binding_states_conditions() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let env = env_of_path(repo);
    let stated = env.iter().filter(|(k, _)| k.ends_with("_COUNT")).count();
    assert!(stated >= 3, "only {stated} condition lists reach the macro");
}

fn env_of_path(root: &Path) -> Vec<(String, String)> {
    match check_repo(root) {
        Verdict::Bound { env, .. } => env,
        other => panic!("expected a bound tree, got {other:?}"),
    }
}

/// Review round 2 on PR #1250: Windows line ends stay readable.
#[test]
fn test_CE_004_cond_crlf_line_ends_are_read() {
    let tail = "  requires:\r\n    - x > 0\r\n    - y > 0\r\n";
    let got = read(tail).unwrap();
    assert_eq!(got[0].requires, ["x > 0", "y > 0"]);
}

/// Review round 3 on PR #1250: a null with a trailing comment is a null for
/// the optional keys too, as a YAML parser reads it.
#[test]
fn test_CE_004_cond_null_with_comment_is_null_for_optional_keys() {
    let src = format!(
        "{HEAD}- contract: c-v1.yaml\n  equation: b\n  status: pending\n  function: null # none yet\n  ticket: '#1'\n"
    );
    let got = parse_bindings(&src).unwrap();
    assert_eq!(got[0].function, None);
}
