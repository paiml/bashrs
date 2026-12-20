//! GH-1224: `bashrs corpus export-triage` writes the lint-triage label data.
//!
//! Contract: `.pmat-work/1224/contract.json` (LABEL-001..LABEL-011) and
//! `contracts/lint-triage-v1.yaml`. The pure rules are tested in
//! `bashrs-oracle` (`triage_labels_tests.rs`, `triage_sources_tests.rs`); these
//! tests drive the real binary. Every script text here is our own.
//!
//! Needs the `oracle` feature and `shellcheck` on PATH (run with
//! `cargo test -p bashrs --features oracle --test cli_export_triage_1224`).
#![cfg(feature = "oracle")]
#![allow(non_snake_case, clippy::unwrap_used, clippy::expect_used)]

use bashrs_oracle::triage_labels::script_hash;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

#[allow(deprecated)]
fn bashrs_cmd() -> assert_cmd::Command {
    assert_cmd::cargo_bin_cmd!("bashrs")
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("rash/ has a parent")
        .to_path_buf()
}

const FIELDS: [&str; 13] = [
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
];

struct Run {
    out: String,
    err: String,
}

/// Run `corpus export-triage` with the given extra arguments; panics on failure.
fn export(extra: &[&str]) -> Run {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("t.jsonl");
    let assert = bashrs_cmd()
        .args(["corpus", "export-triage", "--output"])
        .arg(&file)
        .args(extra)
        .assert()
        .success();
    Run {
        out: std::fs::read_to_string(&file).unwrap(),
        err: String::from_utf8_lossy(&assert.get_output().stderr).to_string(),
    }
}

/// Run and expect failure; returns stderr.
fn export_fails(extra: &[&str]) -> String {
    let dir = TempDir::new().unwrap();
    let assert = bashrs_cmd()
        .args(["corpus", "export-triage", "--output"])
        .arg(dir.path().join("t.jsonl"))
        .args(extra)
        .assert()
        .failure();
    String::from_utf8_lossy(&assert.get_output().stderr).to_string()
}

fn rows(run: &Run) -> Vec<Value> {
    run.out
        .lines()
        .map(|l| serde_json::from_str(l).expect("each line is JSON"))
        .collect()
}

fn field<'a>(row: &'a Value, key: &str) -> &'a str {
    row[key].as_str().expect("string field")
}

fn shellcheck_present() {
    let ok = assert_cmd::Command::new("shellcheck")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    assert!(ok, "these tests need `shellcheck` on PATH");
}

const NO_CORPUS: [&str; 4] = ["--limit", "0", "--mutation-count", "0"];

// ---------------------------------------------------------------------------
// LABEL-001 row schema
// ---------------------------------------------------------------------------

#[test]
fn test_LABEL_001_row_schema_field_order_and_features() {
    let run = export(&["--limit", "5", "--mutation-count", "3"]);
    assert!(!run.out.is_empty());
    for line in run.out.lines() {
        let keys: Vec<&str> = {
            // Field order is part of the contract: read it off the text.
            let v: Value = serde_json::from_str(line).unwrap();
            assert_eq!(v.as_object().unwrap().len(), FIELDS.len());
            let mut positions: Vec<(usize, &str)> = FIELDS
                .iter()
                .map(|k| (line.find(&format!("\"{k}\":")).expect("field present"), *k))
                .collect();
            positions.sort_unstable();
            positions.into_iter().map(|(_, k)| k).collect()
        };
        assert_eq!(keys, FIELDS);
    }
    for row in rows(&run) {
        assert_eq!(field(&row, "script_hash").len(), 64);
        assert_eq!(row["features"].as_array().unwrap().len(), 32);
        assert!(row["features"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| (0.0..=1.0).contains(&f.as_f64().unwrap())));
        assert!(matches!(row["label"].as_u64(), Some(0 | 1)));
        assert!([
            "corpus",
            "mutation",
            "shellcheck_diff",
            "fix_history",
            "wild"
        ]
        .contains(&field(&row, "source")));
        assert_eq!(field(&row, "file_kind"), "shell");
    }
}

// ---------------------------------------------------------------------------
// LABEL-002 split rule
// ---------------------------------------------------------------------------

