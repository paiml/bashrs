//! GH-1225: `bashrs corpus train-triage` trains the lint-triage baselines and
//! tree models and reports KILL-1.
//!
//! Contract: `.pmat-work/1225/contract.json` (TRAIN-001..TRAIN-011) and
//! `contracts/lint-triage-v1.yaml`. The pure rules are tested in
//! `bashrs-oracle` (`triage_train_tests.rs`, `triage_model_tests.rs`); these
//! tests drive the real binary on rows made here (every script text is ours).
//!
//! Run with `cargo test -p bashrs --features oracle --test cli_train_triage_1225`.
#![cfg(feature = "oracle")]
#![allow(non_snake_case, clippy::unwrap_used, clippy::expect_used)]

use bashrs_oracle::triage_labels::{script_hash, split_of_hash};
use serde_json::Value;
use std::path::PathBuf;
use tempfile::TempDir;

#[allow(deprecated)]
fn bashrs_cmd() -> assert_cmd::Command {
    assert_cmd::cargo_bin_cmd!("bashrs")
}

const CODES: [&str; 4] = ["SC2086", "SC2046", "DET001", "SEC010"];
const SOURCES: [&str; 3] = ["corpus", "mutation", "shellcheck_diff"];

/// `n` rows whose label is a function of features 0 and 1.
fn rows_text(n: usize) -> String {
    let mut state = 12_345_u64;
    let mut next = move || {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) as f64 / (1_u64 << 31) as f64
    };
    let mut out = String::new();
    for i in 0..n {
        let features: Vec<f64> = (0..32).map(|_| next()).collect();
        let label = u8::from(features[0] > 0.6 && features[1] > 0.5);
        let hash = script_hash(&format!("cli-train-{i}"));
        let row = serde_json::json!({
            "script_hash": hash,
            "source": SOURCES[i % SOURCES.len()],
            "code": CODES[i % CODES.len()],
            "severity": "warning",
            "start_line": 1 + i % 5,
            "start_col": 1,
            "end_line": 1 + i % 5,
            "end_col": 4,
            "file_kind": "shell",
            "features": features,
            "label": label,
            "label_rule": "fixture",
            "split": split_of_hash(&hash).name(),
        });
        out.push_str(&row.to_string());
        out.push('\n');
    }
    out
}

struct Run {
    dir: TempDir,
}

