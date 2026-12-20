#![allow(
    non_snake_case,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::float_cmp
)]

use super::*;
use proptest::prelude::*;

fn finding(code: &str, line: usize, col: usize) -> Finding {
    Finding {
        code: code.to_string(),
        severity: "warning".to_string(),
        start_line: line,
        start_col: col,
        end_line: line,
        end_col: col + 4,
    }
}

const SCRIPT: &str = "#!/bin/sh\necho $x\nls $y\n";

fn row(source: Source, f: &Finding, label: Label) -> TriageRow {
    make_row(SCRIPT, FileKind::Shell, source, f, &[], label)
}

fn zero() -> Label {
    Label {
        value: 0,
        rule: "clean_corpus",
    }
}

// LABEL-001 ---------------------------------------------------------------

#[test]
fn test_LABEL_001_row_fields_and_order() {
    let r = row(Source::Corpus, &finding("SC2086", 2, 6), zero());
    let json = row_json(&r).unwrap();
    let value: serde_json::Value = serde_json::from_str(&json).unwrap();
    let object = value.as_object().unwrap();
    assert_eq!(object.len(), 13);
    let mut at = 0;
    for key in [
        "script_hash",
        "source",
        "code",
        "severity",
        "start_line",
        "start_col",
        "end_line",
        "end_col",
        "file_kind",
        "features",
        "label",
        "label_rule",
        "split",
    ] {
        let found = json[at..]
            .find(&format!("\"{key}\":"))
            .unwrap_or_else(|| panic!("{key} out of order in {json}"));
        at += found;
    }
    assert_eq!(object["source"], "corpus");
    assert_eq!(object["file_kind"], "shell");
    assert_eq!(object["severity"], "warning");
    assert_eq!(object["label"], 0);
    assert_eq!(object["label_rule"], "clean_corpus");
    let hash = object["script_hash"].as_str().unwrap();
    assert_eq!(hash.len(), 64);
    assert!(hash
        .bytes()
        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()));
    let features = object["features"].as_array().unwrap();
    assert_eq!(features.len(), 32);
    assert!(features
        .iter()
        .all(|f| (0.0..=1.0).contains(&f.as_f64().unwrap())));
}

#[test]
fn test_LABEL_001_source_names() {
    let names: Vec<_> = Source::ALL.iter().map(|s| s.name()).collect();
    assert_eq!(
        names,
        [
            "corpus",
            "mutation",
            "shellcheck_diff",
            "fix_history",
            "wild"
        ]
    );
    for s in Source::ALL {
        assert_eq!(
            serde_json::to_string(&s).unwrap(),
            format!("\"{}\"", s.name())
        );
    }
    for s in Split::ALL {
        assert_eq!(
            serde_json::to_string(&s).unwrap(),
            format!("\"{}\"", s.name())
        );
    }
}

