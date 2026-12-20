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
/// file declaring `fn real` with its `#[contract]` attribute (#1235), one script.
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
        "// fn commented(x: u8) {}\n#[contract(\"c-v1\", equation = \"a\")]\npub(crate) fn real<T>(x: T) {}\nfn realistic() {}\n",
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
    "- contract: c-v1.yaml\n  equation: a\n  status: implemented\n  file: rash/src/m.rs\n  function: real\n  module_path: bashrs::m\n";
const B_OK: &str =
    "- contract: c-v1.yaml\n  equation: b\n  status: implemented\n  file: scripts/s.sh\n  notes: the script is the implementation\n";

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
    assert_eq!(
        contract_equations(src).unwrap(),
        ["first", "second_one", "third"]
    );
    assert!(contract_equations("metadata:\n  k: v\n")
        .unwrap()
        .is_empty());
    assert!(contract_equations("equations: {}\n").unwrap().is_empty());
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
        "- contract: c-v1.yaml\n  equation: zzz\n  status: implemented\n  file: scripts/s.sh\n  notes: the script is the implementation\n";
    assert_eq!(planted_problems(&format!("{A_OK}{B_OK}{unknown}")).len(), 1);
    let other_contract =
        "- contract: d-v1.yaml\n  equation: a\n  status: implemented\n  file: scripts/s.sh\n  notes: the script is the implementation\n";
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

    let unparsable = planted(Some("version: 1.0.0\nbindings:\n- {contract: c}\n"));
    assert!(matches!(check_repo(unparsable.path()), Verdict::Problems(p) if p.len() == 1));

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

// Review round 1 on PR #1244 (both lanes at 3f690e9).

#[test]
fn test_CE_003_binding_contract_equations_reads_or_refuses_every_layout() {
    // Layouts it reads: a comment after the key, any consistent indent.
    assert_eq!(
        contract_equations("equations:  # the kernel\n  a:\n    formula: x\n  b: # note\n")
            .unwrap(),
        ["a", "b"]
    );
    assert_eq!(
        contract_equations("equations:\n    a:\n        formula: x\n    b:\n").unwrap(),
        ["a", "b"]
    );
    // Layouts it does not read are refused, never skipped.
    for refused in [
        "equations:\n  \"a\":\n    formula: x\n",
        "equations:\n  'a':\n    formula: x\n",
        "equations:\n  a.b:\n    formula: x\n",
        "equations:\n  a :\n    formula: x\n",
        "equations:\n  a:\n    formula: x\n b:\n",
        "equations:\n\ta:\n",
        "equations: {a: {formula: x}}\n",
        "equations:\n- a\n",
        "\"equations\":\n  a:\n",
        "equations:\n  a:\nequations:\n  b:\n",
        "equations:\n  ? a\n  : x\n",
    ] {
        assert!(contract_equations(refused).is_err(), "{refused:?}");
    }
}

#[test]
fn test_CE_003_binding_declares_fn_reads_rust_tokens_not_lines() {
    for declared in [
        "#[inline] pub fn real() {}",
        "#[no_mangle] pub extern \"C\" fn real() {}",
        "#[cfg(test)] fn real() {}",
        "pub(in crate::m) fn real() {}",
        "pub const unsafe fn real<'a, T: 'a>(x: &'a T) {}",
        "fn real\n    (\n    a: u8,\n) {}",
        "fn other() {} fn real() {}",
        "let c = '\"'; fn real() {}",
        "let c = '\\''; fn real() {}",
        "let s = \"a \\\" b\"; fn real() {}",
        "/* a /* nested */ b */ fn real() {}",
        "let r#fn = 1; fn real() {}",
    ] {
        assert!(declares_fn(declared, "real"), "{declared:?}");
    }
    for not_declared in [
        "/*\nfn real() {}\n*/",
        "/* /* */ fn real() {} */",
        "let s = r#\"\npub fn real() {}\n\"#;",
        "let s = br##\"fn real() {} \"# \"##;",
        "let v = [\n    \"fn real() {}\",\n];",
        "let s = \"\nfn real() {}\n\";",
        "let s = b\"fn real() {}\";",
        "fn realistic() {}",
        "let f: fn(u8) = real;",
        "fn real;",
        "xfn real() {}",
    ] {
        assert!(!declares_fn(not_declared, "real"), "{not_declared:?}");
    }
}

