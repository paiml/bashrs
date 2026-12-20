#![allow(
    non_snake_case,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing
)]

use super::*;
use crate::triage_labels::script_hash;
use std::fs;

const SHA_A: &str = "0000000000000000000000000000000000000000000000000000000000000000";

fn manifest_line(licence: &str) -> String {
    format!(
        "https://github.com/octo/tool\t{}\tbin/run\t{licence}\t{SHA_A}",
        "a".repeat(40)
    )
}

// LABEL-007 ---------------------------------------------------------------

#[test]
fn test_LABEL_007_default_seed_has_at_least_20_rows_with_known_issues() {
    let rows = parse_fix_history(DEFAULT_FIX_HISTORY).unwrap();
    assert!(rows.len() >= 20, "{} rows", rows.len());
    assert!(rows.iter().any(|r| r.label == 0));
    assert!(rows.iter().any(|r| r.label == 1));
    assert!(rows.iter().all(|r| r.issue > 0 && r.line >= 1));
}

#[test]
fn test_LABEL_007_seed_rejects_bad_rows_naming_the_line() {
    for bad in [
        "{\"script\":\"x\",\"code\":\"SC1\",\"line\":1,\"label\":2,\"issue\":1}",
        "{\"script\":\"x\",\"code\":\"SC1\",\"line\":0,\"label\":0,\"issue\":1}",
        "{\"script\":\"x\",\"code\":\"SC1\",\"line\":1,\"label\":0,\"issue\":0}",
        "{\"script\":\"x\",\"code\":\"\",\"line\":1,\"label\":0,\"issue\":1}",
        "{\"code\":\"SC1\",\"line\":1,\"label\":0,\"issue\":1}",
        "not json",
    ] {
        let err = parse_fix_history(&format!("\n{bad}\n")).unwrap_err();
        assert!(err.0.contains("line 2"), "{bad}: {err}");
    }
}

fn finding(code: &str, line: usize) -> Finding {
    Finding {
        code: code.to_string(),
        severity: "warning".to_string(),
        start_line: line,
        start_col: 3,
        end_line: line,
        end_col: 9,
    }
}

fn seed(label: u8, line: usize) -> FixHistoryRow {
    FixHistoryRow {
        script: "#!/bin/sh\necho hi there\n".to_string(),
        code: "SC2086".to_string(),
        line,
        label,
        issue: 7,
        severity: None,
    }
}

#[test]
fn test_LABEL_007_label0_absent_gives_synthetic_row_for_the_whole_line() {
    let findings = [finding("SC2034", 2)];
    let FixOutcome::Row(row) = fix_history_row(&seed(0, 2), &findings) else {
        panic!("expected a row");
    };
    assert_eq!(row.label, 0);
    assert_eq!(row.label_rule, "fixed_false_positive");
    assert_eq!(row.source, Source::FixHistory);
    assert_eq!((row.start_line, row.start_col, row.end_line), (2, 1, 2));
    // "echo hi there" is 13 characters: the span ends one past the last.
    assert_eq!(row.end_col, 14);
    assert_eq!(row.severity, "warning");
    // The neighbour feature comes from the real lint result on that line.
    let alone = fix_history_row(&seed(0, 2), &[]);
    let FixOutcome::Row(alone) = alone else {
        panic!("expected a row");
    };
    assert_ne!(
        row.features[crate::triage::idx::NEIGHBOUR_COUNT],
        alone.features[crate::triage::idx::NEIGHBOUR_COUNT]
    );
}

#[test]
fn test_LABEL_007_label0_still_reported_is_contradicted() {
    let findings = [finding("SC2086", 2)];
    assert_eq!(
        fix_history_row(&seed(0, 2), &findings),
        FixOutcome::Contradicted
    );
}

#[test]
fn test_LABEL_007_label0_on_another_line_is_not_contradicted() {
    let findings = [finding("SC2086", 1)];
    assert!(matches!(
        fix_history_row(&seed(0, 2), &findings),
        FixOutcome::Row(_)
    ));
}

#[test]
fn test_LABEL_007_label1_present_uses_the_real_diagnostic() {
    let findings = [finding("SC2086", 2)];
    let FixOutcome::Row(row) = fix_history_row(&seed(1, 2), &findings) else {
        panic!("expected a row");
    };
    assert_eq!(row.label, 1);
    assert_eq!(row.label_rule, "regression_true_positive");
    assert_eq!((row.start_col, row.end_col), (3, 9));
}

#[test]
fn test_LABEL_007_label1_missing_is_contradicted() {
    assert_eq!(fix_history_row(&seed(1, 2), &[]), FixOutcome::Contradicted);
}

#[test]
fn test_LABEL_007_line_outside_the_script_is_contradicted() {
    assert_eq!(fix_history_row(&seed(0, 99), &[]), FixOutcome::Contradicted);
}

// LABEL-005 ---------------------------------------------------------------

