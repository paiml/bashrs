//! CE-4a (#1235): every bound Rust function carries `#[contract]`, and
//! `build.rs` hands the binding registry to the macro.
//!
//! Contract: `.pmat-work/1235/contract.json`. These tests include the same
//! files `build.rs` includes and run the same functions.
#![allow(non_snake_case, clippy::unwrap_used, clippy::expect_used, dead_code)]

#[path = "../build_support/binding_check.rs"]
mod binding_check;
#[path = "../build_support/binding_yaml.rs"]
mod binding_yaml;

use binding_check::{carries_contract, check_repo, Verdict};
use binding_yaml::{env_var_name, parse_bindings};
use std::path::Path;

const ATTR: &str = "#[contract(\"c-v1\", equation = \"a\")]";
const HEAD: &str = "version: 1.0.0\ntarget_crate: bashrs\nbindings:\n";

fn carries(src: &str) -> bool {
    carries_contract(src, "c-v1", "a", "real")
}

#[test]
fn test_CE_004_macro_attribute_on_the_bound_function_counts() {
    let good = [
        format!("{ATTR}\nfn real() {{}}"),
        format!("{ATTR}\npub(crate) fn real<T>(x: T) {{}}"),
        format!("{ATTR} pub fn real() {{}}"),
        format!("    {ATTR}\n    #[inline]\n    pub const unsafe fn real(&self) {{}}"),
        format!("{ATTR}\n/// doc\n// note\n#[allow(\n    dead_code\n)]\npub(in crate::m) fn real() {{}}"),
        format!("{ATTR}\n#[no_mangle]\npub extern \"C\" fn real() {{}}"),
        format!("#[test]\n{ATTR}\nfn real() {{}}"),
        format!("#[contract(\"c-v1\", equation = \"b\")]\n{ATTR}\nfn real() {{}}"),
        format!("fn other() {{}}\n{ATTR}\nfn real\n    (\n) {{}}"),
        format!("/* é */ let s = \"é\";\n{ATTR}\nfn real() {{}}"),
    ];
    for src in &good {
        assert!(carries(src), "must count:\n{src}");
    }
}

#[test]
fn test_CE_004_macro_attribute_elsewhere_or_misspelt_does_not_count() {
    let bad = [
        "fn real() {}".to_string(),
        format!("// {ATTR}\nfn real() {{}}"),
        format!("/* {ATTR} */\nfn real() {{}}"),
        format!("/// {ATTR}\nfn real() {{}}"),
        format!("const S: &str = r#\"\n{ATTR}\nfn real() {{}}\n\"#;\nfn real() {{}}"),
        format!("{ATTR}\nfn other() {{}}\nfn real() {{}}"),
        format!("{ATTR}\nfn realistic() {{}}"),
        format!("{ATTR}\nstruct S;\nfn real() {{}}"),
        format!("{ATTR}\nconst X: u8 = 1;\nfn real() {{}}"),
        format!("{ATTR}\nmod m {{ fn real() {{}} }}"),
        format!("{ATTR}\nimpl S {{ fn real() {{}} }}"),
        format!("{ATTR}\nmacro_rules! m {{ () => {{ fn real() {{}} }} }}"),
        "#[contract(\"c-v1\", equation = \"b\")]\nfn real() {}".to_string(),
        "#[contract(\"d-v1\", equation = \"a\")]\nfn real() {}".to_string(),
        "#[contract(\"c-v1\", equation = \"a\", extra)]\nfn real() {}".to_string(),
        "#[contract(\"c-v1\",equation=\"a\")]\nfn real() {}".to_string(),
        "#[contract (\"c-v1\", equation = \"a\")]\nfn real() {}".to_string(),
        "#[my::contract(\"c-v1\", equation = \"a\")]\nfn real() {}".to_string(),
        "#[cfg_attr(x, contract(\"c-v1\", equation = \"a\"))]\nfn real() {}".to_string(),
        ATTR.to_string(),
        format!("{ATTR}\n"),
        format!("{ATTR}\n#[inline"),
    ];
    for src in &bad {
        assert!(!carries(src), "must not count:\n{src}");
    }
}

#[test]
fn test_CE_004_macro_attribute_names_with_other_characters_never_match() {
    let src = "#[contract(\"c\\\", equation = \"a\")]\nfn real() {}";
    assert!(!carries_contract(src, "c\\", "a", "real"));
    let src = "#[contract(\"c\", equation = \"a\"\")]\nfn real() {}";
    assert!(!carries_contract(src, "c", "a\"", "real"));
    assert!(!carries_contract(
        "#[contract(\"\", equation = \"a\")]\nfn real() {}",
        "",
        "a",
        "real"
    ));
    assert!(!carries_contract(
        &format!("{ATTR}\nfn real() {{}}"),
        "c-v1",
        "a",
        ""
    ));
}