#[test]
fn test_LABEL_002_split_is_function_of_hash_and_unique_per_script() {
    let run = export(&["--limit", "40", "--mutation-count", "20"]);
    let mut per_hash: BTreeMap<String, String> = BTreeMap::new();
    for row in rows(&run) {
        let hash = field(&row, "script_hash").to_string();
        let split = field(&row, "split").to_string();
        let byte = u8::from_str_radix(&hash[..2], 16).unwrap();
        let expected = match byte % 10 {
            8 => "val",
            9 => "test",
            _ => "train",
        };
        assert_eq!(split, expected, "hash {hash}");
        let prior = per_hash.insert(hash.clone(), split.clone());
        assert!(
            prior.is_none() || prior == Some(split),
            "hash {hash} in two splits"
        );
    }
    assert!(per_hash.values().any(|s| s == "train"));
}

// ---------------------------------------------------------------------------
// LABEL-003 determinism and order
// ---------------------------------------------------------------------------

#[test]
fn test_LABEL_003_two_runs_are_byte_identical_and_sorted() {
    let args = [
        "--limit",
        "30",
        "--seed",
        "7",
        "--mutation-count",
        "10",
        "--shellcheck",
    ];
    shellcheck_present();
    let a = export(&args);
    let b = export(&args);
    assert_eq!(a.out, b.out, "same inputs, same bytes");
    let keys: Vec<(String, u64, u64, String, String)> = rows(&a)
        .iter()
        .map(|r| {
            (
                field(r, "script_hash").to_string(),
                r["start_line"].as_u64().unwrap(),
                r["start_col"].as_u64().unwrap(),
                field(r, "code").to_string(),
                field(r, "source").to_string(),
            )
        })
        .collect();
    let mut sorted = keys.clone();
    sorted.sort();
    assert_eq!(
        keys, sorted,
        "rows sorted by (hash, line, col, code, source)"
    );
}

#[test]
fn test_LABEL_003_seed_changes_the_mutation_scripts() {
    let a = export(&["--limit", "0", "--seed", "1", "--mutation-count", "10"]);
    let b = export(&["--limit", "0", "--seed", "2", "--mutation-count", "10"]);
    assert_ne!(a.out, b.out);
}

// ---------------------------------------------------------------------------
// LABEL-004 corpus rule
// ---------------------------------------------------------------------------

#[test]
fn test_LABEL_004_corpus_rows_are_clean_label_zero() {
    let run = export(&["--limit", "25", "--mutation-count", "0"]);
    let corpus: Vec<Value> = rows(&run)
        .into_iter()
        .filter(|r| field(r, "source") == "corpus")
        .collect();
    assert!(
        !corpus.is_empty(),
        "25 corpus scripts raise at least one diagnostic"
    );
    for row in &corpus {
        assert_eq!(row["label"], 0);
        assert_eq!(field(row, "label_rule"), "clean_corpus");
    }
}

#[test]
fn test_LABEL_004_limit_zero_takes_no_corpus_entry_and_limit_is_a_cap() {
    let none = export(&NO_CORPUS);
    assert!(rows(&none).iter().all(|r| field(r, "source") != "corpus"));
    let few = export(&["--limit", "3", "--mutation-count", "0"]);
    let more = export(&["--limit", "12", "--mutation-count", "0"]);
    let count = |r: &Run| {
        rows(r)
            .iter()
            .filter(|x| field(x, "source") == "corpus")
            .count()
    };
    // The cap itself: no more distinct corpus scripts than the limit, and a
    // larger limit takes more of them. A limit that is ignored fails both.
    let scripts = |r: &Run| {
        rows(r)
            .iter()
            .filter(|x| field(x, "source") == "corpus")
            .map(|x| field(x, "script_hash").to_string())
            .collect::<std::collections::BTreeSet<_>>()
            .len()
    };
    assert!(
        scripts(&few) >= 1 && scripts(&few) <= 3,
        "{}",
        scripts(&few)
    );
    assert!(scripts(&more) <= 12, "{}", scripts(&more));
    assert!(scripts(&few) < scripts(&more));
    assert!(count(&few) < count(&more));
}

// ---------------------------------------------------------------------------
// LABEL-005 mutation rule
// ---------------------------------------------------------------------------

#[test]
fn test_LABEL_005_generated_mutations_are_label_one_class_match() {
    let run = export(&["--limit", "0", "--mutation-count", "15"]);
    let muts: Vec<Value> = rows(&run)
        .into_iter()
        .filter(|r| field(r, "source") == "mutation")
        .collect();
    assert!(!muts.is_empty());
    for row in &muts {
        assert_eq!(row["label"], 1);
        assert_eq!(field(row, "label_rule"), "mutation_class_match");
        let code = field(row, "code");
        assert!(
            ["DET", "IDEM", "SEC"].iter().any(|p| code.starts_with(p)) || code == "SC2086",
            "code {code} is outside the class families"
        );
    }
}

