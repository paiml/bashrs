//! Falsification tests for `contracts/lint-triage-v1.yaml` (GH-1222, GH-1223, GH-1224).
//!
//! Only the claims marked `status: enforced` in the contract are tested here.
//! Pending claims (F-LT-011..014) have no test yet and prove nothing.
#![allow(
    non_snake_case,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing
)]

use bashrs_oracle::triage::{idx, DiagnosticFeatures, DiagnosticInput, FileKind};
use proptest::prelude::*;

fn at<'a>(code: &'a str, line: usize, col: usize, source: &'a str) -> DiagnosticInput<'a> {
    DiagnosticInput {
        code,
        severity: 2,
        start_line: line,
        start_col: col,
        end_line: line,
        end_col: col + 4,
        source,
        file_kind: FileKind::Shell,
        neighbour_codes: &[],
    }
}

fn file_kind() -> impl Strategy<Value = FileKind> {
    prop_oneof![
        Just(FileKind::Shell),
        Just(FileKind::Makefile),
        Just(FileKind::Dockerfile),
    ]
}

/// Shell-flavoured text: quotes, substitutions, heredocs and non-ASCII are all likely.
fn shellish() -> impl Strategy<Value = String> {
    prop::collection::vec(
        prop_oneof![
            Just("\"".to_string()),
            Just("'".to_string()),
            Just("$(".to_string()),
            Just("$((".to_string()),
            Just("))".to_string()),
            Just(")".to_string()),
            Just("${".to_string()),
            Just("}".to_string()),
            Just("\\".to_string()),
            Just("#".to_string()),
            Just("\n".to_string()),
            Just("<<EOF\n".to_string()),
            Just("EOF\n".to_string()),
            Just("x=1\n".to_string()),
            Just("$x".to_string()),
            Just(" ".to_string()),
            Just("\t".to_string()),
            Just("é".to_string()),
            Just("# shellcheck disable=SC2086\n".to_string()),
            "[ -~]{0,6}",
            any::<char>().prop_map(|c| c.to_string()),
        ],
        0..40,
    )
    .prop_map(|parts| parts.concat())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    /// F-LT-001, F-LT-002, F-LT-003: deterministic, bounded, total.
    #[test]
    fn test_LT_001_002_003_deterministic_bounded_total(
        source in shellish(),
        code in "[A-Za-z]{0,7}[0-9]{0,6}",
        severity in any::<u8>(),
        start_line in prop_oneof![0usize..12, any::<usize>()],
        start_col in prop_oneof![0usize..40, any::<usize>()],
        end_line in prop_oneof![0usize..12, any::<usize>()],
        end_col in prop_oneof![0usize..40, any::<usize>()],
        kind in file_kind(),
        neighbours in prop::collection::vec("[A-Z]{0,6}[0-9]{0,5}", 0..12),
    ) {
        let refs: Vec<&str> = neighbours.iter().map(String::as_str).collect();
        let input = DiagnosticInput {
            code: &code,
            severity,
            start_line,
            start_col,
            end_line,
            end_col,
            source: &source,
            file_kind: kind,
            neighbour_codes: &refs,
        };
        let a = DiagnosticFeatures::extract(&input);
        let b = DiagnosticFeatures::extract(&input);
        prop_assert_eq!(a.features.len(), DiagnosticFeatures::SIZE);
        for (i, (x, y)) in a.features.iter().zip(b.features.iter()).enumerate() {
            prop_assert_eq!(x.to_bits(), y.to_bits(), "feature {} not deterministic", i);
            prop_assert!(x.is_finite(), "feature {} not finite: {}", i, x);
            prop_assert!((0.0..=1.0).contains(x), "feature {} out of [0,1]: {}", i, x);
        }
    }
}