#[test]
fn test_LABEL_005_mutations_jsonl_fields_and_classes() {
    let text = [
        r#"{"script":"a","class":"non-deterministic"}"#,
        r#"{"unsafe_script":"b","classification":"unsafe"}"#,
        r#"{"input":"c","class":"needs_quoting"}"#,
        r#"{"unsafe_script":"d","label":1}"#,
        r#"{"unsafe_script":"e"}"#,
        r#"{"script":"f","class":"non-idempotent"}"#,
        r#"{"script":"g","classification":"safe"}"#,
        r#"{"script":"h","label":0}"#,
    ]
    .join("\n");
    let got = parse_mutations_jsonl(&text).unwrap();
    let classes: Vec<_> = got.iter().map(|m| (m.script.as_str(), m.class)).collect();
    assert_eq!(
        classes,
        vec![
            ("a", MutationClass::NonDeterministic),
            ("b", MutationClass::Unsafe),
            ("c", MutationClass::NeedsQuoting),
            ("d", MutationClass::Unsafe),
            ("e", MutationClass::Unsafe),
            ("f", MutationClass::NonIdempotent),
        ]
    );
}

#[test]
fn test_LABEL_005_mutations_jsonl_bad_line_is_an_error_naming_it() {
    for bad in [
        "{\"class\":\"unsafe\"}",
        "{\"script\":\"x\",\"class\":\"weird\"}",
        "[1]",
        "nope",
    ] {
        let err = parse_mutations_jsonl(&format!("{{\"script\":\"ok\"}}\n{bad}\n")).unwrap_err();
        assert!(err.0.contains("line 2"), "{bad}: {err}");
    }
}

// LABEL-008 ---------------------------------------------------------------

#[test]
fn test_LABEL_008_default_manifest_is_valid_and_large_enough() {
    let entries = parse_wild_manifest(DEFAULT_WILD_MANIFEST).unwrap();
    assert!(entries.len() >= 20, "{} entries", entries.len());
    for e in &entries {
        assert!(LICENCE_ALLOW_LIST.contains(&e.licence.as_str()));
        assert_eq!(e.commit.len(), 40);
        assert_eq!(e.sha256.len(), 64);
    }
}

#[test]
fn test_LABEL_008_manifest_skips_comments_and_blank_lines() {
    let text = format!("# header\n\n{}\n", manifest_line("MIT"));
    let entries = parse_wild_manifest(&text).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].relative_path(), "octo/tool/bin/run");
}

#[test]
fn test_LABEL_008_licence_allow_list_is_enforced() {
    for ok in ["MIT", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause"] {
        assert!(parse_wild_manifest(&manifest_line(ok)).is_ok(), "{ok}");
    }
    for bad in ["GPL-3.0", "NOASSERTION", "mit", "MIT OR GPL-2.0", ""] {
        let err = parse_wild_manifest(&manifest_line(bad)).unwrap_err();
        assert!(err.0.contains("licence"), "{bad}: {err}");
    }
}

#[test]
fn test_LABEL_008_manifest_rejects_malformed_entries() {
    let sha40 = "a".repeat(40);
    let cases = [
        format!("https://github.com/octo/tool\t{sha40}\tbin/run\tMIT"),
        format!("https://gitlab.com/octo/tool\t{sha40}\tbin/run\tMIT\t{SHA_A}"),
        format!("https://github.com/octo\t{sha40}\tbin/run\tMIT\t{SHA_A}"),
        format!(
            "https://github.com/octo/tool\t{}\tbin/run\tMIT\t{SHA_A}",
            "A".repeat(40)
        ),
        format!("https://github.com/octo/tool\tabc\tbin/run\tMIT\t{SHA_A}"),
        format!("https://github.com/octo/tool\t{sha40}\t../run\tMIT\t{SHA_A}"),
        format!("https://github.com/octo/tool\t{sha40}\t/run\tMIT\t{SHA_A}"),
        format!("https://github.com/octo/tool\t{sha40}\tbin/run\tMIT\tabc"),
        format!(
            "https://github.com/octo/tool\t{sha40}\tbin/run\tMIT\t{}",
            "G".repeat(64)
        ),
    ];
    for bad in cases {
        let err = parse_wild_manifest(&format!("# c\n{bad}\n")).unwrap_err();
        assert!(err.0.contains("line 2"), "{bad}: {err}");
    }
}

#[test]
fn test_LABEL_008_manifest_rejects_duplicates_and_empty() {
    let line = manifest_line("MIT");
    assert!(parse_wild_manifest(&format!("{line}\n{line}\n")).is_err());
    assert!(parse_wild_manifest("# nothing\n").is_err());
}