#[test]
fn test_LABEL_005_external_mutations_file_is_read() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("m.jsonl");
    // Synthetic scripts of our own; one per accepted field name.
    std::fs::write(
        &file,
        concat!(
            "{\"script\":\"#!/bin/sh\\necho $RANDOM\\n\",\"class\":\"non-deterministic\"}\n",
            "{\"unsafe_script\":\"#!/bin/sh\\nmkdir /tmp/ltx1224\\n\",\"classification\":\"non-idempotent\"}\n",
            "{\"input\":\"#!/bin/sh\\necho fine\\n\",\"label\":0}\n",
        ),
    )
    .unwrap();
    let run = export(&[
        "--limit",
        "0",
        "--mutation-count",
        "0",
        "--mutations",
        file.to_str().unwrap(),
    ]);
    let muts: Vec<Value> = rows(&run)
        .into_iter()
        .filter(|r| field(r, "source") == "mutation")
        .collect();
    let codes: Vec<&str> = muts.iter().map(|r| field(r, "code")).collect();
    assert!(
        codes.iter().any(|c| c.starts_with("DET")),
        "codes: {codes:?}"
    );
    assert!(
        codes.iter().any(|c| c.starts_with("IDEM")),
        "codes: {codes:?}"
    );
    let hash = script_hash("#!/bin/sh\necho fine\n");
    assert!(
        muts.iter().all(|r| field(r, "script_hash") != hash),
        "a safe row is skipped"
    );
}

#[test]
fn test_LABEL_005_bad_mutations_file_names_the_line() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("m.jsonl");
    std::fs::write(
        &file,
        "{\"script\":\"echo a\",\"class\":\"unsafe\"}\nnot json\n",
    )
    .unwrap();
    let err = export_fails(&["--mutations", file.to_str().unwrap()]);
    assert!(err.contains("mutations line 2"), "stderr: {err}");
}

// ---------------------------------------------------------------------------
// LABEL-006 shellcheck differential
// ---------------------------------------------------------------------------

#[test]
fn test_LABEL_006_shellcheck_rows_use_the_two_rules() {
    shellcheck_present();
    let run = export(&["--limit", "30", "--mutation-count", "20", "--shellcheck"]);
    let sc: Vec<Value> = rows(&run)
        .into_iter()
        .filter(|r| field(r, "source") == "shellcheck_diff")
        .collect();
    assert!(!sc.is_empty());
    for row in &sc {
        let code = field(row, "code");
        assert!(code.starts_with("SC") && code.len() == 6, "code {code}");
        match field(row, "label_rule") {
            "shellcheck_agrees" => assert_eq!(row["label"], 1),
            "shellcheck_silent" => assert_eq!(row["label"], 0),
            other => panic!("unexpected rule {other}"),
        }
    }
    assert!(sc.iter().any(|r| r["label"] == 1) && sc.iter().any(|r| r["label"] == 0));
}

#[test]
fn test_LABEL_006_without_the_flag_there_are_no_shellcheck_rows() {
    let run = export(&["--limit", "10", "--mutation-count", "5"]);
    assert!(rows(&run)
        .iter()
        .all(|r| field(r, "source") != "shellcheck_diff"));
}

#[test]
fn test_LABEL_006_missing_shellcheck_is_an_error_not_a_skip() {
    let empty = TempDir::new().unwrap();
    let dir = TempDir::new().unwrap();
    let out = dir.path().join("t.jsonl");
    let assert = bashrs_cmd()
        .env("PATH", empty.path())
        .args([
            "corpus",
            "export-triage",
            "--shellcheck",
            "--limit",
            "0",
            "--output",
        ])
        .arg(&out)
        .assert()
        .failure();
    let err = String::from_utf8_lossy(&assert.get_output().stderr).to_string();
    assert!(err.contains("shellcheck"), "stderr: {err}");
    assert!(!out.exists(), "no partial file");
}

// ---------------------------------------------------------------------------
// LABEL-007 fix history
// ---------------------------------------------------------------------------

#[test]
fn test_LABEL_007_default_seed_rows_all_agree_with_the_linter_today() {
    let run = export(&NO_CORPUS);
    let fix: Vec<Value> = rows(&run)
        .into_iter()
        .filter(|r| field(r, "source") == "fix_history")
        .collect();
    assert!(fix.len() >= 20, "only {} fix_history rows", fix.len());
    assert!(
        run.err
            .contains("fix-history rows contradicted by the linter: 0"),
        "{}",
        run.err
    );
    assert!(fix
        .iter()
        .any(|r| r["label"] == 0 && field(r, "label_rule") == "fixed_false_positive"));
    assert!(fix
        .iter()
        .any(|r| r["label"] == 1 && field(r, "label_rule") == "regression_true_positive"));
}