#[test]
fn test_LT_003_edge_spans_do_not_panic() {
    let source = "echo \"$x\"\nécho 'ü'\n";
    for (sl, sc, el, ec) in [
        (0, 0, 0, 0),
        (1, 1, 1, 1),
        (2, 9, 1, 1),
        (99, 99, 99, 99),
        (usize::MAX, usize::MAX, usize::MAX, usize::MAX),
        (1, usize::MAX, 2, 0),
    ] {
        let input = DiagnosticInput {
            code: "SC2086",
            severity: 255,
            start_line: sl,
            start_col: sc,
            end_line: el,
            end_col: ec,
            source,
            file_kind: FileKind::Shell,
            neighbour_codes: &[],
        };
        let f = DiagnosticFeatures::extract(&input);
        assert!(f.features.iter().all(|x| (0.0..=1.0).contains(x)));
    }
    let empty = DiagnosticFeatures::extract(&at("", 1, 1, ""));
    assert!(empty.features.iter().all(|x| (0.0..=1.0).contains(x)));
}

/// The quoting features of the bare-code reference point are all zero.
const CONTEXT: [usize; 8] = [
    idx::IN_DOUBLE_QUOTES,
    idx::IN_SINGLE_QUOTES,
    idx::IN_COMMENT,
    idx::IN_COMMAND_SUBST,
    idx::IN_ARITHMETIC,
    idx::IN_HEREDOC,
    idx::DISABLE_DIRECTIVE,
    idx::LITERAL_VARIABLE,
];

fn only(features: &DiagnosticFeatures, expected: &[usize]) {
    for i in CONTEXT {
        let want = if expected.contains(&i) { 1.0 } else { 0.0 };
        assert_eq!(features.features[i], want, "context feature {i}");
    }
}

/// F-LT-004: each context flips its own feature and no other context feature.
#[test]
fn test_LT_004_context_features_discriminate() {
    // `$x` sits at column 6 in every single-line case below.
    only(
        &DiagnosticFeatures::extract(&at("SC2086", 1, 6, "echo $x\n")),
        &[],
    );
    only(
        &DiagnosticFeatures::extract(&at("SC2086", 1, 7, "echo \"$x\"\n")),
        &[idx::IN_DOUBLE_QUOTES],
    );
    only(
        &DiagnosticFeatures::extract(&at("SC2086", 1, 7, "echo '$x'\n")),
        &[idx::IN_SINGLE_QUOTES],
    );
    only(
        &DiagnosticFeatures::extract(&at("SC2086", 1, 8, "true # $x\n")),
        &[idx::IN_COMMENT],
    );
    only(
        &DiagnosticFeatures::extract(&at("SC2086", 1, 8, "y=$(ls $x)\n")),
        &[idx::IN_COMMAND_SUBST],
    );
    only(
        &DiagnosticFeatures::extract(&at("SC2086", 1, 7, "y=$(( $x + 1 ))\n")),
        &[idx::IN_ARITHMETIC],
    );
    only(
        &DiagnosticFeatures::extract(&at("SC2086", 2, 1, "cat <<EOF\n$x\nEOF\n")),
        &[idx::IN_HEREDOC],
    );
    only(
        &DiagnosticFeatures::extract(&at(
            "SC2086",
            3,
            6,
            "# shellcheck disable=SC2086\necho $y\necho $x\n",
        )),
        &[idx::DISABLE_DIRECTIVE],
    );
    only(
        &DiagnosticFeatures::extract(&at("SC2086", 2, 6, "x=/tmp/out\necho $x\n")),
        &[idx::LITERAL_VARIABLE],
    );
}

/// F-LT-005: the model stays out of the default and WASM builds.
#[test]
fn test_LT_005_dependency_direction() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let oracle = std::fs::read_to_string(root.join("Cargo.toml")).unwrap();
    for line in oracle.lines() {
        let l = line.trim_start();
        assert!(
            !(l.starts_with("bashrs =")
                || l.starts_with("bashrs=")
                || l.starts_with("[dependencies.bashrs]")),
            "bashrs-oracle must not depend on bashrs: {line}"
        );
    }
    // The packaged crate ships without its sibling; the repository always has it.
    let Ok(rash) = std::fs::read_to_string(root.join("../rash/Cargo.toml")) else {
        assert!(
            !root.join("../contracts").exists(),
            "in the repository rash/Cargo.toml must be readable"
        );
        return;
    };
    let default = rash
        .lines()
        .find(|l| l.trim_start().starts_with("default ="))
        .expect("rash/Cargo.toml has a default feature line");
    assert!(
        !default.contains("\"oracle\""),
        "oracle must not be a default feature: {default}"
    );
    assert!(
        rash.lines()
            .any(|l| l.trim_start().starts_with("oracle = [\"bashrs-oracle\"]")),
        "the oracle feature must exist and gate bashrs-oracle"
    );
}

