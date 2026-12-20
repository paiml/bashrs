//! Label pipeline for the lint-triage model (GH-1221, GH-1224).
//!
//! `bashrs corpus export-triage` joins five label sources into one JSONL file,
//! one line per lint diagnostic. This module holds the pure part: the row, the
//! hash, the split rule, the label rules and the serialisation. It has no
//! dependency on the `bashrs` crate; the command in `rash/` runs the linter and
//! `shellcheck`, hands the findings here and writes what comes back.
//!
//! Contract: `contracts/lint-triage-v1.yaml` (F-LT-010, F-LT-015..F-LT-018).
//!
//! ## Row
//!
//! `script_hash`, `source`, `code`, `severity`, `start_line`, `start_col`,
//! `end_line`, `end_col`, `file_kind`, `features` (the 32 values of
//! [`DiagnosticFeatures::extract`]), `label` (0 = false positive, 1 = true
//! defect), `label_rule` and `split`, in that order.
//!
//! ## Split
//!
//! A pure function of `script_hash`: the first byte mod 10, `0..=7` train, `8`
//! val, `9` test. A script hash with a row of source `wild` is `test` for every
//! source. One script text is therefore never in two splits.
//!
//! ## Label rules
//!
//! | source           | rule                      | label | when                                                                 |
//! |------------------|---------------------------|-------|----------------------------------------------------------------------|
//! | `corpus`         | `clean_corpus`            | 0     | any diagnostic on the stripped transpiled output of a corpus entry   |
//! | `mutation`       | `mutation_class_match`    | 1     | the code is in the family of the generated class (below)             |
//! | `shellcheck_diff`| `shellcheck_agrees`       | 1     | `SC####` code, shellcheck reports it on the diagnostic's start line  |
//! | `shellcheck_diff`| `shellcheck_silent`       | 0     | `SC####` code, shellcheck ran and reports it nowhere in the file     |
//! | `fix_history`    | `fixed_false_positive`    | 0     | seed row with label 0, linter no longer reports it at that line      |
//! | `fix_history`    | `regression_true_positive`| 1     | seed row with label 1, linter reports it at that line                |
//! | `wild`           | `shellcheck_agrees` / `shellcheck_silent` | as above | the two shellcheck rules, source `wild` |
//!
//! Every other combination gives no row. Mutation classes: non-deterministic
//! matches `DET*`, non-idempotent `IDEM*`, unsafe `SEC*`, needs-quoting
//! `SC2086`.
//!
//! ## Known weaknesses
//!
//! - `clean_corpus` assumes transpiler output has no true defect.
//! - `mutation_class_match` trusts the template class, not the reason the rule
//!   fired.
//! - `shellcheck_silent` is also 0 for a code shellcheck renamed or never had,
//!   and `-s sh` is forced, so a bash-only script is read as sh.
//! - A diagnostic labelled by two sources can carry two different labels; the
//!   summary counts those and the file keeps both rows.
//! - A `fixed_false_positive` row is a synthetic diagnostic, not one the
//!   linter produced.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::triage::{DiagnosticFeatures, DiagnosticInput, FileKind};

/// Failure to read an input or to write the export.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct LabelError(pub String);

/// Where a row's label came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// Transpiled corpus output, trusted clean.
    Corpus,
    /// Seeded generator or external mutation file.
    Mutation,
    /// Agreement with `shellcheck` on a corpus or mutation script.
    ShellcheckDiff,
    /// Regression fragment of a closed issue.
    FixHistory,
    /// Real-world script fetched by reference.
    Wild,
}

impl Source {
    /// All sources, in output order.
    pub const ALL: [Source; 5] = [
        Source::Corpus,
        Source::Mutation,
        Source::ShellcheckDiff,
        Source::FixHistory,
        Source::Wild,
    ];

    /// Name as written in the `source` field.
    pub fn name(self) -> &'static str {
        match self {
            Source::Corpus => "corpus",
            Source::Mutation => "mutation",
            Source::ShellcheckDiff => "shellcheck_diff",
            Source::FixHistory => "fix_history",
            Source::Wild => "wild",
        }
    }
}

/// Which side of the train/validation/test cut a script is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Split {
    /// Training data.
    Train,
    /// Validation data: the operating threshold is chosen here.
    Val,
    /// Held-out test data.
    Test,
}

impl Split {
    /// All splits.
    pub const ALL: [Split; 3] = [Split::Train, Split::Val, Split::Test];