#[test]
fn test_LABEL_007_contradicted_row_is_counted_and_not_emitted() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("h.jsonl");
    // Label 1 claims SC2086 on an already quoted expansion: the linter disagrees.
    std::fs::write(
        &file,
        "{\"script\":\"#!/bin/sh\\necho \\\"$x\\\"\\n\",\"code\":\"SC2086\",\"line\":2,\"label\":1,\"issue\":1}\n",
    )
    .unwrap();
    let mut args = NO_CORPUS.to_vec();
    args.extend(["--fix-history", file.to_str().unwrap()]);
    let run = export(&args);
    assert!(run.out.is_empty(), "nothing emitted: {}", run.out);
    assert!(
        run.err
            .contains("fix-history rows contradicted by the linter: 1"),
        "{}",
        run.err
    );
}

#[test]
fn test_LABEL_007_bad_fix_history_names_the_line() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("h.jsonl");
    std::fs::write(&file, "{\"script\":\"echo a\"}\n").unwrap();
    let err = export_fails(&["--fix-history", file.to_str().unwrap()]);
    assert!(err.contains("fix-history line 1"), "stderr: {err}");
}

// ---------------------------------------------------------------------------
// LABEL-008 wild manifest and fetch script
// ---------------------------------------------------------------------------

#[test]
fn test_LABEL_008_committed_manifest_is_valid_and_pinned() {
    let manifest =
        std::fs::read_to_string(repo_root().join("bashrs-oracle/data/wild-bash-manifest.tsv"))
            .unwrap();
    let entries: Vec<Vec<&str>> = manifest
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .map(|l| l.split('\t').collect())
        .collect();
    assert!(entries.len() >= 20, "{} entries", entries.len());
    for e in &entries {
        assert_eq!(e.len(), 5, "{e:?}");
        assert!(e[0].starts_with("https://github.com/"));
        assert_eq!(e[1].len(), 40);
        assert!(["MIT", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause"].contains(&e[3]));
        assert_eq!(e[4].len(), 64);
    }
}

#[test]
fn test_LABEL_008_fetch_script_passes_shellcheck_posix_sh() {
    shellcheck_present();
    assert_cmd::Command::new("shellcheck")
        .args(["-s", "sh"])
        .arg(repo_root().join("scripts/fetch-wild-bash.sh"))
        .assert()
        .success();
}

#[test]
fn test_LABEL_008_fetch_script_refuses_bad_usage_and_unsafe_paths() {
    let script = repo_root().join("scripts/fetch-wild-bash.sh");
    assert_cmd::Command::new("sh").arg(&script).assert().code(2);
    let dir = TempDir::new().unwrap();
    let manifest = dir.path().join("m.tsv");
    let sha = "0".repeat(64);
    let commit = "a".repeat(40);
    std::fs::write(
        &manifest,
        format!("https://github.com/o/r\t{commit}\t../escape.sh\tMIT\t{sha}\n"),
    )
    .unwrap();
    assert_cmd::Command::new("sh")
        .arg(&script)
        .arg(&manifest)
        .arg(dir.path().join("out"))
        .assert()
        .code(1)
        .stderr(predicates::str::contains("unsafe path in manifest"));
    assert!(!dir.path().join("out").exists());
    assert_cmd::Command::new("sh")
        .arg(&script)
        .arg(&manifest)
        .arg("../out")
        .assert()
        .code(2);
}

#[test]
fn test_LABEL_008_licence_outside_the_allow_list_is_an_error() {
    shellcheck_present();
    let dir = TempDir::new().unwrap();
    let manifest = dir.path().join("m.tsv");
    let commit = "b".repeat(40);
    let sha = script_hash("echo own text\n");
    std::fs::write(
        &manifest,
        format!("https://github.com/o/r\t{commit}\ta.sh\tGPL-3.0-only\t{sha}\n"),
    )
    .unwrap();
    let err = export_fails(&[
        "--shellcheck",
        "--wild-manifest",
        manifest.to_str().unwrap(),
        "--wild-dir",
        dir.path().to_str().unwrap(),
    ]);
    assert!(
        err.contains("GPL-3.0-only") && err.contains("allow-list"),
        "stderr: {err}"
    );
}

// ---------------------------------------------------------------------------
// LABEL-009 wild directory
// ---------------------------------------------------------------------------

const WILD_TEXT: &str =
    "#!/bin/sh\n# synthetic text written for this test\nfor f in $(ls); do\n  echo $f\ndone\n";

/// A one-entry manifest plus a matching `<owner>/<repo>/<path>` tree.
fn wild_fixture(text: &str, listed: &str) -> (TempDir, PathBuf, PathBuf) {
    let dir = TempDir::new().unwrap();
    let wild = dir.path().join("wild");
    let file = wild.join("example/synthetic/bin/run.sh");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, text).unwrap();
    let manifest = dir.path().join("m.tsv");
    let commit = "c".repeat(40);
    let sha = script_hash(listed);
    std::fs::write(
        &manifest,
        format!(
            "# synthetic\nhttps://github.com/example/synthetic\t{commit}\tbin/run.sh\tMIT\t{sha}\n"
        ),
    )
    .unwrap();
    (dir, manifest, wild)
}

fn wild_args<'a>(manifest: &'a Path, wild: &'a Path) -> Vec<&'a str> {
    vec![
        "--limit",
        "0",
        "--mutation-count",
        "0",
        "--shellcheck",
        "--wild-manifest",
        manifest.to_str().unwrap(),
        "--wild-dir",
        wild.to_str().unwrap(),
    ]
}

#[test]
fn test_LABEL_009_wild_rows_are_source_wild_split_test() {
    shellcheck_present();
    let (_keep, manifest, wild) = wild_fixture(WILD_TEXT, WILD_TEXT);
    let run = export(&wild_args(&manifest, &wild));
    let wild_rows: Vec<Value> = rows(&run)
        .into_iter()
        .filter(|r| field(r, "source") == "wild")
        .collect();
    assert!(
        !wild_rows.is_empty(),
        "the unquoted loop raises SC2045/SC2086"
    );
    let hash = script_hash(WILD_TEXT);
    for row in &wild_rows {
        assert_eq!(field(row, "split"), "test");
        assert_eq!(field(row, "script_hash"), hash);
        assert!(field(row, "label_rule").starts_with("shellcheck_"));
    }
    assert!(rows(&run)
        .iter()
        .filter(|r| field(r, "script_hash") == hash)
        .all(|r| field(r, "split") == "test"));
}

#[test]
fn test_LABEL_009_hash_mismatch_is_an_error() {
    shellcheck_present();
    let (_keep, manifest, wild) = wild_fixture("#!/bin/sh\necho changed\n", WILD_TEXT);
    let err = export_fails(&wild_args(&manifest, &wild));
    assert!(err.contains("SHA-256 mismatch"), "stderr: {err}");
}

#[test]
fn test_LABEL_009_manifest_entry_missing_from_dir_is_an_error() {
    shellcheck_present();
    let (keep, manifest, _wild) = wild_fixture(WILD_TEXT, WILD_TEXT);
    let empty = keep.path().join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    let err = export_fails(&wild_args(&manifest, &empty));
    assert!(err.contains("not present in the wild dir"), "stderr: {err}");
}

#[test]
fn test_LABEL_009_wild_needs_shellcheck_and_both_options() {
    let (_keep, manifest, wild) = wild_fixture(WILD_TEXT, WILD_TEXT);
    let err = export_fails(&[
        "--wild-manifest",
        manifest.to_str().unwrap(),
        "--wild-dir",
        wild.to_str().unwrap(),
    ]);
    assert!(err.contains("--shellcheck"), "stderr: {err}");
    let err = export_fails(&["--wild-manifest", manifest.to_str().unwrap()]);
    assert!(err.contains("go together"), "stderr: {err}");
}

// ---------------------------------------------------------------------------
// LABEL-010 summary
// ---------------------------------------------------------------------------

#[test]
fn test_LABEL_010_summary_on_stderr_counts_source_label_split() {
    let run = export(&["--limit", "10", "--mutation-count", "5"]);
    let total = rows(&run).len();
    assert!(
        run.err.contains(&format!("triage rows: {total}")),
        "{}",
        run.err
    );
    for needle in [
        "  source corpus:",
        "  source mutation:",
        "  source fix_history:",
        "  label 0:",
        "  label 1:",
        "  split train:",
        "  split val:",
        "  split test:",
    ] {
        assert!(
            run.err.contains(needle),
            "missing `{needle}` in {}",
            run.err
        );
    }
}

// ---------------------------------------------------------------------------
// LABEL-011 feature gating
// ---------------------------------------------------------------------------

#[test]
fn test_LABEL_011_subcommand_is_listed_under_corpus_help() {
    bashrs_cmd()
        .args(["corpus", "export-triage", "--help"])
        .assert()
        .success()
        .stdout(predicates::str::contains("--wild-manifest"))
        .stdout(predicates::str::contains("--shellcheck"));
}

/// Review round 1 on PR #1255 (lane 1 at 2c4eb7d): a symlink under the
/// output directory took a download outside it. Every case is refused before
/// any download, so the test needs no network.
#[test]
fn test_LABEL_008_fetch_script_refuses_symlinks_under_the_output_directory() {
    let script = repo_root().join("scripts/fetch-wild-bash.sh");
    let commit = "a".repeat(40);
    let sha = "0".repeat(64);
    let row = format!("https://github.com/o/r\t{commit}\tbin/a.sh\tMIT\t{sha}\n");
    // (name of the case, the link to plant below out/, what it points at)
    let cases = [
        ("owner directory", "o", true),
        ("repo directory", "o/r", true),
        ("path directory", "o/r/bin", true),
        ("destination file", "o/r/bin/a.sh", false),
        ("partial download", "o/r/bin/a.sh.part", false),
    ];
    for (name, link, is_dir) in cases {
        let dir = TempDir::new().unwrap();
        let manifest = dir.path().join("m.tsv");
        std::fs::write(&manifest, &row).unwrap();
        let outside = dir.path().join("outside");
        std::fs::create_dir(&outside).unwrap();
        let target = if is_dir {
            outside.clone()
        } else {
            outside.join("victim")
        };
        if !is_dir {
            std::fs::write(&target, "keep me\n").unwrap();
        }
        let out = dir.path().join("out");
        let link = out.join(link);
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let run = assert_cmd::Command::new("sh")
            .arg(&script)
            .arg(&manifest)
            .arg(&out)
            .assert()
            .code(1);
        let err = String::from_utf8_lossy(&run.get_output().stderr).to_string();
        assert!(err.contains("symbolic link"), "{name}: {err}");
        assert!(
            !err.contains("download failed"),
            "{name}: reached the network: {err}"
        );
        if is_dir {
            assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0, "{name}");
        } else {
            assert_eq!(
                std::fs::read_to_string(&target).unwrap(),
                "keep me\n",
                "{name}"
            );
        }
    }
    // The output directory itself may not be a link either.
    let dir = TempDir::new().unwrap();
    let manifest = dir.path().join("m.tsv");
    std::fs::write(&manifest, &row).unwrap();
    let real = dir.path().join("real");
    std::fs::create_dir(&real).unwrap();
    let out = dir.path().join("out");
    std::os::unix::fs::symlink(&real, &out).unwrap();
    let run = assert_cmd::Command::new("sh")
        .arg(&script)
        .arg(&manifest)
        .arg(&out)
        .assert()
        .code(1);
    let err = String::from_utf8_lossy(&run.get_output().stderr).to_string();
    assert!(err.contains("symbolic link"), "{err}");
    assert_eq!(std::fs::read_dir(&real).unwrap().count(), 0);
}