#[cfg(unix)]
#[test]
fn test_CE_003_binding_unreadable_contract_and_escaping_symlink_are_reported() {
    use std::os::unix::fs::symlink;
    let good = format!("{HEAD}{A_OK}{B_OK}");

    let dangling = planted(Some(&good));
    symlink("nowhere", dangling.path().join("contracts/d-v1.yaml")).unwrap();
    match check_repo(dangling.path()) {
        Verdict::Problems(p) => assert!(p.len() == 1 && p[0].contains("d-v1.yaml"), "{p:?}"),
        other => panic!("dangling contract was not reported: {other:?}"),
    }

    let unreadable_layout = planted(Some(&good));
    std::fs::write(
        unreadable_layout.path().join("contracts/e-v1.yaml"),
        "equations:\n  \"q\":\n",
    )
    .unwrap();
    match check_repo(unreadable_layout.path()) {
        Verdict::Problems(p) => assert!(p.len() == 1 && p[0].contains("e-v1.yaml"), "{p:?}"),
        other => panic!("unsupported layout was not reported: {other:?}"),
    }

    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("real.rs"), "fn real() {}\n").unwrap();
    let escaping = planted(None);
    symlink(outside.path(), escaping.path().join("linkdir")).unwrap();
    let entry = "- contract: c-v1.yaml\n  equation: a\n  status: implemented\n  file: linkdir/real.rs\n  function: real\n";
    let bindings = parse_bindings(&format!("{HEAD}{entry}{B_OK}")).unwrap();
    let equations = vec![
        ("c-v1.yaml".to_string(), "a".to_string()),
        ("c-v1.yaml".to_string(), "b".to_string()),
    ];
    let found = problems(escaping.path(), &bindings, &equations);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("outside the repository"), "{found:?}");

    let not_a_dir = tempfile::tempdir().unwrap();
    std::fs::write(not_a_dir.path().join("contracts"), "x").unwrap();
    assert!(matches!(check_repo(not_a_dir.path()), Verdict::Problems(p) if p.len() == 1));
}

#[test]
fn test_CE_003_binding_unquoted_hash_ticket_is_a_yaml_comment_not_a_ticket() {
    let pending = |ticket: &str| {
        format!(
            "- contract: c-v1.yaml\n  equation: a\n  status: pending\n  ticket: {ticket}\n{B_OK}"
        )
    };
    assert!(planted_problems(&pending("'#1225'")).is_empty());
    assert!(planted_problems(&pending("\"#1225\"")).is_empty());
    for bad in ["#1225", "'#0'", "'#012'"] {
        let found = planted_problems(&pending(bad));
        assert_eq!(found.len(), 1, "{bad}: {found:?}");
        assert!(found[0].contains("ticket"), "{bad}: {found:?}");
    }
}

// Review round 2 on PR #1244 (lane 2 at 0912645): layouts of the whole
// document that a YAML reader accepts and the equation reader skipped.
#[test]
fn test_CE_003_binding_contract_equations_refuses_document_layouts_it_cannot_read() {
    let hidden = [
        "equations :\n  z:\n    formula: q\n",
        "  equations:\n    z:\n      formula: q\n",
        "\u{feff}equations:\n  z:\n    formula: q\n",
        "{equations: {z: {formula: q}}}\n",
        "? equations\n: {z: {formula: q}}\n",
        "base: &b\n  equations:\n    z:\n      formula: q\n<<: *b\n",
    ];
    for src in hidden {
        assert!(contract_equations(src).is_err(), "{src:?}");
    }
    // The supported layout still reads, with a document marker and a comment.
    let ok = "---\n# c\nmetadata:\n  equations: not-top-level\nequations:\n  z:\n    formula: q\n";
    assert_eq!(contract_equations(ok).unwrap(), ["z"]);
}