    /// Name as written in the `split` field.
    pub fn name(self) -> &'static str {
        match self {
            Split::Train => "train",
            Split::Val => "val",
            Split::Test => "test",
        }
    }
}

/// One lint diagnostic as the export sees it, with no `bashrs` type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// Rule code, for example `SC2086`.
    pub code: String,
    /// Lowercase severity name: info, note, perf, risk, warning or error.
    pub severity: String,
    /// First line, 1-based.
    pub start_line: usize,
    /// First column, 1-based.
    pub start_col: usize,
    /// Last line, 1-based.
    pub end_line: usize,
    /// End column, 1-based.
    pub end_col: usize,
}

/// A label and the rule that produced it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Label {
    /// 0 = false positive, 1 = true defect.
    pub value: u8,
    /// Short name of the rule.
    pub rule: &'static str,
}

/// One line of the export.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TriageRow {
    /// SHA-256 of the script text, 64 lowercase hex characters.
    pub script_hash: String,
    /// Label source.
    pub source: Source,
    /// Rule code.
    pub code: String,
    /// Lowercase severity name.
    pub severity: String,
    /// First line, 1-based.
    pub start_line: usize,
    /// First column, 1-based.
    pub start_col: usize,
    /// Last line, 1-based.
    pub end_line: usize,
    /// End column, 1-based.
    pub end_col: usize,
    /// Kind of file; `shell` for every row today.
    pub file_kind: &'static str,
    /// The 32 values of `DiagnosticFeatures::extract`.
    pub features: [f32; DiagnosticFeatures::SIZE],
    /// 0 = false positive, 1 = true defect.
    pub label: u8,
    /// Rule that produced the label.
    pub label_rule: &'static str,
    /// Train, val or test.
    pub split: Split,
}

/// Hex SHA-256 of the script text.
pub fn script_hash(text: &str) -> String {
    let digest = Sha256::digest(text.as_bytes());
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// Split of a script hash: first byte mod 10; 0-7 train, 8 val, 9 test.
///
/// A string that does not start with two hex digits is `train`; the hashes
/// this module writes never are.
pub fn split_of_hash(hash: &str) -> Split {
    let byte = hash
        .get(..2)
        .and_then(|h| u8::from_str_radix(h, 16).ok())
        .unwrap_or(0);
    match byte % 10 {
        8 => Split::Val,
        9 => Split::Test,
        _ => Split::Train,
    }
}

/// Ordinal 0..=3 the feature extractor takes for a lowercase severity name:
/// info and note 0, perf and risk 1, warning 2, error 3; any other name 0.
pub fn severity_ordinal(name: &str) -> u8 {
    match name {
        "error" => 3,
        "warning" => 2,
        "perf" | "risk" => 1,
        _ => 0,
    }
}

/// Name of a file kind as written in `file_kind`.
pub fn file_kind_name(kind: FileKind) -> &'static str {
    match kind {
        FileKind::Shell => "shell",
        FileKind::Makefile => "makefile",
        FileKind::Dockerfile => "dockerfile",
    }
}

/// Class a mutated script was generated for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MutationClass {
    /// Missing quotes: `SC2086`.
    NeedsQuoting,
    /// Non-deterministic: `DET*`.
    NonDeterministic,
    /// Non-idempotent: `IDEM*`.
    NonIdempotent,
    /// Unsafe: `SEC*`.
    Unsafe,
}

impl MutationClass {
    /// Class for the five-way safety index (0 safe has none).
    pub fn from_index(index: u64) -> Option<Self> {
        match index {
            1 => Some(Self::NeedsQuoting),
            2 => Some(Self::NonDeterministic),
            3 => Some(Self::NonIdempotent),
            4 => Some(Self::Unsafe),
            _ => None,
        }
    }

    /// Class for a name such as `non-deterministic`; `_` and case are ignored.
    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().replace('_', "-").as_str() {
            "needs-quoting" => Some(Self::NeedsQuoting),
            "non-deterministic" => Some(Self::NonDeterministic),
            "non-idempotent" => Some(Self::NonIdempotent),
            "unsafe" => Some(Self::Unsafe),
            _ => None,
        }
    }

    /// Whether a rule code is in the family this class stands for.
    pub fn matches(self, code: &str) -> bool {
        match self {
            Self::NeedsQuoting => code == "SC2086",
            Self::NonDeterministic => code.starts_with("DET"),
            Self::NonIdempotent => code.starts_with("IDEM"),
            Self::Unsafe => code.starts_with("SEC"),
        }
    }
}