#[test]
fn test_LABEL_008_fetch_script_refuses_an_absolute_manifest_path() {
    let script = repo_root().join("scripts/fetch-wild-bash.sh");
    let dir = TempDir::new().unwrap();
    let manifest = dir.path().join("m.tsv");
    let abs = dir.path().join("abs.sh");
    std::fs::write(
        &manifest,
        format!(
            "https://github.com/o/r\t{}\t{}\tMIT\t{}\n",
            "a".repeat(40),
            abs.display(),
            "0".repeat(64)
        ),
    )
    .unwrap();
    let run = assert_cmd::Command::new("sh")
        .arg(&script)
        .arg(&manifest)
        .arg(dir.path().join("out"))
        .assert()
        .code(1);
    let err = String::from_utf8_lossy(&run.get_output().stderr).to_string();
    assert!(err.contains("unsafe path in manifest"), "{err}");
    assert!(!abs.exists() && !dir.path().join("out").exists());
}

/// Review round 1 on PR #1255 (lane 2 at 2c4eb7d): the verify path had no
/// test because the download host was fixed. `WILD_BASH_RAW_BASE` points the
/// script at a local directory; the pinned SHA-256 is still what decides.
fn fetch_from_local_mirror(body: &str, pinned: &str) -> (TempDir, assert_cmd::assert::Assert) {
    let dir = TempDir::new().unwrap();
    let commit = "c".repeat(40);
    let mirror = dir.path().join("mirror/o/r").join(&commit).join("bin");
    std::fs::create_dir_all(&mirror).unwrap();
    std::fs::write(mirror.join("a.sh"), body).unwrap();
    let manifest = dir.path().join("m.tsv");
    std::fs::write(
        &manifest,
        format!("https://github.com/o/r\t{commit}\tbin/a.sh\tMIT\t{pinned}\n"),
    )
    .unwrap();
    let run = assert_cmd::Command::new("sh")
        .arg(repo_root().join("scripts/fetch-wild-bash.sh"))
        .arg(&manifest)
        .arg(dir.path().join("out"))
        .env(
            "WILD_BASH_RAW_BASE",
            format!("file://{}", dir.path().join("mirror").display()),
        )
        .assert();
    (dir, run)
}