impl Run {
    fn new() -> Self {
        let dir = TempDir::new().unwrap();
        std::fs::write(dir.path().join("rows.jsonl"), rows_text(900)).unwrap();
        Self { dir }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn command(&self, tag: &str) -> assert_cmd::Command {
        let mut cmd = bashrs_cmd();
        cmd.args(["corpus", "train-triage", "--input"])
            .arg(self.path("rows.jsonl"))
            .arg("--out")
            .arg(self.path(&format!("model-{tag}.bin")))
            .arg("--report")
            .arg(self.path(&format!("report-{tag}.json")));
        cmd
    }

    fn report(&self, tag: &str) -> Vec<u8> {
        std::fs::read(self.path(&format!("report-{tag}.json"))).unwrap()
    }

    fn model(&self, tag: &str) -> Vec<u8> {
        std::fs::read(self.path(&format!("model-{tag}.bin"))).unwrap()
    }
}

fn json(bytes: &[u8]) -> Value {
    serde_json::from_slice(bytes).unwrap()
}

// TRAIN-001 -----------------------------------------------------------------

#[test]
fn test_TRAIN_001_writes_report_and_model() {
    let run = Run::new();
    run.command("a").assert().success();
    let report = json(&run.report("a"));
    assert_eq!(report["schema"], "bashrs-lint-triage-train-report/1");
    assert_eq!(report["seed"], 42);
    for name in ["majority", "keyword", "keyword_family", "knn"] {
        assert!(
            report["baselines"][name]["quality"]["test_mcc"].is_number(),
            "{name}"
        );
    }
    for name in ["decision_tree", "random_forest", "gradient_boosting"] {
        assert!(
            report["models"][name]["quality"]["test_mcc"].is_number(),
            "{name}"
        );
        assert!(report["models"][name]["size_bytes"].as_u64().unwrap() > 0);
        assert_eq!(report["ablation"][name].as_object().unwrap().len(), 5);
    }
    assert!(report["kill_1"]["triggered"].is_boolean());
    assert!(
        report["splits"]["test"]["resolved"]["rows"]
            .as_u64()
            .unwrap()
            > 0
    );
}

#[test]
fn test_TRAIN_001_model_file_is_the_selected_model_in_the_compact_format() {
    let run = Run::new();
    run.command("a").assert().success();
    let report = json(&run.report("a"));
    let model = run.model("a");
    assert_eq!(&model[..4], b"BTM1");
    let selected = report["selected_model"].as_str().unwrap();
    assert_eq!(
        report["models"][selected]["size_bytes"].as_u64().unwrap(),
        model.len() as u64,
        "the reported size is the file size"
    );
    let loaded = bashrs_oracle::triage_model::TriageModel::from_bytes(&model).unwrap();
    assert!(loaded.tree_count() >= 1);
}

#[test]
fn test_TRAIN_001_summary_goes_to_stderr_with_kill_1_and_speed() {
    let run = Run::new();
    let out = run.command("a").assert().success().get_output().clone();
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(stderr.contains("KILL-1:"), "{stderr}");
    assert!(stderr.contains("predictions per second"), "{stderr}");
    assert!(stderr.contains("random_forest"), "{stderr}");
    assert!(out.stdout.is_empty());
}

// TRAIN-010 : determinism ----------------------------------------------------

#[test]
fn test_TRAIN_010_two_runs_are_byte_identical() {
    let run = Run::new();
    run.command("a").assert().success();
    run.command("b").assert().success();
    assert_eq!(run.report("a"), run.report("b"));
    assert_eq!(run.model("a"), run.model("b"));
}

#[test]
fn test_TRAIN_010_one_thread_and_eight_threads_are_byte_identical() {
    let run = Run::new();
    run.command("one")
        .env("RAYON_NUM_THREADS", "1")
        .assert()
        .success();
    run.command("eight")
        .env("RAYON_NUM_THREADS", "8")
        .assert()
        .success();
    assert_eq!(run.report("one"), run.report("eight"));
    assert_eq!(run.model("one"), run.model("eight"));
}

#[test]
fn test_TRAIN_010_the_seed_changes_the_forest_and_is_recorded() {
    let run = Run::new();
    run.command("a").assert().success();
    run.command("b").args(["--seed", "7"]).assert().success();
    let (a, b) = (json(&run.report("a")), json(&run.report("b")));
    assert_eq!(b["seed"], 7);
    assert_eq!(a["models"]["decision_tree"], b["models"]["decision_tree"]);
    assert_ne!(a["models"]["random_forest"], b["models"]["random_forest"]);
}

// TRAIN-006 : speed stays out of the report ---------------------------------------

#[test]
fn test_TRAIN_006_speed_is_not_in_the_report_and_goes_to_the_perf_file() {
    let run = Run::new();
    run.command("a")
        .arg("--perf")
        .arg(run.path("perf.txt"))
        .assert()
        .success();
    let report = String::from_utf8(run.report("a")).unwrap();
    assert!(!report.contains("per_second"));
    assert!(!report.contains("seconds"));
    let perf = std::fs::read_to_string(run.path("perf.txt")).unwrap();
    assert!(perf.contains("decision_tree:"), "{perf}");
    assert!(perf.contains("knn:"), "{perf}");
    let rates: Vec<f64> = perf
        .lines()
        .filter_map(|l| l.rsplit(": ").next()?.trim().parse().ok())
        .collect();
    assert!(rates.len() >= 7 && rates.iter().all(|&r| r > 0.0), "{perf}");
}

// Errors --------------------------------------------------------------------------

fn assert_no_outputs(run: &Run) {
    assert!(!run.path("report-a.json").exists());
    assert!(!run.path("model-a.bin").exists());
}

#[test]
fn test_TRAIN_001_missing_input_fails_and_writes_nothing() {
    let run = Run::new();
    std::fs::remove_file(run.path("rows.jsonl")).unwrap();
    run.command("a")
        .assert()
        .failure()
        .stderr(predicates::str::contains("cannot read"));
    assert_no_outputs(&run);
}

#[test]
fn test_TRAIN_001_a_bad_row_fails_with_its_line_number() {
    let run = Run::new();
    let mut text = rows_text(30);
    text.push_str("{\"script_hash\": 1}\n");
    std::fs::write(run.path("rows.jsonl"), text).unwrap();
    run.command("a")
        .assert()
        .failure()
        .stderr(predicates::str::contains("line 31"));
    assert_no_outputs(&run);
}

#[test]
fn test_TRAIN_001_empty_input_fails() {
    let run = Run::new();
    std::fs::write(run.path("rows.jsonl"), "").unwrap();
    run.command("a")
        .assert()
        .failure()
        .stderr(predicates::str::contains("no rows"));
    assert_no_outputs(&run);
}

#[test]
fn test_TRAIN_001_required_flags_are_required() {
    for missing in ["--input", "--out", "--report"] {
        let mut args: Vec<String> = vec!["corpus".into(), "train-triage".into()];
        for (flag, value) in [("--input", "i"), ("--out", "o"), ("--report", "r")] {
            if flag != missing {
                args.push(flag.into());
                args.push(value.into());
            }
        }
        bashrs_cmd().args(&args).assert().failure();
    }
}

// TRAIN-011 : the export feeds the trainer ---------------------------------------------

#[test]
fn test_TRAIN_011_a_real_export_is_readable_by_the_trainer() {
    let dir = TempDir::new().unwrap();
    let rows = dir.path().join("rows.jsonl");
    bashrs_cmd()
        .args(["corpus", "export-triage", "--limit", "150", "--output"])
        .arg(&rows)
        .assert()
        .success();
    let report = dir.path().join("report.json");
    let out = bashrs_cmd()
        .args(["corpus", "train-triage", "--input"])
        .arg(&rows)
        .arg("--out")
        .arg(dir.path().join("model.bin"))
        .arg("--report")
        .arg(&report)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stderr}");
    assert_eq!(
        json(&std::fs::read(&report).unwrap())["schema"],
        "bashrs-lint-triage-train-report/1"
    );
}

