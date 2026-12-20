//! Training run of the lint-triage model: baselines, tree models, label-source
//! ablation and the KILL-1 check (GH-1221, GH-1225).
//!
//! `bashrs corpus train-triage` reads the export of `corpus export-triage`,
//! calls [`train`] and writes the report and the selected model. Everything in
//! the report is a pure function of the input text and the seed; predictions
//! per second are measured apart by [`Trained::measure_speed`] and never enter
//! it. Contract: `.pmat-work/1225/contract.json`, `contracts/lint-triage-v1.yaml`.
//!
//! ## Rules
//!
//! - Rows are resolved by the conflict rule of `triage_data` (per split).
//! - Every scorer is judged by `triage_metrics::quality`: thresholds chosen on
//!   validation only, numbers on test.
//! - The model written is the tree model with the best validation MCC.
//! - **KILL-1** triggers when the best tree model by test MCC is below the
//!   keyword baseline MCC + 0.10, the keyword baseline being the higher of
//!   the two keyword variants. It is reported either way.
//! - The ablation drops one source at a time from the raw training rows,
//!   resolves what is left, retrains, and judges on the same validation and
//!   test rows.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::triage::DiagnosticFeatures;
use crate::triage_data::{
    fail, in_split, parse_rows, resolve, without_source, ResolveStats, Sample, TrainError,
};
use crate::triage_labels::{Source, Split};
use crate::triage_metrics::{quality, Quality};
use crate::triage_scorers::{
    train_keyword, train_knn, train_majority, train_tree, HyperParameters, Scorer, TreeKind, HYPER,
};

/// Margin the best tree model must have over the keyword baseline.
pub const KILL_1_MARGIN: f64 = 0.10;

/// Text of the conflict rule, as written to the report.
pub const CONFLICT_RULE: &str = "one row per (script_hash, start_line, start_col, code); the source with the best \
priority wins: fix_history > shellcheck_diff > wild > mutation > corpus; within a source the lower label, then the \
lower label_rule; rows with the winner's label are merged duplicates, others are dropped conflicts";

/// Result for one scorer: its quality or why it could not be trained.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ScorerReport {
    /// Quality on the held-out split.
    pub quality: Option<Quality>,
    /// Bytes (see `size_note`).
    pub size_bytes: Option<usize>,
    /// What `size_bytes` counts.
    pub size_note: Option<&'static str>,
    /// Why there is no quality.
    pub error: Option<String>,
}

impl ScorerReport {
    fn failed(error: TrainError) -> Self {
        Self {
            quality: None,
            size_bytes: None,
            size_note: None,
            error: Some(error.0),
        }
    }
}

/// Rows and positives of one set.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Count {
    /// Rows.
    pub rows: usize,
    /// Rows with label 1.
    pub positives: usize,
}

fn count(rows: &[Sample]) -> Count {
    Count {
        rows: rows.len(),
        positives: rows.iter().filter(|r| r.label == 1).count(),
    }
}

/// What the three splits hold, before and after the conflict rule.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SplitReport {
    /// Rows as read.
    pub raw: Count,
    /// Raw rows per source.
    pub raw_by_source: BTreeMap<String, Count>,
    /// Rows after the conflict rule.
    pub resolved: Count,
    /// Resolved rows per source.
    pub resolved_by_source: BTreeMap<String, Count>,
    /// What the rule did.
    pub conflicts: ResolveStats,
}

fn by_source(rows: &[Sample]) -> BTreeMap<String, Count> {
    Source::ALL
        .into_iter()
        .map(|s| {
            let part: Vec<Sample> = rows.iter().filter(|r| r.source == s).cloned().collect();
            (s.name().to_string(), count(&part))
        })
        .collect()
}

fn split_report(raw: &[Sample], resolved: &[Sample], conflicts: ResolveStats) -> SplitReport {
    SplitReport {
        raw: count(raw),
        raw_by_source: by_source(raw),
        resolved: count(resolved),
        resolved_by_source: by_source(resolved),
        conflicts,
    }
}

/// One ablation: the scorer retrained without one source.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AblationEntry {
    /// Raw training rows of the dropped source.
    pub raw_rows_removed: usize,
    /// Training rows left after the conflict rule.
    pub train_rows_after: usize,
    /// Result.
    pub result: ScorerReport,
}