/// `clean_corpus`: every diagnostic on trusted transpiler output is a false positive.
pub fn clean_corpus_label(_finding: &Finding) -> Option<Label> {
    Some(Label {
        value: 0,
        rule: "clean_corpus",
    })
}

/// `mutation_class_match`: a diagnostic of the generated class's family is a true defect.
pub fn mutation_label(class: MutationClass, finding: &Finding) -> Option<Label> {
    class.matches(&finding.code).then_some(Label {
        value: 1,
        rule: "mutation_class_match",
    })
}

/// One finding of `shellcheck -f json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellcheckFinding {
    /// Code as `SC` and the number, for example `SC2086`.
    pub code: String,
    /// Line, 1-based.
    pub line: usize,
}

/// Read the output of `shellcheck -f json`: an array of objects with an
/// integer `code` and an integer `line`.
pub fn parse_shellcheck_json(text: &str) -> Result<Vec<ShellcheckFinding>, LabelError> {
    let value: serde_json::Value = serde_json::from_str(text)
        .map_err(|e| LabelError(format!("shellcheck output is not JSON: {e}")))?;
    let items = value
        .as_array()
        .ok_or_else(|| LabelError("shellcheck output is not a JSON array".to_string()))?;
    items.iter().map(shellcheck_item).collect()
}

fn shellcheck_item(item: &serde_json::Value) -> Result<ShellcheckFinding, LabelError> {
    let code = item.get("code").and_then(serde_json::Value::as_u64);
    let line = item.get("line").and_then(serde_json::Value::as_u64);
    match (code, line) {
        (Some(code), Some(line)) => Ok(ShellcheckFinding {
            code: format!("SC{code}"),
            line: usize::try_from(line).unwrap_or(usize::MAX),
        }),
        _ => Err(LabelError(
            "shellcheck finding without integer code and line".to_string(),
        )),
    }
}