#[test]
fn test_LABEL_001_script_hash_is_sha256_of_the_text() {
    assert_eq!(
        script_hash(""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        script_hash("abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

#[test]
fn test_LABEL_001_features_match_the_extractor() {
    let f = finding("SC2086", 2, 6);
    let r = make_row(
        SCRIPT,
        FileKind::Shell,
        Source::Corpus,
        &f,
        &["SC2034"],
        zero(),
    );
    let expected = DiagnosticFeatures::extract(&DiagnosticInput {
        code: "SC2086",
        severity: 2,
        start_line: 2,
        start_col: 6,
        end_line: 2,
        end_col: 10,
        source: SCRIPT,
        file_kind: FileKind::Shell,
        neighbour_codes: &["SC2034"],
    });
    assert_eq!(r.features, expected.features);
}

#[test]
fn test_LABEL_001_severity_ordinal_mapping() {
    let got: Vec<_> = ["info", "note", "perf", "risk", "warning", "error", "other"]
        .iter()
        .map(|n| severity_ordinal(n))
        .collect();
    assert_eq!(got, [0, 0, 1, 1, 2, 3, 0]);
}

#[test]
fn test_LABEL_001_neighbours_come_from_every_finding_on_the_line() {
    let all = [
        finding("SC2086", 2, 6),
        finding("SC2046", 2, 9),
        finding("SC2034", 3, 1),
    ];
    assert_eq!(neighbour_codes(&all, 0), ["SC2046"]);
    assert_eq!(neighbour_codes(&all, 2), Vec::<&str>::new());
    // Rows are built for the accepted findings only; neighbours still see the rest.
    let only_first = |f: &Finding| (f.code == "SC2086").then_some(zero());
    let rows = build_rows(SCRIPT, FileKind::Shell, Source::Corpus, &all, &only_first);
    assert_eq!(rows.len(), 1);
    let alone = row(Source::Corpus, &all[0], zero());
    assert_ne!(
        rows[0].features[crate::triage::idx::NEIGHBOUR_COUNT],
        alone.features[crate::triage::idx::NEIGHBOUR_COUNT]
    );
}

// LABEL-002 ---------------------------------------------------------------

#[test]
fn test_LABEL_002_split_rule_by_first_byte() {
    let cases = [
        ("00", Split::Train),
        ("07", Split::Train),
        ("08", Split::Val),
        ("09", Split::Test),
        ("0a", Split::Train),
        ("ff", Split::Train),
        ("fd", Split::Train),
        ("12", Split::Val),
        ("3a", Split::Val),
        ("1d", Split::Test),
        ("63", Split::Test),
    ];
    for (prefix, want) in cases {
        let hash = format!("{prefix}{}", "0".repeat(62));
        let byte = u8::from_str_radix(prefix, 16).unwrap();
        let by_rule = match byte % 10 {
            8 => Split::Val,
            9 => Split::Test,
            _ => Split::Train,
        };
        assert_eq!(by_rule, want, "{prefix}");
        assert_eq!(split_of_hash(&hash), want, "{prefix}");
    }
    assert_eq!(split_of_hash("08ff"), Split::Val);
    assert_eq!(split_of_hash("not hex"), Split::Train);
    assert_eq!(split_of_hash(""), Split::Train);
}

#[test]
fn test_LABEL_002_wild_hash_is_test_for_every_source() {
    let f = finding("SC2086", 2, 6);
    let corpus = row(Source::Corpus, &f, zero());
    let mutation = row(
        Source::Mutation,
        &f,
        Label {
            value: 1,
            rule: "mutation_class_match",
        },
    );
    let wild = row(
        Source::Wild,
        &f,
        Label {
            value: 1,
            rule: "shellcheck_agrees",
        },
    );
    let other = make_row(
        "#!/bin/sh\necho other\n",
        FileKind::Shell,
        Source::Corpus,
        &f,
        &[],
        zero(),
    );
    let out = finalize(vec![corpus, mutation, wild, other.clone()]).unwrap();
    for r in &out {
        if r.script_hash == script_hash(SCRIPT) {
            assert_eq!(r.split, Split::Test, "{:?}", r.source);
        } else {
            assert_eq!(r.split, split_of_hash(&other.script_hash));
        }
    }
    assert!(out.iter().filter(|r| r.split == Split::Test).count() >= 3);
}

proptest! {
    #[test]
    fn test_LABEL_002_prop_split_is_a_pure_function_of_the_hash(text in "[ -~\n]{0,80}") {
        let hash = script_hash(&text);
        let first = u8::from_str_radix(&hash[..2], 16).unwrap();
        let want = match first % 10 { 8 => Split::Val, 9 => Split::Test, _ => Split::Train };
        prop_assert_eq!(split_of_hash(&hash), want);
        // One text, one split, whatever the source or the diagnostic.
        let a = make_row(&text, FileKind::Shell, Source::Corpus, &finding("SC2086", 1, 1), &[], zero());
        let b = make_row(&text, FileKind::Shell, Source::Mutation, &finding("DET001", 3, 2), &[], zero());
        prop_assert_eq!(a.split, b.split);
        prop_assert_eq!(a.split, want);
    }
}

// LABEL-003 ---------------------------------------------------------------

fn sample_rows() -> Vec<TriageRow> {
    let mut rows = Vec::new();
    for (i, text) in [
        "#!/bin/sh\necho $a\n",
        "#!/bin/sh\nls $b\n",
        "#!/bin/sh\nrm $c\n",
    ]
    .iter()
    .enumerate()
    {
        for (j, code) in ["SC2086", "SC2046", "DET001"].iter().enumerate() {
            let f = finding(code, 2, 1 + j + i);
            rows.push(make_row(
                text,
                FileKind::Shell,
                Source::Corpus,
                &f,
                &[],
                zero(),
            ));
            rows.push(make_row(
                text,
                FileKind::Shell,
                Source::Mutation,
                &f,
                &[],
                Label {
                    value: 1,
                    rule: "mutation_class_match",
                },
            ));
        }
    }
    rows
}

#[test]
fn test_LABEL_003_rows_are_sorted_by_the_documented_key() {
    let out = finalize(sample_rows()).unwrap();
    let keys: Vec<_> = out
        .iter()
        .map(|r| {
            (
                r.script_hash.clone(),
                r.start_line,
                r.start_col,
                r.code.clone(),
                r.source,
            )
        })
        .collect();
    let mut sorted = keys.clone();
    sorted.sort();
    assert_eq!(keys, sorted);
}

#[test]
fn test_LABEL_003_exact_duplicates_are_written_once() {
    let mut rows = sample_rows();
    let n = finalize(rows.clone()).unwrap().len();
    rows.extend(sample_rows());
    assert_eq!(finalize(rows).unwrap().len(), n);
}

#[test]
fn test_LABEL_003_rows_tied_on_the_key_order_by_their_content() {
    let mut a = row(Source::Corpus, &finding("SC2086", 2, 6), zero());
    let mut b = a.clone();
    a.end_col = 20;
    b.end_col = 10;
    let one = finalize(vec![a.clone(), b.clone()]).unwrap();
    let two = finalize(vec![b, a]).unwrap();
    assert_eq!(to_jsonl(&one).unwrap(), to_jsonl(&two).unwrap());
    assert_eq!(one.len(), 2);
}

#[test]
fn test_LABEL_003_jsonl_has_one_line_per_row_and_a_final_newline() {
    let out = finalize(sample_rows()).unwrap();
    let text = to_jsonl(&out).unwrap();
    assert!(text.ends_with('\n'));
    assert_eq!(text.lines().count(), out.len());
    assert!(text
        .lines()
        .all(|l| serde_json::from_str::<serde_json::Value>(l).is_ok()));
}

proptest! {
    #[test]
    fn test_LABEL_003_prop_output_does_not_depend_on_input_order(seed in any::<u64>()) {
        let rows = sample_rows();
        let want = to_jsonl(&finalize(rows.clone()).unwrap()).unwrap();
        let mut shuffled = rows;
        let mut state = seed | 1;
        for i in (1..shuffled.len()).rev() {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let j = (state % (i as u64 + 1)) as usize;
            shuffled.swap(i, j);
        }
        prop_assert_eq!(to_jsonl(&finalize(shuffled).unwrap()).unwrap(), want);
    }
}

// LABEL-004 ---------------------------------------------------------------

#[test]
fn test_LABEL_004_clean_corpus_labels_every_diagnostic_zero() {
    let l = clean_corpus_label(&finding("SEC001", 1, 1)).unwrap();
    assert_eq!((l.value, l.rule), (0, "clean_corpus"));
}

#[test]
fn test_LABEL_004_sample_indices_spread_evenly() {
    assert_eq!(sample_indices(10, 0), Vec::<usize>::new());
    assert_eq!(sample_indices(10, 10), (0..10).collect::<Vec<_>>());
    assert_eq!(sample_indices(10, 99), (0..10).collect::<Vec<_>>());
    assert_eq!(sample_indices(10, 5), [0, 2, 4, 6, 8]);
    assert_eq!(sample_indices(0, 5), Vec::<usize>::new());
    let wide = sample_indices(17_942, 500);
    assert_eq!(wide.len(), 500);
    assert!(wide.windows(2).all(|w| w[0] < w[1]));
    assert!(*wide.last().unwrap() > 17_000);
}

// LABEL-005 ---------------------------------------------------------------

#[test]
fn test_LABEL_005_class_to_rule_family() {
    let cases = [
        (MutationClass::NonDeterministic, "DET001", true),
        (MutationClass::NonDeterministic, "IDEM001", false),
        (MutationClass::NonIdempotent, "IDEM002", true),
        (MutationClass::NonIdempotent, "DET001", false),
        (MutationClass::Unsafe, "SEC010", true),
        (MutationClass::Unsafe, "SC2086", false),
        (MutationClass::NeedsQuoting, "SC2086", true),
        (MutationClass::NeedsQuoting, "SC2046", false),
        (MutationClass::NeedsQuoting, "SEC001", false),
    ];
    for (class, code, hit) in cases {
        let got = mutation_label(class, &finding(code, 1, 1));
        assert_eq!(got.is_some(), hit, "{class:?} {code}");
        if let Some(l) = got {
            assert_eq!((l.value, l.rule), (1, "mutation_class_match"));
        }
    }
}

#[test]
fn test_LABEL_005_class_names_and_indices() {
    assert_eq!(
        MutationClass::from_index(1),
        Some(MutationClass::NeedsQuoting)
    );
    assert_eq!(
        MutationClass::from_index(2),
        Some(MutationClass::NonDeterministic)
    );
    assert_eq!(
        MutationClass::from_index(3),
        Some(MutationClass::NonIdempotent)
    );
    assert_eq!(MutationClass::from_index(4), Some(MutationClass::Unsafe));
    assert_eq!(MutationClass::from_index(0), None);
    assert_eq!(MutationClass::from_index(5), None);
    assert_eq!(
        MutationClass::from_name("Non_Deterministic"),
        Some(MutationClass::NonDeterministic)
    );
    assert_eq!(
        MutationClass::from_name(" unsafe "),
        Some(MutationClass::Unsafe)
    );
    assert_eq!(MutationClass::from_name("safe"), None);
}

// LABEL-006 ---------------------------------------------------------------

fn sc(code: &str, line: usize) -> ShellcheckFinding {
    ShellcheckFinding {
        code: code.to_string(),
        line,
    }
}

#[test]
fn test_LABEL_006_agrees_on_the_same_code_and_line() {
    let l = shellcheck_label(&finding("SC2086", 2, 1), Some(&[sc("SC2086", 2)])).unwrap();
    assert_eq!((l.value, l.rule), (1, "shellcheck_agrees"));
}

#[test]
fn test_LABEL_006_silent_when_the_code_is_nowhere_in_the_file() {
    let l = shellcheck_label(&finding("SC2086", 2, 1), Some(&[sc("SC2046", 2)])).unwrap();
    assert_eq!((l.value, l.rule), (0, "shellcheck_silent"));
    let l = shellcheck_label(&finding("SC2086", 2, 1), Some(&[])).unwrap();
    assert_eq!(l.value, 0);
}

#[test]
fn test_LABEL_006_same_code_on_another_line_gives_no_row() {
    assert_eq!(
        shellcheck_label(&finding("SC2086", 2, 1), Some(&[sc("SC2086", 3)])),
        None
    );
}

#[test]
fn test_LABEL_006_no_row_without_a_clean_shellcheck_run_or_an_sc_code() {
    assert_eq!(shellcheck_label(&finding("SC2086", 2, 1), None), None);
    for code in [
        "DET001", "SEC010", "IDEM002", "BRS0001", "SC123", "SC12345", "SCABCD", "sc2086",
    ] {
        assert_eq!(
            shellcheck_label(&finding(code, 2, 1), Some(&[])),
            None,
            "{code}"
        );
    }
    assert!(is_sc_code("SC2086"));
}

#[test]
fn test_LABEL_006_parse_shellcheck_json() {
    let text = r#"[{"file":"-","line":2,"endLine":2,"column":6,"endColumn":8,"level":"info","code":2086,"message":"x","fix":null}]"#;
    assert_eq!(parse_shellcheck_json(text).unwrap(), [sc("SC2086", 2)]);
    assert_eq!(parse_shellcheck_json("[]").unwrap(), []);
    for bad in [
        "",
        "{}",
        "[{\"line\":1}]",
        "[{\"code\":\"SC2086\",\"line\":1}]",
        "garbage",
    ] {
        assert!(parse_shellcheck_json(bad).is_err(), "{bad}");
    }
}

// LABEL-010 ---------------------------------------------------------------

#[test]
fn test_LABEL_010_summary_counts_rows_by_source_label_and_split() {
    let rows = finalize(sample_rows()).unwrap();
    let text = render_summary(&rows, 3);
    let n = |needle: &str| -> usize {
        text.lines()
            .find(|l| l.trim_start().starts_with(needle))
            .unwrap_or_else(|| panic!("no `{needle}` in {text}"))
            .rsplit(' ')
            .next()
            .unwrap()
            .parse()
            .unwrap()
    };
    assert_eq!(n("triage rows:"), rows.len());
    assert_eq!(
        n("source corpus:"),
        rows.iter().filter(|r| r.source == Source::Corpus).count()
    );
    assert_eq!(
        n("source mutation:"),
        rows.iter().filter(|r| r.source == Source::Mutation).count()
    );
    assert_eq!(n("source wild:"), 0);
    assert_eq!(n("label 1:"), rows.iter().filter(|r| r.label == 1).count());
    assert_eq!(n("label 0:"), rows.iter().filter(|r| r.label == 0).count());
    assert_eq!(
        n("split train:") + n("split val:") + n("split test:"),
        rows.len()
    );
    assert_eq!(n("fix-history rows contradicted by the linter:"), 3);
    // Every diagnostic here is labelled 0 by corpus and 1 by mutation.
    assert_eq!(
        n("diagnostics labelled differently by two sources:"),
        count_conflicts(&rows)
    );
    assert!(count_conflicts(&rows) > 0);
}

// LABEL-006 / closed rule set ---------------------------------------------

#[test]
fn test_LABEL_006_label_rules_are_a_closed_set() {
    let sc = |code: &str, line: usize| ShellcheckFinding {
        code: code.to_string(),
        line,
    };
    let clean = clean_corpus_label(&finding("SC2086", 3, 1)).unwrap();
    assert_eq!((clean.value, clean.rule), (0, "clean_corpus"));

    let hit = mutation_label(MutationClass::NonDeterministic, &finding("DET002", 1, 1)).unwrap();
    assert_eq!((hit.value, hit.rule), (1, "mutation_class_match"));
    assert!(mutation_label(MutationClass::NonDeterministic, &finding("SC2086", 1, 1)).is_none());
    assert!(mutation_label(MutationClass::NeedsQuoting, &finding("SC2086", 1, 1)).is_some());
    assert!(mutation_label(MutationClass::NeedsQuoting, &finding("SC2046", 1, 1)).is_none());
    assert!(mutation_label(MutationClass::Unsafe, &finding("SEC003", 1, 1)).is_some());
    assert!(mutation_label(MutationClass::NonIdempotent, &finding("IDEM001", 1, 1)).is_some());

    let f = finding("SC2086", 4, 1);
    let agree = shellcheck_label(&f, Some(&[sc("SC2086", 4)])).unwrap();
    assert_eq!((agree.value, agree.rule), (1, "shellcheck_agrees"));
    let silent = shellcheck_label(&f, Some(&[sc("SC2046", 4)])).unwrap();
    assert_eq!((silent.value, silent.rule), (0, "shellcheck_silent"));
    assert!(shellcheck_label(&f, Some(&[sc("SC2086", 9)])).is_none());
    assert!(shellcheck_label(&f, None).is_none());
    assert!(shellcheck_label(&finding("DET002", 4, 1), Some(&[])).is_none());
}