#[test]
fn test_CE_003_binding_planted_contract_with_a_byte_order_mark_fails_the_check() {
    let dir = planted(Some(&format!("{HEAD}{A_OK}{B_OK}")));
    assert!(matches!(check_repo(dir.path()), Verdict::Bound { .. }));
    let bom = "\u{feff}equations:\n  z:\n    formula: q\n";
    std::fs::write(dir.path().join("contracts/d-v1.yaml"), bom).unwrap();
    let Verdict::Problems(found) = check_repo(dir.path()) else {
        panic!("a contract that cannot be read must not pass");
    };
    assert!(
        found.iter().any(|p| p.contains("contracts/d-v1.yaml")),
        "{found:?}"
    );
}

#[cfg(unix)]
#[test]
fn test_CE_003_binding_contract_name_that_is_not_utf8_is_reported() {
    use std::os::unix::ffi::OsStringExt;
    let dir = planted(Some(&format!("{HEAD}{A_OK}{B_OK}")));
    let name = std::ffi::OsString::from_vec(b"bad\xff-v1.yaml".to_vec());
    std::fs::write(dir.path().join("contracts").join(name), "equations: {}\n").unwrap();
    let Verdict::Problems(found) = check_repo(dir.path()) else {
        panic!("a contract name that is not UTF-8 must not be skipped");
    };
    assert!(found.iter().any(|p| p.contains("not UTF-8")), "{found:?}");
}

#[test]
fn test_CE_003_binding_declares_fn_reads_unicode_and_raw_names_and_c_strings() {
    assert!(declares_fn("fn café() {}\n", "café"));
    assert!(!declares_fn("fn café() {}\n", "caf"));
    assert!(declares_fn("pub fn r#match() {}\n", "match"));
    assert!(declares_fn("pub fn r#match() {}\n", "r#match"));
    assert!(!declares_fn("let s = cr#\"x\"; fn real() {}\"#;\n", "real"));
    assert!(!declares_fn("let s = c\"fn real() {}\";\n", "real"));
    assert!(declares_fn("let c = 1; fn real() {}\n", "real"));
}

// Review round 3 on PR #1244 (lane 2 at 3e84160): a document marker, a
// directive, an anchor or a tag hid the equations mapping from the reader.
#[test]
fn test_CE_003_binding_contract_equations_reads_only_plain_top_level_keys() {
    let hidden = [
        "&k equations:\n  z:\n    formula: q\n",
        "!!str equations:\n  z:\n    formula: q\n",
        "---\n  equations:\n    z:\n      formula: q\n",
        "--- # c\n  equations:\n    z: 1\n",
        "%YAML 1.2\n---\n  equations:\n    z:\n      formula: q\n",
        "--- {equations: {z: {formula: q}}}\n",
        "a: 1\n---\nequations:\n  z:\n    formula: q\n",
        "a: 1\n...\nequations:\n  z:\n    formula: q\n",
        "\"equations\":\n  z:\n    formula: q\n",
        "*k :\n  z: 1\n",
    ];
    for src in hidden {
        assert!(contract_equations(src).is_err(), "{src:?}");
    }
    // Plain keys, a leading marker and a list at column 0 still read.
    let ok = "--- # c\nmeta_data-1:\n- equations: no\n- b\nequations: # c\n  z:\n    formula: q\nlast:\n- x\n";
    assert_eq!(contract_equations(ok).unwrap(), ["z"]);
}

#[test]
fn test_CE_003_binding_planted_contract_with_an_anchored_key_fails_the_check() {
    for hidden in [
        "&k equations:\n  z:\n    formula: q\n",
        "---\n  equations:\n    z:\n      formula: q\n",
    ] {
        let dir = planted(Some(&format!("{HEAD}{A_OK}{B_OK}")));
        std::fs::write(dir.path().join("contracts/d-v1.yaml"), hidden).unwrap();
        let Verdict::Problems(found) = check_repo(dir.path()) else {
            panic!("a contract that cannot be read must not pass: {hidden:?}");
        };
        assert!(
            found.iter().any(|p| p.contains("contracts/d-v1.yaml")),
            "{found:?}"
        );
    }
}