#[test]
fn test_LABEL_008_fetch_script_writes_a_file_whose_hash_matches() {
    let body = "echo own text\n";
    let (dir, run) = fetch_from_local_mirror(body, &script_hash(body));
    let run = run.success();
    let err = String::from_utf8_lossy(&run.get_output().stderr).to_string();
    assert!(err.contains("1 files verified"), "{err}");
    let dest = dir.path().join("out/o/r/bin/a.sh");
    assert_eq!(std::fs::read_to_string(&dest).unwrap(), body);
    assert!(!dir.path().join("out/o/r/bin/a.sh.part").exists());
}

#[test]
fn test_LABEL_008_fetch_script_refuses_a_file_whose_hash_differs() {
    let pinned = script_hash("echo own text\n");
    let (dir, run) = fetch_from_local_mirror("echo other text\n", &pinned);
    let run = run.code(1);
    let err = String::from_utf8_lossy(&run.get_output().stderr).to_string();
    assert!(
        err.contains("SHA-256 mismatch") && err.contains(&pinned),
        "{err}"
    );
    assert!(!dir.path().join("out/o/r/bin/a.sh").exists());
    assert!(!dir.path().join("out/o/r/bin/a.sh.part").exists());
}

#[test]
fn test_LABEL_008_fetch_script_stops_when_a_download_fails() {
    let body = "echo own text\n";
    let (dir, _) = fetch_from_local_mirror(body, &script_hash(body));
    let manifest = dir.path().join("two.tsv");
    let commit = "c".repeat(40);
    let sha = script_hash(body);
    std::fs::write(
        &manifest,
        format!(
            "https://github.com/o/r\t{commit}\tbin/gone.sh\tMIT\t{sha}\nhttps://github.com/o/r\t{commit}\tbin/a.sh\tMIT\t{sha}\n"
        ),
    )
    .unwrap();
    let out = dir.path().join("out2");
    let run = assert_cmd::Command::new("sh")
        .arg(repo_root().join("scripts/fetch-wild-bash.sh"))
        .arg(&manifest)
        .arg(&out)
        .env(
            "WILD_BASH_RAW_BASE",
            format!("file://{}", dir.path().join("mirror").display()),
        )
        .assert()
        .code(1);
    let err = String::from_utf8_lossy(&run.get_output().stderr).to_string();
    assert!(
        err.contains("download failed") && err.contains("bin/gone.sh"),
        "{err}"
    );
    // It stops at the first failure: the second row is not fetched.
    assert!(!out.join("o/r/bin/a.sh").exists());
    assert!(!out.join("o/r/bin/gone.sh.part").exists());
}