fn planted(source: &str, contract_file: &str, entries: &str) -> tempfile::TempDir {
    planted_with(source, contract_file, &["a", "a-b", "a_b"], entries)
}

fn planted_with(
    source: &str,
    contract_file: &str,
    equations: &[&str],
    entries: &str,
) -> tempfile::TempDir {
    let body: String = equations
        .iter()
        .map(|e| format!("  {e}:\n    formula: x\n"))
        .collect();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("contracts")).unwrap();
    std::fs::create_dir_all(root.join("rash/src")).unwrap();
    std::fs::write(
        root.join("contracts").join(contract_file),
        format!("equations:\n{body}"),
    )
    .unwrap();
    std::fs::write(root.join("rash/src/m.rs"), source).unwrap();
    std::fs::write(
        root.join("contracts/binding.yaml"),
        format!("{HEAD}{entries}"),
    )
    .unwrap();
    dir
}

fn entry(contract: &str, equation: &str, function: &str) -> String {
    format!("- contract: {contract}\n  equation: {equation}\n  status: implemented\n  file: rash/src/m.rs\n  function: {function}\n  module_path: bashrs::m\n")
}

fn pending(contract: &str, equation: &str) -> String {
    format!("- contract: {contract}\n  equation: {equation}\n  status: pending\n  ticket: '#1'\n")
}

fn problems_of(dir: &tempfile::TempDir) -> Vec<String> {
    match check_repo(dir.path()) {
        Verdict::Problems(p) => p,
        other => panic!("expected problems, got {other:?}"),
    }
}

#[test]
fn test_CE_004_macro_build_reports_a_bound_function_without_its_attribute() {
    let entries = format!(
        "{}{}",
        entry("c-v1.yaml", "a", "real"),
        pending("c-v1.yaml", "a-b")
    );
    let planted = |source: &str| planted_with(source, "c-v1.yaml", &["a", "a-b"], &entries);
    for source in [
        "pub fn real() {}\n".to_string(),
        "#[contract(\"c-v1\", equation = \"a-b\")]\npub fn real() {}\n".to_string(),
        format!("{ATTR}\nfn other() {{}}\npub fn real() {{}}\n"),
    ] {
        let dir = planted(&source);
        let found = problems_of(&dir);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(
            found[0].contains("c-v1.yaml#a")
                && found[0].contains("fn real")
                && found[0].contains(ATTR),
            "{found:?}"
        );
    }
    let dir = planted(&format!("{ATTR}\npub fn real() {{}}\n"));
    assert!(matches!(check_repo(dir.path()), Verdict::Bound { .. }));
}

#[test]
fn test_CE_004_macro_build_hands_every_entry_to_the_macro_by_its_key() {
    let entries = format!(
        "{}{}",
        entry("c-v1.yaml", "a", "real"),
        pending("c-v1.yaml", "a-b")
    );
    let source = format!("{ATTR}\nfn real() {{}}\n");
    let dir = planted_with(&source, "c-v1.yaml", &["a", "a-b"], &entries);
    let Verdict::Bound { env, .. } = check_repo(dir.path()) else {
        panic!("planted tree must be bound");
    };
    assert_eq!(
        env,
        [
            ("CONTRACT_C_V1_A".to_string(), "implemented".to_string()),
            ("CONTRACT_C_V1_A_B".to_string(), "pending".to_string()),
        ]
    );
}

#[test]
fn test_CE_004_macro_key_is_the_name_the_macro_reads() {
    let key = |contract: &str, equation: &str| {
        let b = parse_bindings(&format!("{HEAD}{}", pending(contract, equation))).unwrap();
        env_var_name(&b[0])
    };
    assert_eq!(
        key("linter-lexer-context-v1.yaml", "format_escape"),
        provable_contracts_macros::contract_env_key!("linter-lexer-context-v1", "format_escape")
    );
    assert_eq!(
        key("a.b-c.yaml", "x-y"),
        provable_contracts_macros::contract_env_key!("a.b-c", "x-y")
    );
}