// Review round 4 on PR #1244 (lane 2 at 856f029): YAML ends a line at more
// characters than `\n`, so an equation could sit inside what was read as one line.
#[test]
fn test_CE_003_binding_contract_equations_refuses_other_line_breaks_and_duplicates() {
    let hidden = [
        "a: 1\requations:\r  z: 1\r",
        "equations:\n  z: 1\r  w: 2\n",
        "a: 1\u{85}equations:\n  z: 1\n",
        "equations:\n  z: 1\u{2028}  w: 2\n",
        "equations:\n  z: 1\u{2029}  w: 2\n",
        "a: 1\u{c}equations:\n  z: 1\n",
        "equations:\n  z: 1\n\t\n  w: 2\n",
        "equations:\n  z: 1\n  z: 2\n",
    ];
    for src in hidden {
        assert!(contract_equations(src).is_err(), "{src:?}");
    }
    // Windows line ends and a tab inside a value still read.
    let ok = "a: 1\r\nequations:\r\n  z:\r\n    formula: \"q\tr\"\r\n  w: 2\r\n";
    assert_eq!(contract_equations(ok).unwrap(), ["z", "w"]);
}

#[test]
fn test_CE_003_binding_planted_contract_with_a_carriage_return_fails_the_check() {
    let dir = planted(Some(&format!("{HEAD}{A_OK}{B_OK}")));
    let hidden = "equations:\n  z: 1\r  w: 2\n";
    std::fs::write(dir.path().join("contracts/d-v1.yaml"), hidden).unwrap();
    let Verdict::Problems(found) = check_repo(dir.path()) else {
        panic!("a contract that cannot be read must not pass");
    };
    assert!(
        found.iter().any(|p| p.contains("contracts/d-v1.yaml")),
        "{found:?}"
    );
}

// Review round 5 on PR #1244 (lane 2 at c7475a1): a value left open at the end
// of a line (a quote, a flow collection) makes YAML read the next lines as part
// of it, so a line this reader took for a key was not one.
#[test]
fn test_CE_003_binding_contract_equations_refuses_values_left_open_across_lines() {
    let open = [
        "equations:\n  z: 'a\nb: x'\n  w: 1\n",
        "equations:\n  z: \"a\nb: x\"\n  w: 1\n",
        "equations:\n  z:\n    formula: 'a\nb: x'\n  w: 1\n",
        "equations:\n  z:\n    - f: \"a\nb: x\"\n  w: 1\n",
        "a: 'x\nequations:\n  z: 1\n",
        "equations:\n  z: [a,\n  w: 1]\n",
        "equations:\n  z: {a: 1,\n  w: 1}\n",
        "equations:\n  z: \"a\n  w: b\"\n",
        "equations:\n  z: &a 'x\nb: y'\n  w: 1\n",
        "equations:\n  z: 1\n    w: 2\n",
        "equations:\n  z: 1\r",
        "a: 1\r",
        "equations:\u{a0}\n  z: 1\n",
        "equations: \u{a0}\n  z: 1\n",
        "equations:\n  z: 1\n\u{a0}\n  w: 2\n",
    ];
    for src in open {
        assert!(contract_equations(src).is_err(), "{src:?}");
    }
    // Quotes and brackets that close, on their line or on deeper lines, and any
    // text in a block scalar, still read.
    let ok = "m:\n  d: 'one # x\n    b: two'\n  l: [1,\n    2]\na: 'x: y'\nb: [1, \"]\", 'it''s']\nequations:\n  z:\n    formula: \"a \\\" b\"\n    note: |\n      it's \"open [here\n    list:\n      - text: >-\n          don't {stop\n        id: 'k'\n  w: >\n    'x\n";
    assert_eq!(contract_equations(ok).unwrap(), ["z", "w"]);
}

/// The equations a YAML parser reads from a contract.
fn parsed_equations(src: &str) -> Vec<String> {
    #[derive(serde::Deserialize)]
    struct Contract {
        #[serde(default)]
        equations: std::collections::BTreeMap<String, serde::de::IgnoredAny>,
    }
    let doc: Contract = serde_saphyr::from_str(src).unwrap();
    doc.equations.into_keys().collect()
}