// ---------------------------------------------------------------------------
// Label pipeline (GH-1224): F-LT-010, F-LT-015..F-LT-018
// ---------------------------------------------------------------------------

mod labels {
    use bashrs_oracle::triage::FileKind;
    use bashrs_oracle::triage_labels::{
        build_rows, clean_corpus_label, finalize, mutation_label, script_hash, shellcheck_label,
        split_of_hash, to_jsonl, Finding, Label, MutationClass, ShellcheckFinding, Source, Split,
        TriageRow,
    };
    use bashrs_oracle::triage_sources::{
        fix_history_row, parse_fix_history, parse_wild_manifest, FixOutcome, DEFAULT_FIX_HISTORY,
        DEFAULT_WILD_MANIFEST,
    };
    use proptest::prelude::*;
    use std::collections::{BTreeMap, BTreeSet};

    fn finding(code: &str, line: usize) -> Finding {
        Finding {
            code: code.to_string(),
            severity: "warning".to_string(),
            start_line: line,
            start_col: 1,
            end_line: line,
            end_col: 4,
        }
    }

    fn any_source() -> impl Strategy<Value = Source> {
        prop::sample::select(Source::ALL.to_vec())
    }

    fn rows_for(script: &str, source: Source) -> Vec<TriageRow> {
        let findings = [finding("SC2086", 1), finding("DET002", 2)];
        let label = |_: &Finding| {
            Some(Label {
                value: 0,
                rule: "clean_corpus",
            })
        };
        build_rows(script, FileKind::Shell, source, &findings, &label)
    }

    proptest! {
        /// F-LT-010: one split per script hash, whatever the sources; a wild
        /// script is test for every source; otherwise the split is the hash rule.
        #[test]
        fn test_LT_010_no_hash_in_two_splits(
            scripts in prop::collection::vec(("[ -~]{0,12}", any_source()), 1..24)
        ) {
            let mut rows = Vec::new();
            for (text, source) in &scripts {
                rows.extend(rows_for(text, *source));
            }
            let wild: BTreeSet<String> = scripts
                .iter()
                .filter(|(_, s)| *s == Source::Wild)
                .map(|(t, _)| script_hash(t))
                .collect();
            let out = finalize(rows).unwrap();
            let mut seen: BTreeMap<&str, Split> = BTreeMap::new();
            for row in &out {
                let prior = seen.insert(row.script_hash.as_str(), row.split);
                prop_assert!(prior.is_none() || prior == Some(row.split));
                if wild.contains(&row.script_hash) {
                    prop_assert_eq!(row.split, Split::Test);
                } else {
                    prop_assert_eq!(row.split, split_of_hash(&row.script_hash));
                }
            }
        }

        /// F-LT-015: the file is a function of the set of rows, not of their order.
        #[test]
        fn test_LT_015_export_ignores_input_order(
            scripts in prop::collection::vec(("[ -~]{0,12}", any_source()), 1..16)
        ) {
            let mut rows = Vec::new();
            for (text, source) in &scripts {
                rows.extend(rows_for(text, *source));
            }
            let mut reversed = rows.clone();
            reversed.reverse();
            let a = to_jsonl(&finalize(rows).unwrap()).unwrap();
            let b = to_jsonl(&finalize(reversed).unwrap()).unwrap();
            prop_assert_eq!(a, b);
        }
    }

