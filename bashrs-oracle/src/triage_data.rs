//! Rows of the lint-triage training set (GH-1221, GH-1225).
//!
//! Reads the JSONL written by `bashrs corpus export-triage` and settles
//! diagnostics that two sources labelled. Contract:
//! `.pmat-work/1225/contract.json` (TRAIN-001, TRAIN-002).
//!
//! ## Conflict rule
//!
//! A diagnostic is the key `(script_hash, start_line, start_col, code)`. All
//! rows of one key become ONE row, the row of the source with the best
//! priority:
//!
//! `fix_history` > `shellcheck_diff` > `wild` > `mutation` > `corpus`
//!
//! A closed issue with a regression test is the strongest evidence, an
//! independent tool the next, a template class the next, and the assumption
//! that transpiler output is clean the last. Among rows of one source the
//! lower label wins, then the lower rule name, then the feature bits, so the
//! result does not depend on the order of the input. Rows of one key with the
//! winner's label are counted as merged duplicates; rows with another label
//! are counted as dropped conflicts, per losing source.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::triage::DiagnosticFeatures;
use crate::triage_labels::{Source, Split};

/// Error from reading rows or training.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct TrainError(pub String);

pub(crate) fn fail(message: impl Into<String>) -> TrainError {
    TrainError(message.into())
}

/// One labelled diagnostic.
#[derive(Debug, Clone, PartialEq)]
pub struct Sample {
    /// SHA-256 of the script text.
    pub script_hash: String,
    /// Which source labelled it.
    pub source: Source,
    /// Rule code.
    pub code: String,
    /// Start line.
    pub start_line: usize,
    /// Start column.
    pub start_col: usize,
    /// The 32 features.
    pub features: [f32; DiagnosticFeatures::SIZE],
    /// 0 false positive, 1 true defect.
    pub label: u8,
    /// Name of the label rule.
    pub label_rule: String,
    /// Split of the row.
    pub split: Split,
}

/// The 13 fields of one export line, in the order the export writes them.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRow {
    script_hash: String,
    source: String,
    code: String,
    #[allow(dead_code)]
    severity: String,
    start_line: usize,
    start_col: usize,
    #[allow(dead_code)]
    end_line: usize,
    #[allow(dead_code)]
    end_col: usize,
    #[allow(dead_code)]
    file_kind: String,
    features: Vec<f64>,
    label: u8,
    label_rule: String,
    split: String,
}

fn parse_source(name: &str) -> Option<Source> {
    Source::ALL.into_iter().find(|s| s.name() == name)
}

fn parse_split(name: &str) -> Option<Split> {
    Split::ALL.into_iter().find(|s| s.name() == name)
}

fn parse_features(values: &[f64]) -> Result<[f32; DiagnosticFeatures::SIZE], String> {
    if values.len() != DiagnosticFeatures::SIZE {
        return Err(format!(
            "{} features, expected {}",
            values.len(),
            DiagnosticFeatures::SIZE
        ));
    }
    let mut out = [0.0_f32; DiagnosticFeatures::SIZE];
    for (slot, &v) in out.iter_mut().zip(values) {
        if !v.is_finite() || !(0.0..=1.0).contains(&v) {
            return Err(format!("feature value {v} is not finite and in [0, 1]"));
        }
        *slot = v as f32;
    }
    Ok(out)
}