/// Runs the fetch script on one manifest row against a local mirror under
/// `dir`, writing to `out`.
fn fetch_row(
    dir: &std::path::Path,
    row: &str,
    out: &std::ffi::OsStr,
) -> assert_cmd::assert::Assert {
    let manifest = dir.join("row.tsv");
    std::fs::write(&manifest, row).unwrap();
    assert_cmd::Command::new("sh")
        .arg(repo_root().join("scripts/fetch-wild-bash.sh"))
        .arg(&manifest)
        .arg(out)
        .env(
            "WILD_BASH_RAW_BASE",
            format!("file://{}", dir.join("mirror").display()),
        )
        .assert()
}

/// Review round 2 on PR #1255 (lane 2 at 3c69c4e): the `..` case asserted only
/// a failure, which a failed download also gives. Here the mirror holds a
/// file where the `..` path resolves, with the pinned hash, so the fetch
/// would succeed and write outside the repo directory if the check were gone.
#[test]
fn test_LABEL_008_fetch_script_refuses_dot_dot_in_a_manifest_path() {
    let body = "echo own text\n";
    let sha = script_hash(body);
    let commit = "c".repeat(40);
    let dir = TempDir::new().unwrap();
    std::fs::create_dir_all(dir.path().join("mirror/o/r").join(&commit)).unwrap();
    std::fs::write(dir.path().join("mirror/o/r/escape.sh"), body).unwrap();
    let out = dir.path().join("out");
    let row = format!("https://github.com/o/r\t{commit}\t../escape.sh\tMIT\t{sha}\n");
    let run = fetch_row(dir.path(), &row, out.as_os_str()).code(1);
    let err = String::from_utf8_lossy(&run.get_output().stderr).to_string();
    assert!(err.contains("unsafe path in manifest"), "{err}");
    assert!(!out.exists(), "something was written under {out:?}");
}