    /// F-LT-016: each label function returns only its documented (value, rule) pairs.
    #[test]
    fn test_LT_016_label_rules_are_a_closed_set() {
        let sc = |code: &str, line: usize| ShellcheckFinding {
            code: code.to_string(),
            line,
        };
        let clean = clean_corpus_label(&finding("SC2086", 3)).unwrap();
        assert_eq!((clean.value, clean.rule), (0, "clean_corpus"));

        let hit = mutation_label(MutationClass::NonDeterministic, &finding("DET002", 1)).unwrap();
        assert_eq!((hit.value, hit.rule), (1, "mutation_class_match"));
        assert!(mutation_label(MutationClass::NonDeterministic, &finding("SC2086", 1)).is_none());
        assert!(mutation_label(MutationClass::NeedsQuoting, &finding("SC2086", 1)).is_some());
        assert!(mutation_label(MutationClass::NeedsQuoting, &finding("SC2046", 1)).is_none());
        assert!(mutation_label(MutationClass::Unsafe, &finding("SEC003", 1)).is_some());
        assert!(mutation_label(MutationClass::NonIdempotent, &finding("IDEM001", 1)).is_some());

        let f = finding("SC2086", 4);
        let agree = shellcheck_label(&f, Some(&[sc("SC2086", 4)])).unwrap();
        assert_eq!((agree.value, agree.rule), (1, "shellcheck_agrees"));
        let silent = shellcheck_label(&f, Some(&[sc("SC2046", 4)])).unwrap();
        assert_eq!((silent.value, silent.rule), (0, "shellcheck_silent"));
        assert!(
            shellcheck_label(&f, Some(&[sc("SC2086", 9)])).is_none(),
            "same code, other line"
        );
        assert!(
            shellcheck_label(&f, None).is_none(),
            "shellcheck did not run"
        );
        assert!(
            shellcheck_label(&finding("DET002", 4), Some(&[])).is_none(),
            "not an SC code"
        );
    }

    /// F-LT-017: the wild manifest is references only, pinned, licensed, and big enough.
    #[test]
    fn test_LT_017_wild_manifest_is_pinned_references_only() {
        let entries = parse_wild_manifest(DEFAULT_WILD_MANIFEST).unwrap();
        assert!(entries.len() >= 20, "{} entries", entries.len());
        for e in &entries {
            assert_eq!(e.commit.len(), 40);
            assert_eq!(e.sha256.len(), 64);
            assert!(
                ["MIT", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause"].contains(&e.licence.as_str())
            );
        }
        let line = |licence: &str| {
            format!(
                "https://github.com/o/r\t{}\ta.sh\t{licence}\t{}\n",
                "a".repeat(40),
                "b".repeat(64)
            )
        };
        assert!(parse_wild_manifest(&line("MIT")).is_ok());
        for bad in ["GPL-3.0-only", "AGPL-3.0", "NOASSERTION", "Unlicense", ""] {
            assert!(parse_wild_manifest(&line(bad)).is_err(), "{bad}");
        }
    }

    /// F-LT-018: the fix-history seed is large enough and cites real issue numbers.
    #[test]
    fn test_LT_018_fix_history_seed_is_traceable() {
        let rows = parse_fix_history(DEFAULT_FIX_HISTORY).unwrap();
        assert!(rows.len() >= 20, "{} rows", rows.len());
        assert!(rows.iter().all(|r| r.issue >= 1));
        let issues: BTreeSet<u64> = rows.iter().map(|r| r.issue).collect();
        assert!(issues.len() >= 10, "{} distinct issues", issues.len());
        assert!(rows.iter().any(|r| r.label == 0) && rows.iter().any(|r| r.label == 1));
        // A fixed false positive whose diagnostic is still raised is dropped, not emitted.
        let fp = rows.iter().find(|r| r.label == 0).unwrap();
        let still_raised = [finding(&fp.code, fp.line)];
        assert_eq!(fix_history_row(fp, &still_raised), FixOutcome::Contradicted);
        assert!(matches!(fix_history_row(fp, &[]), FixOutcome::Row(_)));
    }
}