// The build reader is not a YAML parser. This test is what holds it to one:
// it runs in the required test job on every committed contract.
#[test]
fn test_CE_003_binding_committed_contracts_read_the_same_as_a_yaml_parser() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../contracts");
    let (mut files, mut equations) = (0, 0);
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap().to_string();
        if !name.ends_with(".yaml") || name == "binding.yaml" {
            continue;
        }
        let src = std::fs::read_to_string(&path).unwrap();
        let mut ours = contract_equations(&src).unwrap_or_else(|e| panic!("{name}: {e}"));
        ours.sort();
        assert_eq!(ours, parsed_equations(&src), "{name}");
        files += 1;
        equations += ours.len();
    }
    assert!(
        files >= 19 && equations >= 37,
        "{files} files, {equations} equations"
    );
}

#[test]
fn test_CE_003_binding_yaml_parser_comparison_reads_real_keys() {
    let src = "a: 1\nequations:\n  z:\n    formula: 'a\n      b: x'\n  w: 1\n";
    assert_eq!(parsed_equations(src), ["w", "z"]);
    assert_eq!(contract_equations(src).unwrap(), ["z", "w"]);
}

// Review round 6 on PR #1244 (lane 2 at 7428c36).
#[test]
fn test_CE_003_binding_contract_equations_refuses_lines_under_an_empty_flow_or_at_mixed_depth() {
    let refused = [
        "equations: {}\n  z: 1\n",
        "equations: {} # none\n  z: 1\n",
        "equations:\n  z: |\n    a\n   b: 1\n  w: 1\n",
        "equations:\n  z:\n     a: 1\n   w: 2\n",
        "equations:\n  z: >\n      a\n    b\n  w: 1\n",
    ];
    for src in refused {
        assert!(contract_equations(src).is_err(), "{src:?}");
    }
    let read = [
        ("equations: {}\nnotes:\n  z: 1\n", vec![]),
        (
            "equations:\n  z: |\n    a\n      b\n    c\n  w: 1\n",
            vec!["z", "w"],
        ),
        (
            "equations:\n  z:\n    a: 1\n    b:\n      c: 2\n    d: 3\n  w: 1\n",
            vec!["z", "w"],
        ),
    ];
    for (src, want) in read {
        assert_eq!(contract_equations(src).unwrap(), want, "{src:?}");
    }
}

// Review round 7 on PR #1244 (lane 2 at 1f01236).
#[test]
fn test_CE_003_binding_contract_equations_checks_the_depth_of_lines_that_start_with_a_hash() {
    let refused = [
        "equations:\n  z: 'a\n    # b'\n  w: 1\n",
        "equations:\n  z: 1\n    # note\n  w: 1\n",
        "equations:\n  z: |\n    # text\n   b: 1\n  w: 1\n",
        "equations:\n  z: |\n    text\n   # b\n  w: 1\n",
    ];
    for src in refused {
        assert!(contract_equations(src).is_err(), "{src:?}");
    }
    let read = [
        "# top\nequations:\n  # first\n  z: 1\n  # between\n  w: |\n    # text\n    more\n# end\n",
        "equations:\n    # deeper than the keys, before the first one\n  z:\n    a: 1\n    # under z\n  w: 1\n",
    ];
    for src in read {
        assert_eq!(contract_equations(src).unwrap(), ["z", "w"], "{src:?}");
    }
}

// ------------------------------------------------------------------ #1254
// `pv validate` refuses an implemented entry that names neither a
// `module_path`+`function` nor `notes`. The build refuses the same entries, and
// holds `module_path` to the entry's `file` so the two cannot drift apart.

const A_NO_MODULE: &str =
    "- contract: c-v1.yaml\n  equation: a\n  status: implemented\n  file: rash/src/m.rs\n  function: real\n";
const B_NO_NOTES: &str =
    "- contract: c-v1.yaml\n  equation: b\n  status: implemented\n  file: scripts/s.sh\n";