/// Whether a code is `SC` and exactly four digits.
pub fn is_sc_code(code: &str) -> bool {
    code.strip_prefix("SC")
        .is_some_and(|n| n.len() == 4 && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The two shellcheck rules. `sc` is `None` when shellcheck did not run
/// cleanly on the script (then there is no label).
pub fn shellcheck_label(finding: &Finding, sc: Option<&[ShellcheckFinding]>) -> Option<Label> {
    if !is_sc_code(&finding.code) {
        return None;
    }
    let sc = sc?;
    let same_code = || sc.iter().filter(|s| s.code == finding.code);
    if same_code().any(|s| s.line == finding.start_line) {
        return Some(Label {
            value: 1,
            rule: "shellcheck_agrees",
        });
    }
    if same_code().next().is_none() {
        return Some(Label {
            value: 0,
            rule: "shellcheck_silent",
        });
    }
    None
}

/// Codes of the findings other than `findings[index]` that start on the same line.
pub fn neighbour_codes(findings: &[Finding], index: usize) -> Vec<&str> {
    let line = findings.get(index).map(|f| f.start_line);
    findings
        .iter()
        .enumerate()
        .filter(|(i, f)| *i != index && Some(f.start_line) == line)
        .map(|(_, f)| f.code.as_str())
        .collect()
}

/// Build one row: features, hash and the provisional split of the hash.
pub fn make_row(
    script: &str,
    kind: FileKind,
    source: Source,
    finding: &Finding,
    neighbours: &[&str],
    label: Label,
) -> TriageRow {
    let features = DiagnosticFeatures::extract(&DiagnosticInput {
        code: &finding.code,
        severity: severity_ordinal(&finding.severity),
        start_line: finding.start_line,
        start_col: finding.start_col,
        end_line: finding.end_line,
        end_col: finding.end_col,
        source: script,
        file_kind: kind,
        neighbour_codes: neighbours,
    });
    let script_hash = script_hash(script);
    let split = split_of_hash(&script_hash);
    TriageRow {
        script_hash,
        source,
        code: finding.code.clone(),
        severity: finding.severity.clone(),
        start_line: finding.start_line,
        start_col: finding.start_col,
        end_line: finding.end_line,
        end_col: finding.end_col,
        file_kind: file_kind_name(kind),
        features: features.features,
        label: label.value,
        label_rule: label.rule,
        split,
    }
}

/// One row per finding the label function accepts. Neighbours come from all
/// the findings on the script, not only the accepted ones.
pub fn build_rows(
    script: &str,
    kind: FileKind,
    source: Source,
    findings: &[Finding],
    label_for: &dyn Fn(&Finding) -> Option<Label>,
) -> Vec<TriageRow> {
    findings
        .iter()
        .enumerate()
        .filter_map(|(i, f)| {
            let label = label_for(f)?;
            let neighbours = neighbour_codes(findings, i);
            Some(make_row(script, kind, source, f, &neighbours, label))
        })
        .collect()
}

/// Serialise one row as a JSON line (no newline).
pub fn row_json(row: &TriageRow) -> Result<String, LabelError> {
    serde_json::to_string(row).map_err(|e| LabelError(format!("cannot serialise a row: {e}")))
}

/// Final split, order and duplicates.
///
/// A script hash with a `wild` row is `test` for every source; every other
/// hash keeps the split of its hash. Rows are ordered by (script_hash,
/// start_line, start_col, code, source, label_rule, label, serialised line),
/// so the result does not depend on the order of the input, and a row that
/// equals another in every field is kept once.
pub fn finalize(mut rows: Vec<TriageRow>) -> Result<Vec<TriageRow>, LabelError> {
    let wild: BTreeSet<String> = rows
        .iter()
        .filter(|r| r.source == Source::Wild)
        .map(|r| r.script_hash.clone())
        .collect();
    for row in &mut rows {
        row.split = if wild.contains(&row.script_hash) {
            Split::Test
        } else {
            split_of_hash(&row.script_hash)
        };
    }
    let mut keyed = Vec::with_capacity(rows.len());
    for row in rows {
        let line = row_json(&row)?;
        keyed.push((sort_key(&row), line, row));
    }
    keyed.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    keyed.dedup_by(|a, b| a.1 == b.1);
    Ok(keyed.into_iter().map(|(_, _, row)| row).collect())
}

type SortKey = (String, usize, usize, String, Source, &'static str, u8);

fn sort_key(row: &TriageRow) -> SortKey {
    (
        row.script_hash.clone(),
        row.start_line,
        row.start_col,
        row.code.clone(),
        row.source,
        row.label_rule,
        row.label,
    )
}

/// The rows as JSONL, one line each, each ending in a newline.
pub fn to_jsonl(rows: &[TriageRow]) -> Result<String, LabelError> {
    let mut out = String::new();
    for row in rows {
        out.push_str(&row_json(row)?);
        out.push('\n');
    }
    Ok(out)
}

/// Diagnostics (same script, line, column and code) that two rows label differently.
pub fn count_conflicts(rows: &[TriageRow]) -> usize {
    let mut labels: BTreeMap<(&str, usize, usize, &str), BTreeSet<u8>> = BTreeMap::new();
    for r in rows {
        labels
            .entry((&r.script_hash, r.start_line, r.start_col, &r.code))
            .or_default()
            .insert(r.label);
    }
    labels.values().filter(|set| set.len() > 1).count()
}

/// Text for stderr: rows per source, per label and per split, then the two
/// counts the rows cannot show.
pub fn render_summary(rows: &[TriageRow], contradicted: usize) -> String {
    let mut out = format!("triage rows: {}\n", rows.len());
    for source in Source::ALL {
        let n = rows.iter().filter(|r| r.source == source).count();
        out.push_str(&format!("  source {}: {n}\n", source.name()));
    }
    for label in [0_u8, 1] {
        let n = rows.iter().filter(|r| r.label == label).count();
        out.push_str(&format!("  label {label}: {n}\n"));
    }
    for split in Split::ALL {
        let n = rows.iter().filter(|r| r.split == split).count();
        out.push_str(&format!("  split {}: {n}\n", split.name()));
    }
    out.push_str(&format!(
        "fix-history rows contradicted by the linter: {contradicted}\n"
    ));
    out.push_str(&format!(
        "diagnostics labelled differently by two sources: {}\n",
        count_conflicts(rows)
    ));
    out
}

/// Indices of `limit` entries spread evenly over `total` (`i * total / limit`),
/// all of them when `limit >= total`, none when `limit` is 0.
pub fn sample_indices(total: usize, limit: usize) -> Vec<usize> {
    if limit >= total {
        return (0..total).collect();
    }
    (0..limit)
        .map(|i| (i as u128 * total as u128 / limit as u128) as usize)
        .collect()
}

#[cfg(test)]
#[path = "triage_labels_tests.rs"]
mod tests;