/// KILL-1, from the measured numbers.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Kill1 {
    /// Test MCC of the keyword baseline (the higher variant).
    pub keyword_baseline_test_mcc: f64,
    /// Which variant that is.
    pub keyword_baseline_variant: &'static str,
    /// Margin required.
    pub required_margin: f64,
    /// Best tree model by test MCC.
    pub best_tree_model: Option<&'static str>,
    /// Its test MCC.
    pub best_tree_test_mcc: Option<f64>,
    /// `best_tree_test_mcc - keyword_baseline_test_mcc`.
    pub margin: Option<f64>,
    /// True when the model must not ship.
    pub triggered: bool,
    /// The model chosen by validation MCC.
    pub selected_model: Option<&'static str>,
    /// Its test MCC minus the keyword baseline's.
    pub selected_margin: Option<f64>,
}

/// Test rows whose rule code and feature vector never occur in the resolved
/// training rows: the part of the test split a lookup table cannot answer.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NovelTest {
    /// Test rows.
    pub test_rows: usize,
    /// Of those, rows with an exact (code, features) twin in training.
    pub exact_twins_in_train: usize,
    /// Rows left, and their positives.
    pub novel: Count,
    /// Quality of every scorer on the novel rows (thresholds still from validation).
    pub scorers: BTreeMap<String, Option<Quality>>,
    /// Best tree model's novel-row MCC minus the higher keyword variant's.
    pub best_tree_margin_over_keyword: Option<f64>,
}

/// The whole report.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Report {
    /// Format name.
    pub schema: &'static str,
    /// SHA-256 of the input text.
    pub input_sha256: String,
    /// Seed of the forest.
    pub seed: u64,
    /// Fixed hyper-parameters.
    pub hyper_parameters: HyperParameters,
    /// The conflict rule in words.
    pub conflict_rule: &'static str,
    /// Per split.
    pub splits: BTreeMap<String, SplitReport>,
    /// Baselines.
    pub baselines: BTreeMap<String, ScorerReport>,
    /// Tree models.
    pub models: BTreeMap<String, ScorerReport>,
    /// Model written to the model file.
    pub selected_model: Option<&'static str>,
    /// Ablation per scorer, then per dropped source.
    pub ablation: BTreeMap<String, BTreeMap<String, AblationEntry>>,
    /// KILL-1.
    pub kill_1: Kill1,
    /// The same scorers on the test rows with no exact twin in training.
    pub novel_test: NovelTest,
}

/// Predictions per second of one scorer; machine-dependent, kept out of the report.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Speed {
    /// Scorer name.
    pub name: String,
    /// Rows scored per second on the test split.
    pub predictions_per_second: f64,
}

/// A finished run.
pub struct Trained {
    /// The deterministic report.
    pub report: Report,
    /// Bytes of the selected model.
    pub model_bytes: Vec<u8>,
    scorers: Vec<(String, Scorer)>,
    test: Vec<Sample>,
}

impl Report {
    /// The report as pretty JSON with a final newline.
    pub fn to_json(&self) -> Result<String, TrainError> {
        let mut text = serde_json::to_string_pretty(self)
            .map_err(|e| fail(format!("cannot write the report: {e}")))?;
        text.push('\n');
        Ok(text)
    }
}

impl Trained {
    /// The report as pretty JSON with a final newline.
    pub fn report_json(&self) -> Result<String, TrainError> {
        self.report.to_json()
    }

    /// Time every scorer on the test rows: whole passes until `budget` has
    /// passed (at least one pass).
    pub fn measure_speed(&self, budget: Duration) -> Vec<Speed> {
        self.scorers
            .iter()
            .map(|(name, scorer)| Speed {
                name: name.clone(),
                predictions_per_second: speed_of(scorer, &self.test, budget),
            })
            .collect()
    }
}

fn speed_of(scorer: &Scorer, rows: &[Sample], budget: Duration) -> f64 {
    let start = Instant::now();
    let mut passes = 0_usize;
    loop {
        // A scorer that fails here failed during training and is not timed.
        if scorer.scores(rows).is_err() {
            return 0.0;
        }
        passes += 1;
        if start.elapsed() >= budget {
            break;
        }
    }
    let seconds = start.elapsed().as_secs_f64().max(1e-9);
    (passes * rows.len()) as f64 / seconds
}