#[test]
fn test_LABEL_008_no_third_party_text_in_the_data_files() {
    // The manifest holds references only. Each field has a closed shape, so no
    // column can carry script text: a repo URL, a commit, a relative path with
    // no blank in it, a licence from the allow-list, a hash.
    let hex = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_hexdigit());
    let mut entries = 0;
    for line in DEFAULT_WILD_MANIFEST
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
    {
        let cols: Vec<&str> = line.split('\t').collect();
        assert_eq!(cols.len(), 5, "{line}");
        let repo = cols[0].strip_prefix("https://github.com/").expect(line);
        assert_eq!(repo.split('/').count(), 2, "{line}");
        assert!(hex(cols[1], 40) && hex(cols[4], 64), "{line}");
        assert!(LICENCE_ALLOW_LIST.contains(&cols[3]), "{line}");
        for col in [repo, cols[2]] {
            assert!(col.len() <= 120, "{line}");
            assert!(
                col.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b)),
                "{line}"
            );
        }
        entries += 1;
    }
    assert_eq!(
        entries,
        parse_wild_manifest(DEFAULT_WILD_MANIFEST).unwrap().len()
    );
    // Comment lines are the header only: nothing else can hide text there.
    let comments = DEFAULT_WILD_MANIFEST
        .lines()
        .filter(|l| l.starts_with('#'))
        .count();
    assert_eq!(comments, 3);
    // The seed rows are fragments written for this repository's tests: each is
    // a few lines, far below the size of any script the manifest points at.
    for row in parse_fix_history(DEFAULT_FIX_HISTORY).unwrap() {
        assert!(row.script.len() <= 200, "{}", row.script);
        assert!(row.script.lines().count() <= 10, "{}", row.script);
    }
}

// LABEL-009 ---------------------------------------------------------------

fn entry_for(text: &str) -> WildEntry {
    WildEntry {
        repo_url: "https://github.com/octo/tool".to_string(),
        commit: "b".repeat(40),
        path: "bin/run".to_string(),
        licence: "MIT".to_string(),
        sha256: script_hash(text),
    }
}

#[test]
fn test_LABEL_009_wild_dir_layout_is_owner_repo_path() {
    let dir = tempfile::tempdir().unwrap();
    let text = "echo synthetic\n";
    let file = dir.path().join("octo/tool/bin/run");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, text).unwrap();
    let got = load_wild_scripts(&[entry_for(text)], dir.path()).unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].text, text);
}

#[test]
fn test_LABEL_009_wild_dir_missing_file_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let err = load_wild_scripts(&[entry_for("x")], dir.path()).unwrap_err();
    assert!(err.0.contains("octo/tool/bin/run"), "{err}");
    assert!(err.0.contains("not present"), "{err}");
}

#[test]
fn test_LABEL_009_wild_dir_hash_mismatch_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("octo/tool/bin/run");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, "tampered\n").unwrap();
    let err = load_wild_scripts(&[entry_for("original\n")], dir.path()).unwrap_err();
    assert!(err.0.contains("SHA-256 mismatch"), "{err}");
}

#[test]
fn test_LABEL_009_wild_dir_reports_every_problem() {
    let dir = tempfile::tempdir().unwrap();
    let mut second = entry_for("y");
    second.path = "bin/other".to_string();
    let err = load_wild_scripts(&[entry_for("x"), second], dir.path()).unwrap_err();
    assert!(
        err.0.contains("bin/run") && err.0.contains("bin/other"),
        "{err}"
    );
}

#[test]
fn test_LABEL_009_wild_dir_non_utf8_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("octo/tool/bin/run");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let bytes = [0xff_u8, 0xfe, 0x00];
    fs::write(&file, bytes).unwrap();
    let mut e = entry_for("x");
    e.sha256 = {
        use sha2::{Digest, Sha256};
        Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    };
    let err = load_wild_scripts(&[e], dir.path()).unwrap_err();
    assert!(err.0.contains("UTF-8"), "{err}");
}

// LABEL-008 / LABEL-007 data files ----------------------------------------

#[test]
fn test_LABEL_008_committed_manifest_is_pinned_references_only() {
    let entries = parse_wild_manifest(DEFAULT_WILD_MANIFEST).unwrap();
    assert!(entries.len() >= 20, "{} entries", entries.len());
    for e in &entries {
        assert_eq!(e.commit.len(), 40);
        assert_eq!(e.sha256.len(), 64);
        assert!(LICENCE_ALLOW_LIST.contains(&e.licence.as_str()));
    }
    for bad in ["GPL-3.0-only", "AGPL-3.0", "NOASSERTION", "Unlicense", ""] {
        assert!(parse_wild_manifest(&manifest_line(bad)).is_err(), "{bad}");
    }
}

#[test]
fn test_LABEL_007_fix_history_seed_is_traceable() {
    let rows = parse_fix_history(DEFAULT_FIX_HISTORY).unwrap();
    assert!(rows.len() >= 20, "{} rows", rows.len());
    let issues: std::collections::BTreeSet<u64> = rows.iter().map(|r| r.issue).collect();
    assert!(issues.len() >= 10, "{} distinct issues", issues.len());
    assert!(rows.iter().any(|r| r.label == 0) && rows.iter().any(|r| r.label == 1));
    // A fixed false positive whose diagnostic is still raised is dropped, not emitted.
    let fp = rows.iter().find(|r| r.label == 0).unwrap();
    let still_raised = [finding(&fp.code, fp.line)];
    assert_eq!(fix_history_row(fp, &still_raised), FixOutcome::Contradicted);
    assert!(matches!(fix_history_row(fp, &[]), FixOutcome::Row(_)));
}
