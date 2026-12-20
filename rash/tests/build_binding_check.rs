//! CE-3 (#1234): `contracts/binding.yaml` binds every contract equation, and
//! `build.rs` fails the build when it does not.
//!
//! Contract: `.pmat-work/1234/contract.json`. These tests include the same
//! files `build.rs` includes and run the same functions.
#![allow(non_snake_case, clippy::unwrap_used, clippy::expect_used, dead_code)]

#[path = "../build_support/binding_check.rs"]
mod binding_check;
#[path = "../build_support/binding_yaml.rs"]
mod binding_yaml;

use binding_check::{check_repo, contract_equations, declares_fn, problems, Verdict};
use binding_yaml::parse_bindings;
use std::path::Path;

fn repo_root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap()
}

/// A planted repository: one contract with equations `a` and `b`, one source
/// file declaring `fn real`, one script.
fn planted(binding: Option<&str>) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("contracts/work")).unwrap();
    std::fs::create_dir_all(root.join("rash/src")).unwrap();
    std::fs::create_dir_all(root.join("scripts")).unwrap();
    std::fs::write(
        root.join("contracts/c-v1.yaml"),
        "metadata:\n  version: 1.0.0\nequations:\n  a:\n    formula: x\n    invariants:\n    - y\n  b:\n    formula: >-\n      long\nproof_obligations:\n- type: invariant\n",
    )
    .unwrap();
    std::fs::write(
        root.join("contracts/work/ticket.yaml"),
        "equations:\n  ignored:\n    formula: x\n",
    )
    .unwrap();
    std::fs::write(
        root.join("rash/src/m.rs"),
        "// fn commented(x: u8) {}\npub(crate) fn real<T>(x: T) {}\nfn realistic() {}\n",
    )
    .unwrap();
    std::fs::write(root.join("scripts/s.sh"), "#!/bin/sh\n").unwrap();
    if let Some(b) = binding {
        std::fs::write(root.join("contracts/binding.yaml"), b).unwrap();
    }
    dir
}

const HEAD: &str = "version: 1.0.0\ntarget_crate: bashrs\nbindings:\n";
const A_OK: &str =
    "- contract: c-v1.yaml\n  equation: a\n  status: implemented\n  file: rash/src/m.rs\n  function: real\n";
const B_OK: &str =
    "- contract: c-v1.yaml\n  equation: b\n  status: implemented\n  file: scripts/s.sh\n";

fn planted_problems(entries: &str) -> Vec<String> {
    let dir = planted(None);
    let bindings = parse_bindings(&format!("{HEAD}{entries}")).expect("planted binding parses");
    let equations = vec![
        ("c-v1.yaml".to_string(), "a".to_string()),
        ("c-v1.yaml".to_string(), "b".to_string()),
    ];
    problems(dir.path(), &bindings, &equations)
}

#[test]
fn test_CE_003_binding_contract_equations_reads_only_the_equations_mapping() {
    let src = "metadata:\n  a_key:\n    x: 1\nequations:\n  first:\n    formula: x\n    nested:\n      deeper:\n        k: v\n  second_one:\n    formula: y\n\n  # comment\n  third: \nproof_obligations:\n  not_an_equation:\n    k: v\n";
    assert_eq!(contract_equations(src), ["first", "second_one", "third"]);
    assert!(contract_equations("metadata:\n  k: v\n").is_empty());
    assert!(contract_equations("equations: {}\n").is_empty());
}

#[test]
fn test_CE_003_binding_declares_fn_matches_whole_names_outside_comments() {
    let src = "// fn commented(x: u8) {}\npub(crate) fn real<T>(x: T) {}\n    pub async fn spaced (a: u8) {}\nfn realistic() {}\n";
    assert!(declares_fn(src, "real"));
    assert!(declares_fn(src, "realistic"));
    assert!(declares_fn(src, "spaced"));
    assert!(!declares_fn(src, "commented"));
    assert!(!declares_fn(src, "rea"));
    assert!(!declares_fn(src, "missing"));
    assert!(!declares_fn(src, ""));
    assert!(!declares_fn("let s = \"fn quoted(\";\n", "quoted"));
}

#[test]
fn test_CE_003_binding_complete_planted_binding_has_no_problem() {
    assert_eq!(
        planted_problems(&format!("{A_OK}{B_OK}")),
        Vec::<String>::new()
    );
}