#[test]
fn test_CE_004_macro_build_refuses_a_key_that_is_not_a_variable_name_or_is_shared() {
    let source = "#[contract(\"c-v1\", equation = \"a-b\")]\nfn one() {}\n#[contract(\"c-v1\", equation = \"a_b\")]\nfn two() {}\n";
    let shared = format!(
        "{}{}{}",
        pending("c-v1.yaml", "a"),
        entry("c-v1.yaml", "a-b", "one"),
        entry("c-v1.yaml", "a_b", "two")
    );
    let found = problems_of(&planted(source, "c-v1.yaml", &shared));
    // Review round 2 on #1247: each of the two entries is reported, not only the second.
    assert_eq!(found.len(), 2, "{found:?}");
    for label in ["c-v1.yaml#a-b:", "c-v1.yaml#a_b:"] {
        assert!(
            found.iter().any(|p| p.starts_with(label)
                && p.contains("CONTRACT_C_V1_A_B")
                && p.contains("share")),
            "{label} {found:?}"
        );
    }

    let odd = format!(
        "{}{}{}",
        pending("c=v1.yaml", "a"),
        pending("c=v1.yaml", "a-b"),
        pending("c=v1.yaml", "a_b")
    );
    let found = problems_of(&planted("", "c=v1.yaml", &odd));
    assert!(
        found
            .iter()
            .any(|p| p.contains("c=v1.yaml#a") && p.contains("variable name")),
        "{found:?}"
    );
}

#[test]
fn test_CE_004_macro_committed_repository_is_bound_and_keyed() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let Verdict::Bound {
        env,
        implemented,
        pending,
        ..
    } = check_repo(root)
    else {
        panic!("{:?}", check_repo(root));
    };
    // One status pair per entry; condition pairs (CE-4b) come on top.
    let statuses = env
        .iter()
        .filter(|(_, v)| v == "implemented" || v == "pending")
        .count();
    assert_eq!(statuses, implemented + pending);
    assert!(env
        .iter()
        .any(|(k, v)| k == "CONTRACT_ENCODER_ROUNDTRIP_V1_ESCAPE_ROUNDTRIP" && v == "implemented"));
}

/// Review round 2 on #1247: the macro reads `<KEY>_PRE_COUNT`, `<KEY>_PRE_<n>`,
/// `<KEY>_POST_COUNT` and `<KEY>_POST_<n>` as the conditions of `<KEY>`, so an
/// equation whose own key ends that way would be read as another equation's
/// condition. Such a key is refused whether or not the other equation exists.
#[test]
fn test_CE_004_macro_build_refuses_a_key_the_macro_reads_as_a_condition() {
    for reserved in [
        "a_pre_count",
        "a-post-count",
        "a_pre_0",
        "a_post_12",
        "pre_count",
    ] {
        let entries = format!(
            "{}{}",
            pending("c-v1.yaml", "a"),
            pending("c-v1.yaml", reserved)
        );
        let dir = planted_with("", "c-v1.yaml", &["a", reserved], &entries);
        let found = problems_of(&dir);
        assert_eq!(found.len(), 1, "{reserved}: {found:?}");
        assert!(
            found[0].starts_with(&format!("c-v1.yaml#{reserved}:"))
                && found[0].contains("condition"),
            "{reserved}: {found:?}"
        );
    }
    for fine in [
        "a_pre",
        "a_post_x",
        "a_pre_counts",
        "precount",
        "a_pre_1x",
        "pre_",
        "a_post_",
    ] {
        let entries = format!(
            "{}{}",
            pending("c-v1.yaml", "a"),
            pending("c-v1.yaml", fine)
        );
        let dir = planted_with("", "c-v1.yaml", &["a", fine], &entries);
        assert!(
            matches!(check_repo(dir.path()), Verdict::Bound { .. }),
            "{fine}"
        );
    }
}

/// Review round 3 on #1247: contract `BINDING.yaml` with equation `source` has
/// the key `CONTRACT_BINDING_SOURCE`, the marker that tells the macro a
/// registry was handed over. Printing it again with a status would switch the
/// macro's refusal off, so the name is refused in any spelling.
#[test]
fn test_CE_004_macro_build_refuses_the_registry_marker_as_a_key() {
    for (contract, equation) in [
        ("BINDING.yaml", "source"),
        ("bInDiNg.yaml", "SOURCE"),
        ("Binding.yaml", "Source"),
    ] {
        let entries = pending(contract, equation);
        let dir = planted_with("", contract, &[equation], &entries);
        let found = problems_of(&dir);
        assert_eq!(found.len(), 1, "{contract}: {found:?}");
        assert!(
            found[0].contains("CONTRACT_BINDING_SOURCE") && found[0].contains("marker"),
            "{contract}: {found:?}"
        );
    }
    let entries = pending("BINDING.yaml", "sources");
    let dir = planted_with("", "BINDING.yaml", &["sources"], &entries);
    assert!(matches!(check_repo(dir.path()), Verdict::Bound { .. }));
}