/// Quality of a scorer on fixed validation and test rows.
fn judge(scorer: &Scorer, val: &[Sample], test: &[Sample]) -> Result<Quality, TrainError> {
    let labels = |rows: &[Sample]| rows.iter().map(|r| r.label).collect::<Vec<u8>>();
    Ok(quality(
        &scorer.scores(val)?,
        &labels(val),
        &scorer.scores(test)?,
        &labels(test),
    ))
}

fn report_of(scorer: Result<Scorer, TrainError>, val: &[Sample], test: &[Sample]) -> Judged {
    match scorer.and_then(|s| judge(&s, val, test).map(|q| (s, q))) {
        Ok((scorer, q)) => Judged {
            report: ScorerReport {
                quality: Some(q),
                size_bytes: Some(scorer.size_bytes()),
                size_note: Some(scorer.size_note()),
                error: None,
            },
            scorer: Some(scorer),
        },
        Err(e) => Judged {
            report: ScorerReport::failed(e),
            scorer: None,
        },
    }
}

struct Judged {
    report: ScorerReport,
    scorer: Option<Scorer>,
}

/// The rows a run works on, after the split and the conflict rule.
struct Data {
    train_raw: Vec<Sample>,
    train: Vec<Sample>,
    val: Vec<Sample>,
    test: Vec<Sample>,
    splits: BTreeMap<String, SplitReport>,
}

fn prepare(samples: &[Sample]) -> Result<Data, TrainError> {
    let mut parts = BTreeMap::new();
    let mut splits = BTreeMap::new();
    for split in Split::ALL {
        let raw = in_split(samples, split);
        let (resolved, stats) = resolve(&raw);
        splits.insert(
            split.name().to_string(),
            split_report(&raw, &resolved, stats),
        );
        parts.insert(split, (raw, resolved));
    }
    let mut take = |s: Split| parts.remove(&s).expect("every split was inserted");
    let (train_raw, train) = take(Split::Train);
    let (_, val) = take(Split::Val);
    let (_, test) = take(Split::Test);
    if train.is_empty() {
        return Err(fail("the training split has no rows"));
    }
    if test.is_empty() {
        return Err(fail("the test split has no rows"));
    }
    Ok(Data {
        train_raw,
        train,
        val,
        test,
        splits,
    })
}