fn is_hash(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn sample_of(raw: RawRow) -> Result<Sample, String> {
    if !is_hash(&raw.script_hash) {
        return Err("script_hash is not 64 lowercase hex digits".to_string());
    }
    if raw.label > 1 {
        return Err(format!("label {} is not 0 or 1", raw.label));
    }
    let source =
        parse_source(&raw.source).ok_or_else(|| format!("unknown source `{}`", raw.source))?;
    let split = parse_split(&raw.split).ok_or_else(|| format!("unknown split `{}`", raw.split))?;
    Ok(Sample {
        features: parse_features(&raw.features)?,
        script_hash: raw.script_hash,
        source,
        code: raw.code,
        start_line: raw.start_line,
        start_col: raw.start_col,
        label: raw.label,
        label_rule: raw.label_rule,
        split,
    })
}

/// Read the export. Every fault is an error that names its line; a script
/// hash in two splits is an error (the export never writes one).
pub fn parse_rows(text: &str) -> Result<Vec<Sample>, TrainError> {
    let mut samples = Vec::new();
    let mut split_of: BTreeMap<String, Split> = BTreeMap::new();
    for (i, line) in text.lines().enumerate() {
        let n = i + 1;
        let raw: RawRow = serde_json::from_str(line).map_err(|e| fail(format!("line {n}: {e}")))?;
        let sample = sample_of(raw).map_err(|e| fail(format!("line {n}: {e}")))?;
        let seen = *split_of
            .entry(sample.script_hash.clone())
            .or_insert(sample.split);
        if seen != sample.split {
            return Err(fail(format!(
                "line {n}: script {} is in splits {} and {}",
                sample.script_hash,
                seen.name(),
                sample.split.name()
            )));
        }
        samples.push(sample);
    }
    if samples.is_empty() {
        return Err(fail("the input has no rows"));
    }
    Ok(samples)
}

/// Priority of a source in the conflict rule; lower wins.
pub fn priority(source: Source) -> u8 {
    match source {
        Source::FixHistory => 0,
        Source::ShellcheckDiff => 1,
        Source::Wild => 2,
        Source::Mutation => 3,
        Source::Corpus => 4,
    }
}

/// What the conflict rule did to one set of rows.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ResolveStats {
    /// Rows read.
    pub input_rows: usize,
    /// Diagnostics kept (one row each).
    pub kept: usize,
    /// Rows dropped because another row of the key had the same label.
    pub merged_same_label: usize,
    /// Rows dropped because another row of the key had a different label.
    pub dropped_conflicting: usize,
    /// `dropped_conflicting` per losing source.
    pub dropped_conflicting_by_source: BTreeMap<String, usize>,
}

type Key<'a> = (&'a str, usize, usize, &'a str);

fn key(s: &Sample) -> Key<'_> {
    (&s.script_hash, s.start_line, s.start_col, &s.code)
}

type Rank<'a> = (u8, u8, &'a str, [u32; DiagnosticFeatures::SIZE]);

fn rank(s: &Sample) -> Rank<'_> {
    (
        priority(s.source),
        s.label,
        &s.label_rule,
        s.features.map(f32::to_bits),
    )
}

/// Apply the conflict rule. The result is ordered by key and does not depend
/// on the order of `samples`.
pub fn resolve(samples: &[Sample]) -> (Vec<Sample>, ResolveStats) {
    let mut groups: BTreeMap<Key<'_>, Vec<&Sample>> = BTreeMap::new();
    for s in samples {
        groups.entry(key(s)).or_default().push(s);
    }
    let mut stats = ResolveStats {
        input_rows: samples.len(),
        ..ResolveStats::default()
    };
    let mut kept = Vec::with_capacity(groups.len());
    for mut group in groups.into_values() {
        group.sort_by(|a, b| rank(a).cmp(&rank(b)));
        let winner = group[0];
        for loser in &group[1..] {
            if loser.label == winner.label {
                stats.merged_same_label += 1;
            } else {
                stats.dropped_conflicting += 1;
                *stats
                    .dropped_conflicting_by_source
                    .entry(loser.source.name().to_string())
                    .or_insert(0) += 1;
            }
        }
        kept.push(winner.clone());
    }
    stats.kept = kept.len();
    (kept, stats)
}

/// Rows of one split.
pub fn in_split(samples: &[Sample], split: Split) -> Vec<Sample> {
    samples
        .iter()
        .filter(|s| s.split == split)
        .cloned()
        .collect()
}

/// Rows without the given source.
pub fn without_source(samples: &[Sample], source: Source) -> Vec<Sample> {
    samples
        .iter()
        .filter(|s| s.source != source)
        .cloned()
        .collect()
}