#[test]
fn test_BIND_002_implemented_function_without_module_path_is_reported() {
    let found = planted_problems(&format!("{A_NO_MODULE}{B_OK}"));
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("module_path"), "{found:?}");
    let null = format!("{A_NO_MODULE}  module_path:\n{B_OK}");
    assert_eq!(planted_problems(&null).len(), 1);
}

#[test]
fn test_BIND_003_module_path_must_match_the_file() {
    for bad in [
        "bashrs::other",
        "bashrs::m::extra",
        "m",
        "bashrs",
        "::m",
        "Bashrs::m",
        "bashrs:m",
        "bashrs::m::",
    ] {
        let entry = format!("{A_NO_MODULE}  module_path: '{bad}'\n{B_OK}");
        let found = planted_problems(&entry);
        assert_eq!(found.len(), 1, "{bad}: {found:?}");
        assert!(found[0].contains("module_path"), "{bad}: {found:?}");
    }
    for good in ["bashrs::m", "some_crate2::m"] {
        let entry = format!("{A_NO_MODULE}  module_path: {good}\n{B_OK}");
        assert_eq!(planted_problems(&entry), Vec::<String>::new(), "{good}");
    }
}

#[test]
fn test_BIND_003_module_path_drops_mod_lib_and_main() {
    use binding_check::module_tail;
    assert_eq!(module_tail("rash/src/a/b.rs"), ["a", "b"]);
    assert_eq!(module_tail("rash/src/a/mod.rs"), ["a"]);
    assert_eq!(module_tail("rash/src/lib.rs"), Vec::<String>::new());
    assert_eq!(module_tail("src/main.rs"), Vec::<String>::new());
    assert_eq!(module_tail("bashrs-oracle/src/triage.rs"), ["triage"]);
    assert_eq!(module_tail("rash/tests/t.rs"), ["t"]);
    // Only the file name is dropped: a directory called `main`, `mod` or `lib`
    // is a module like any other.
    assert_eq!(module_tail("rash/src/a/main/b.rs"), ["a", "main", "b"]);
    assert_eq!(module_tail("rash/src/lib/mod/x.rs"), ["lib", "mod", "x"]);
    assert_eq!(module_tail("rash/src/a/lib/mod.rs"), ["a", "lib"]);
}

#[test]
fn test_BIND_004_implemented_entry_without_function_needs_notes() {
    let found = planted_problems(&format!("{A_OK}{B_NO_NOTES}"));
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("notes"), "{found:?}");
    for blank in ["  notes:\n", "  notes: ''\n", "  notes: '   '\n"] {
        let found = planted_problems(&format!("{A_OK}{B_NO_NOTES}{blank}"));
        assert_eq!(found.len(), 1, "{blank:?}: {found:?}");
    }
}

#[test]
fn test_BIND_005_committed_registry_has_no_problem() {
    match check_repo(repo_root()) {
        Verdict::Bound { implemented, .. } => assert!(implemented >= 35),
        other => panic!("{other:?}"),
    }
}

#[test]
fn test_BIND_003_crate_root_module_path_has_no_trailing_separator() {
    let root = "- contract: c-v1.yaml\n  equation: a\n  status: implemented\n  file: rash/src/lib.rs\n  function: real\n";
    let dir = planted(None);
    std::fs::write(
        dir.path().join("rash/src/lib.rs"),
        "#[contract(\"c-v1\", equation = \"a\")]\npub fn real() {}\n",
    )
    .unwrap();
    let equations = vec![
        ("c-v1.yaml".to_string(), "a".to_string()),
        ("c-v1.yaml".to_string(), "b".to_string()),
    ];
    for (path, count) in [("bashrs", 0), ("'bashrs::'", 1), ("'bashrs::lib'", 1)] {
        let text = format!("{HEAD}{root}  module_path: {path}\n{B_OK}");
        let bindings = parse_bindings(&text).expect("parses");
        let found = problems(dir.path(), &bindings, &equations);
        assert_eq!(found.len(), count, "{path}: {found:?}");
    }
}