// TRAIN-008 : no tree model ---------------------------------------------------

#[test]
fn test_TRAIN_008_no_tree_model_writes_the_report_and_fails() {
    let run = Run::new();
    // Every label 0: no tree model can be trained on one class.
    let one_class: String = rows_text(900)
        .lines()
        .map(|line| {
            let mut row: Value = serde_json::from_str(line).unwrap();
            row["label"] = serde_json::json!(0);
            format!("{row}\n")
        })
        .collect();
    std::fs::write(run.path("rows.jsonl"), one_class).unwrap();
    // A model file from an earlier run must not survive beside a "no model" report.
    std::fs::write(run.path("model-a.bin"), b"stale").unwrap();
    run.command("a")
        .assert()
        .failure()
        .stderr(predicates::str::contains("no tree model could be trained"));
    let report = json(&run.report("a"));
    assert_eq!(report["kill_1"]["triggered"], true);
    assert!(report["kill_1"]["best_tree_model"].is_null());
    assert!(report["selected_model"].is_null());
    assert!(
        !run.path("model-a.bin").exists(),
        "no model file is written"
    );
}

fn train_with(run: &Run, out: &std::path::Path, report: &std::path::Path) -> assert_cmd::Command {
    let mut cmd = bashrs_cmd();
    cmd.args(["corpus", "train-triage", "--input"])
        .arg(run.path("rows.jsonl"))
        .arg("--out")
        .arg(out)
        .arg("--report")
        .arg(report);
    cmd
}