#[test]
fn test_CE_003_binding_missing_unknown_and_duplicate_pairs_are_reported() {
    assert_eq!(planted_problems(A_OK).len(), 1, "missing b");
    let unknown =
        "- contract: c-v1.yaml\n  equation: zzz\n  status: implemented\n  file: scripts/s.sh\n";
    assert_eq!(planted_problems(&format!("{A_OK}{B_OK}{unknown}")).len(), 1);
    let other_contract =
        "- contract: d-v1.yaml\n  equation: a\n  status: implemented\n  file: scripts/s.sh\n";
    assert_eq!(
        planted_problems(&format!("{A_OK}{B_OK}{other_contract}")).len(),
        1
    );
    assert_eq!(planted_problems(&format!("{A_OK}{B_OK}{B_OK}")).len(), 1);
    assert_eq!(planted_problems("").len(), 2);
}

#[test]
fn test_CE_003_binding_wrong_status_is_reported() {
    for status in [
        "partial",
        "not_implemented",
        "Implemented",
        "done",
        "implemented ",
    ] {
        let a = A_OK.replace("status: implemented", &format!("status: '{status}'"));
        assert_eq!(planted_problems(&format!("{a}{B_OK}")).len(), 1, "{status}");
    }
}

#[test]
fn test_CE_003_binding_implemented_entry_must_point_at_real_code() {
    let cases = [
        (
            "no file",
            "- contract: c-v1.yaml\n  equation: a\n  status: implemented\n  function: real\n"
                .to_string(),
        ),
        (
            "missing file",
            A_OK.replace("rash/src/m.rs", "rash/src/gone.rs"),
        ),
        ("directory", A_OK.replace("rash/src/m.rs", "rash/src")),
        (
            "function not declared",
            A_OK.replace("function: real", "function: rea"),
        ),
        (
            "function only in a comment",
            A_OK.replace("function: real", "function: commented"),
        ),
        (
            "src file with no function",
            A_OK.replace("  function: real\n", ""),
        ),
        (
            "parent escape",
            A_OK.replace("rash/src/m.rs", "rash/src/../src/m.rs"),
        ),
        ("empty file key", A_OK.replace("rash/src/m.rs", "''")),
        (
            "function in a script",
            B_OK.to_string() + "  function: real\n",
        ),
    ];
    for (name, a) in cases {
        let entries = if name == "function in a script" {
            format!("{A_OK}{a}")
        } else {
            format!("{a}{B_OK}")
        };
        assert_eq!(planted_problems(&entries).len(), 1, "{name}");
    }
    let dir = planted(None);
    let absolute = dir.path().join("rash/src/m.rs");
    let a = A_OK.replace("rash/src/m.rs", absolute.to_str().unwrap());
    assert_eq!(
        planted_problems(&format!("{a}{B_OK}")).len(),
        1,
        "absolute path"
    );
}

#[test]
fn test_CE_003_binding_pending_entry_needs_a_ticket_and_no_function() {
    let pending = |tail: &str| {
        format!("- contract: c-v1.yaml\n  equation: a\n  status: pending\n{tail}{B_OK}")
    };
    assert!(planted_problems(&pending("  ticket: '#1225'\n")).is_empty());
    for tail in [
        "",
        "  ticket: '1225'\n",
        "  ticket: '#'\n",
        "  ticket: '#12a'\n",
        "  ticket: 'later'\n",
        "  ticket: '#1225'\n  function: real\n",
    ] {
        assert_eq!(planted_problems(&pending(tail)).len(), 1, "{tail:?}");
    }
}

#[test]
fn test_CE_003_binding_check_repo_skips_only_without_a_contracts_directory() {
    let empty = tempfile::tempdir().unwrap();
    assert_eq!(check_repo(empty.path()), Verdict::NotARepository);

    let no_binding = planted(None);
    assert!(matches!(check_repo(no_binding.path()), Verdict::Problems(p) if p.len() == 1));

    let unreadable = planted(Some("version: 1.0.0\nbindings:\n- {contract: c}\n"));
    assert!(matches!(check_repo(unreadable.path()), Verdict::Problems(p) if p.len() == 1));

    let good = planted(Some(&format!("{HEAD}{A_OK}{B_OK}")));
    assert!(matches!(
        check_repo(good.path()),
        Verdict::Bound {
            implemented: 2,
            pending: 0,
            ..
        }
    ));

    let stale = planted(Some(&format!("{HEAD}{A_OK}")));
    assert!(matches!(check_repo(stale.path()), Verdict::Problems(p) if p.len() == 1));
}

#[test]
fn test_CE_003_binding_committed_binding_covers_every_committed_equation() {
    match check_repo(repo_root()) {
        Verdict::Bound {
            implemented,
            pending,
            ..
        } => {
            assert!(implemented >= 30, "only {implemented} implemented");
            assert!(pending <= 5, "{pending} pending");
        }
        other => panic!("contracts/binding.yaml is not clean: {other:#?}"),
    }
}