fn input_sha256(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn ablate(data: &Data, kind: Option<TreeKind>, source: Source, seed: u64) -> AblationEntry {
    let raw_rows_removed = data.train_raw.iter().filter(|r| r.source == source).count();
    let (train, _) = resolve(&without_source(&data.train_raw, source));
    let scorer = match kind {
        Some(k) => train_tree(k, &train, seed),
        None => Ok(train_keyword(&train)),
    };
    AblationEntry {
        raw_rows_removed,
        train_rows_after: train.len(),
        result: report_of(scorer, &data.val, &data.test).report,
    }
}

fn ablation(data: &Data, seed: u64) -> BTreeMap<String, BTreeMap<String, AblationEntry>> {
    let mut out = BTreeMap::new();
    let kinds = TreeKind::ALL
        .into_iter()
        .map(|k| (k.name(), Some(k)))
        .chain([("keyword", None)]);
    for (name, kind) in kinds {
        let entries = Source::ALL
            .into_iter()
            .map(|s| (s.name().to_string(), ablate(data, kind, s, seed)))
            .collect();
        out.insert(name.to_string(), entries);
    }
    out
}

fn test_mcc(report: &ScorerReport) -> Option<f64> {
    report.quality.map(|q| q.test_mcc)
}

fn val_mcc(report: &ScorerReport) -> Option<f64> {
    report.quality.map(|q| q.val_mcc)
}

/// The model with the highest `pick`; the first of equals.
fn best_of(
    models: &BTreeMap<String, ScorerReport>,
    pick: fn(&ScorerReport) -> Option<f64>,
) -> Option<(&'static str, f64)> {
    let mut best: Option<(&'static str, f64)> = None;
    for kind in TreeKind::ALL {
        let Some(value) = models.get(kind.name()).and_then(pick) else {
            continue;
        };
        if best.is_none_or(|(_, b)| value > b) {
            best = Some((kind.name(), value));
        }
    }
    best
}

fn kill_1(
    baselines: &BTreeMap<String, ScorerReport>,
    models: &BTreeMap<String, ScorerReport>,
    selected: Option<&'static str>,
) -> Kill1 {
    let measured = |name: &str| baselines.get(name).and_then(test_mcc);
    // A keyword baseline that was not measured cannot be beaten: the criterion triggers.
    let baseline_known = measured("keyword").is_some() && measured("keyword_family").is_some();
    let get = |name: &str| measured(name).unwrap_or(0.0);
    let (keyword, family) = (get("keyword"), get("keyword_family"));
    let (variant, keyword_mcc) = if family > keyword {
        ("keyword_family", family)
    } else {
        ("keyword", keyword)
    };
    let best = best_of(models, test_mcc);
    let selected_mcc = selected.and_then(|n| models.get(n)).and_then(test_mcc);
    Kill1 {
        keyword_baseline_test_mcc: keyword_mcc,
        keyword_baseline_variant: variant,
        required_margin: KILL_1_MARGIN,
        best_tree_model: best.map(|b| b.0),
        best_tree_test_mcc: best.map(|b| b.1),
        margin: best.map(|b| b.1 - keyword_mcc),
        triggered: !baseline_known || best.is_none_or(|(_, m)| m < keyword_mcc + KILL_1_MARGIN),
        selected_model: selected,
        selected_margin: selected_mcc.map(|m| m - keyword_mcc),
    }
}

type TwinKey = (String, [u32; DiagnosticFeatures::SIZE]);

fn twin_key(s: &Sample) -> TwinKey {
    (s.code.clone(), s.features.map(f32::to_bits))
}

fn novel_test(data: &Data, scorers: &[(String, Scorer)]) -> NovelTest {
    let seen: BTreeSet<TwinKey> = data.train.iter().map(twin_key).collect();
    let novel: Vec<Sample> = data
        .test
        .iter()
        .filter(|s| !seen.contains(&twin_key(s)))
        .cloned()
        .collect();
    let results: BTreeMap<String, Option<Quality>> = scorers
        .iter()
        .map(|(name, s)| (name.clone(), judge(s, &data.val, &novel).ok()))
        .collect();
    let mcc = |name: &str| results.get(name).copied().flatten().map(|q| q.test_mcc);
    let keyword = ["keyword", "keyword_family"]
        .into_iter()
        .filter_map(mcc)
        .fold(None, |a: Option<f64>, m| Some(a.map_or(m, |a| a.max(m))));
    let tree = TreeKind::ALL
        .into_iter()
        .filter_map(|k| mcc(k.name()))
        .fold(None, |a: Option<f64>, m| Some(a.map_or(m, |a| a.max(m))));
    NovelTest {
        test_rows: data.test.len(),
        exact_twins_in_train: data.test.len() - novel.len(),
        novel: count(&novel),
        scorers: results,
        best_tree_margin_over_keyword: tree.zip(keyword).map(|(t, k)| t - k),
    }
}

/// What a run produced.
pub enum Outcome {
    /// A tree model trained: the report and the selected model.
    Trained(Box<Trained>),
    /// No tree model could be trained. The report is still complete (its
    /// KILL-1 section says "triggered"); there is no model to write.
    NoModel(Box<Report>),
}

/// Message used when no tree model could be trained.
pub const NO_TREE_MODEL: &str = "no tree model could be trained; see the report's errors";

/// Run everything on the text of an export.
///
/// Errors when the text is not a valid export, when the training or test
/// split is empty, or when no tree model could be trained. Use [`run`] to
/// get the report in that last case.
pub fn train(text: &str, seed: u64) -> Result<Trained, TrainError> {
    match run(text, seed)? {
        Outcome::Trained(trained) => Ok(*trained),
        Outcome::NoModel(_) => Err(fail(NO_TREE_MODEL)),
    }
}

/// Run everything on the text of an export and always build the report.
///
/// Errors when the text is not a valid export or when the training or test
/// split is empty.
pub fn run(text: &str, seed: u64) -> Result<Outcome, TrainError> {
    let samples = parse_rows(text)?;
    let data = prepare(&samples)?;
    let (val, test) = (&data.val, &data.test);

    let mut scorers: Vec<(String, Scorer)> = Vec::new();
    let mut baselines = BTreeMap::new();
    let mut models = BTreeMap::new();
    let baseline_runs: [(&str, Result<Scorer, TrainError>); 4] = [
        ("majority", Ok(train_majority(&data.train))),
        ("keyword", Ok(train_keyword(&data.train))),
        ("keyword_family", Ok(Scorer::KeywordFamily)),
        ("knn", train_knn(&data.train)),
    ];
    for (name, scorer) in baseline_runs {
        let judged = report_of(scorer, val, test);
        baselines.insert(name.to_string(), judged.report);
        scorers.extend(judged.scorer.map(|s| (name.to_string(), s)));
    }
    for kind in TreeKind::ALL {
        let judged = report_of(train_tree(kind, &data.train, seed), val, test);
        models.insert(kind.name().to_string(), judged.report);
        scorers.extend(judged.scorer.map(|s| (kind.name().to_string(), s)));
    }

    let selected = best_of(&models, val_mcc).map(|b| b.0);
    let model_bytes = match selected {
        Some(chosen) => Some(
            scorers
                .iter()
                .find(|(n, _)| n == chosen)
                .and_then(|(_, s)| s.model())
                .map(|m| m.to_bytes())
                .ok_or_else(|| fail("the selected model is missing"))?,
        ),
        None => None,
    };

    let report = Report {
        schema: "bashrs-lint-triage-train-report/1",
        input_sha256: input_sha256(text),
        seed,
        hyper_parameters: HYPER,
        conflict_rule: CONFLICT_RULE,
        splits: data.splits.clone(),
        kill_1: kill_1(&baselines, &models, selected),
        novel_test: novel_test(&data, &scorers),
        ablation: ablation(&data, seed),
        baselines,
        models,
        selected_model: selected,
    };
    Ok(match model_bytes {
        Some(model_bytes) => Outcome::Trained(Box::new(Trained {
            report,
            model_bytes,
            scorers,
            test: data.test,
        })),
        None => Outcome::NoModel(Box::new(report)),
    })
}

fn opt(value: Option<f64>) -> String {
    value.map_or_else(|| "n/a".to_string(), |v| format!("{v:.3}"))
}

fn summary_line(name: &str, r: &ScorerReport) -> String {
    match r.quality {
        Some(q) => {
            let (p, rec) = q
                .at_95_recall
                .map_or((None, None), |a| (a.test_precision, a.test_recall));
            format!(
                "  {name}: test MCC {:.3}, precision at 95% val recall {} (test recall {}), size {} bytes\n",
                q.test_mcc,
                opt(p),
                opt(rec),
                r.size_bytes.unwrap_or(0)
            )
        }
        None => format!("  {name}: {}\n", r.error.as_deref().unwrap_or("no result")),
    }
}

/// Plain-text summary of a report, for the terminal.
pub fn render_summary(report: &Report) -> String {
    let mut out = String::from("baselines:\n");
    for (name, r) in &report.baselines {
        out.push_str(&summary_line(name, r));
    }
    out.push_str("models:\n");
    for (name, r) in &report.models {
        out.push_str(&summary_line(name, r));
    }
    out.push_str("ablation (test MCC without one source):\n");
    for (name, per_source) in &report.ablation {
        let cells: Vec<String> = per_source
            .iter()
            .map(|(src, e)| format!("-{src} {}", opt(e.result.quality.map(|q| q.test_mcc))))
            .collect();
        out.push_str(&format!("  {name}: {}\n", cells.join(", ")));
    }
    let n = &report.novel_test;
    out.push_str(&format!(
        "test rows without an exact (code, features) twin in training: {} of {} ({} positives); best tree minus keyword on them: {}\n",
        n.novel.rows,
        n.test_rows,
        n.novel.positives,
        opt(n.best_tree_margin_over_keyword)
    ));
    let k = &report.kill_1;
    out.push_str(&format!(
        "KILL-1: {} (best tree {} {}, keyword baseline {} {:.3}, required margin {:.2})\n",
        if k.triggered {
            "TRIGGERED, the model must not ship"
        } else {
            "not triggered"
        },
        k.best_tree_model.unwrap_or("none"),
        opt(k.best_tree_test_mcc),
        k.keyword_baseline_variant,
        k.keyword_baseline_test_mcc,
        k.required_margin
    ));
    out.push_str(&format!(
        "selected model (best validation MCC): {}\n",
        report.selected_model.unwrap_or("none")
    ));
    out
}

#[cfg(test)]
#[path = "triage_train_tests.rs"]
mod tests;