#[test]
fn test_LABEL_008_fetch_script_refuses_dot_dot_in_a_repo_url() {
    let body = "echo own text\n";
    let sha = script_hash(body);
    let commit = "c".repeat(40);
    let dir = TempDir::new().unwrap();
    // Where `o/../r/<commit>/a.sh` resolves below the mirror.
    std::fs::create_dir_all(dir.path().join("mirror/r").join(&commit)).unwrap();
    std::fs::write(dir.path().join("mirror/r").join(&commit).join("a.sh"), body).unwrap();
    let out = dir.path().join("out");
    let row = format!("https://github.com/o/../r\t{commit}\ta.sh\tMIT\t{sha}\n");
    let run = fetch_row(dir.path(), &row, out.as_os_str()).code(1);
    let err = String::from_utf8_lossy(&run.get_output().stderr).to_string();
    assert!(err.contains("repo URL must not contain '..'"), "{err}");
    assert!(!out.exists(), "something was written under {out:?}");
}

/// An empty output directory would make every destination an absolute path.
#[test]
fn test_LABEL_008_fetch_script_refuses_an_empty_output_directory() {
    let body = "echo own text\n";
    let (dir, _) = fetch_from_local_mirror(body, &script_hash(body));
    let row = std::fs::read_to_string(dir.path().join("m.tsv")).unwrap();
    for empty in ["", "/", "//"] {
        let run = fetch_row(dir.path(), &row, std::ffi::OsStr::new(empty)).code(2);
        let err = String::from_utf8_lossy(&run.get_output().stderr).to_string();
        assert!(
            err.contains("out-dir must not be empty"),
            "{empty:?}: {err}"
        );
    }
}

/// `link/` names the directory the link points at, so a bare `-L` test on the
/// argument as given does not see the link.
#[test]
fn test_LABEL_008_fetch_script_refuses_a_linked_output_directory_with_a_trailing_slash() {
    let body = "echo own text\n";
    let (dir, _) = fetch_from_local_mirror(body, &script_hash(body));
    let row = std::fs::read_to_string(dir.path().join("m.tsv")).unwrap();
    let real = dir.path().join("real");
    std::fs::create_dir(&real).unwrap();
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    for tail in ["/", "//"] {
        let mut out = link.clone().into_os_string();
        out.push(tail);
        let run = fetch_row(dir.path(), &row, &out).code(1);
        let err = String::from_utf8_lossy(&run.get_output().stderr).to_string();
        assert!(err.contains("symbolic link"), "{tail}: {err}");
        assert_eq!(std::fs::read_dir(&real).unwrap().count(), 0, "{tail}");
    }
}

/// curl expands `[a-b]` and `{a,b}` in a URL unless told not to; a manifest
/// path holding them must be fetched as written.
#[test]
fn test_LABEL_008_fetch_script_takes_glob_characters_in_a_path_literally() {
    let body = "echo own text\n";
    let sha = script_hash(body);
    let commit = "c".repeat(40);
    let dir = TempDir::new().unwrap();
    let bin = dir.path().join("mirror/o/r").join(&commit).join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("[ab]{c,d}.sh"), body).unwrap();
    std::fs::write(bin.join("ac.sh"), "echo the wrong file\n").unwrap();
    let out = dir.path().join("out");
    let row = format!("https://github.com/o/r\t{commit}\tbin/[ab]{{c,d}}.sh\tMIT\t{sha}\n");
    fetch_row(dir.path(), &row, out.as_os_str()).success();
    assert_eq!(
        std::fs::read_to_string(out.join("o/r/bin/[ab]{c,d}.sh")).unwrap(),
        body
    );
    assert!(!out.join("o/r/bin/ac.sh").exists());
}