#[test]
fn test_TRAIN_001_paths_naming_one_file_are_refused_before_any_write() {
    let run = Run::new();
    let rows = std::fs::read(run.path("rows.jsonl")).unwrap();
    let input = run.path("rows.jsonl");
    // The same file under another spelling counts as the same file.
    let alias = run.dir.path().join(".").join("rows.jsonl");
    let (model, report) = (run.path("model-a.bin"), run.path("report-a.json"));
    let cases: [(&std::path::Path, &std::path::Path); 4] = [
        (&input, &report),
        (&alias, &report),
        (&model, &input),
        (&model, &model),
    ];
    for (out, rep) in cases {
        train_with(&run, out, rep)
            .assert()
            .failure()
            .stderr(predicates::str::contains("name the same file"));
        assert_eq!(std::fs::read(&input).unwrap(), rows, "input is untouched");
        assert_no_outputs(&run);
    }
    // --perf is an output too.
    train_with(&run, &model, &report)
        .arg("--perf")
        .arg(&report)
        .assert()
        .failure()
        .stderr(predicates::str::contains("name the same file"));
    assert_no_outputs(&run);
}

#[cfg(unix)]
#[test]
fn test_TRAIN_001_a_dangling_symlink_output_is_refused_before_any_write() {
    use std::os::unix::fs::symlink;
    // (flag that holds the link, flag that names the link's target)
    let cases = [
        ("--out", "--report"),
        ("--perf", "--report"),
        ("--report", "--out"),
    ];
    for (link_flag, target_flag) in cases {
        let run = Run::new();
        let rows = std::fs::read(run.path("rows.jsonl")).unwrap();
        let link = run.path("link");
        let mut paths = std::collections::HashMap::new();
        paths.insert("--out", run.path("model-a.bin"));
        paths.insert("--report", run.path("report-a.json"));
        paths.insert("--perf", run.path("perf-a.txt"));
        let target = paths[target_flag].clone();
        symlink(&target, &link).unwrap();
        paths.insert(link_flag, link.clone());

        let mut cmd = train_with(&run, &paths["--out"], &paths["--report"]);
        if link_flag == "--perf" {
            cmd.arg("--perf").arg(&paths["--perf"]);
        }
        let assert = cmd
            .assert()
            .failure()
            .stderr(predicates::str::contains(link_flag))
            .stderr(predicates::str::contains("symbolic link"));
        let stderr = String::from_utf8_lossy(&assert.get_output().stderr).to_string();
        assert!(stderr.contains(&link.display().to_string()), "{stderr}");

        assert_eq!(std::fs::read(run.path("rows.jsonl")).unwrap(), rows);
        let meta = std::fs::symlink_metadata(&link).unwrap();
        assert!(meta.file_type().is_symlink(), "{link_flag}: link kept");
        assert!(!link.exists(), "{link_flag}: link still dangles");
        for name in ["model-a.bin", "report-a.json", "perf-a.txt"] {
            assert!(!run.path(name).exists(), "{link_flag}: {name} was written");
        }
    }
}

#[cfg(unix)]
#[test]
fn test_TRAIN_001_a_symlink_to_an_existing_file_is_not_refused_as_dangling() {
    use std::os::unix::fs::symlink;
    let run = Run::new();
    std::fs::write(run.path("target.bin"), b"old").unwrap();
    symlink(run.path("target.bin"), run.path("good")).unwrap();
    let out = train_with(&run, &run.path("good"), &run.path("report-a.json"))
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!stderr.contains("symbolic link"), "{stderr}");
}

#[test]
fn test_TRAIN_008_a_stale_model_that_cannot_be_removed_does_not_hide_the_reason() {
    let run = Run::new();
    let one_class: String = rows_text(900)
        .lines()
        .map(|line| {
            let mut row: Value = serde_json::from_str(line).unwrap();
            row["label"] = serde_json::json!(0);
            format!("{row}\n")
        })
        .collect();
    std::fs::write(run.path("rows.jsonl"), one_class).unwrap();
    // A directory at --out cannot be removed as a file.
    std::fs::create_dir(run.path("model-a.bin")).unwrap();
    run.command("a")
        .assert()
        .failure()
        .stderr(predicates::str::contains("no tree model could be trained"))
        .stderr(predicates::str::contains("cannot remove"))
        .stderr(predicates::str::contains("KILL-1"));
    assert_eq!(json(&run.report("a"))["kill_1"]["triggered"], true);
}
