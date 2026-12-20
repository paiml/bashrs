//! Inputs of the triage label export (GH-1224): the fix-history seed, external
//! mutation files and the wild-bash manifest.
//!
//! Contract: `.pmat-work/1224/contract.json` (LABEL-005, LABEL-007..LABEL-009).
//!
//! ## fix_history
//!
//! `data/fix-history-seed.jsonl` holds our own text only: script fragments
//! taken from this repository's regression tests for closed lint issues. A row
//! is `{script, code, line, label, issue}` plus an optional `severity`.
//!
//! - `label` 0: a false positive that was fixed. The linter must NOT report
//!   `code` on `line` today. The row's diagnostic is synthetic, because the
//!   linter no longer produces it: severity from the row (default `warning`),
//!   columns 1 to one past the last character of the line. Its neighbour codes
//!   are those of the real diagnostics on that line.
//! - `label` 1: the control from the same test, a true defect the linter must
//!   still report on `line`. Its row uses the real diagnostic.
//!
//! A row the linter contradicts (a label 0 code still reported, a label 1 code
//! missing, a line outside the script) is dropped and counted.
//!
//! ## wild
//!
//! `data/wild-bash-manifest.tsv` names real-world scripts by repository,
//! pinned commit, path, SPDX licence and SHA-256; no third-party text is
//! stored. `scripts/fetch-wild-bash.sh` downloads them to
//! `<dir>/<owner>/<repo>/<path>`, the layout [`load_wild_scripts`] reads.

use std::fmt::Write as _;
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::triage::FileKind;
use crate::triage_labels::{
    make_row, Finding, Label, LabelError, MutationClass, Source, TriageRow,
};

/// The committed fix-history seed.
pub const DEFAULT_FIX_HISTORY: &str = include_str!("../data/fix-history-seed.jsonl");

/// The committed wild-bash manifest.
pub const DEFAULT_WILD_MANIFEST: &str = include_str!("../data/wild-bash-manifest.tsv");

/// SPDX identifiers the wild manifest may carry.
pub const LICENCE_ALLOW_LIST: [&str; 4] = ["MIT", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause"];

const GITHUB: &str = "https://github.com/";

fn err(message: String) -> LabelError {
    LabelError(message)
}

// ---------------------------------------------------------------------------
// fix_history
// ---------------------------------------------------------------------------

/// One row of the fix-history seed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixHistoryRow {
    /// Script fragment, from this repository's own tests.
    pub script: String,
    /// Rule code the row is about.
    pub code: String,
    /// Line of the diagnostic, 1-based.
    pub line: usize,
    /// 0 = fixed false positive, 1 = true-positive control.
    pub label: u8,
    /// GitHub issue number the fragment belongs to.
    pub issue: u64,
    /// Severity name for a synthetic diagnostic; `warning` when absent.
    pub severity: Option<String>,
}

/// What the linter says about a seed row today.
#[derive(Debug, Clone, PartialEq)]
pub enum FixOutcome {
    /// Consistent: the row to emit.
    Row(Box<TriageRow>),
    /// The linter contradicts the row: no row.
    Contradicted,
}

/// Read the seed: one JSON object per line, blank lines skipped.
pub fn parse_fix_history(text: &str) -> Result<Vec<FixHistoryRow>, LabelError> {
    let mut rows = Vec::new();
    for (i, line) in text
        .lines()
        .enumerate()
        .filter(|(_, l)| !l.trim().is_empty())
    {
        let row =
            fix_history_line(line).map_err(|m| err(format!("fix-history line {}: {m}", i + 1)))?;
        rows.push(row);
    }
    Ok(rows)
}

fn fix_history_line(line: &str) -> Result<FixHistoryRow, String> {
    let v: serde_json::Value = serde_json::from_str(line).map_err(|e| format!("not JSON: {e}"))?;
    let text = |key: &str| v.get(key).and_then(serde_json::Value::as_str);
    let num = |key: &str| v.get(key).and_then(serde_json::Value::as_u64);
    let script = text("script").ok_or("missing string `script`")?;
    let code = text("code")
        .filter(|c| !c.is_empty())
        .ok_or("missing string `code`")?;
    let line_no = num("line")
        .filter(|n| *n >= 1)
        .ok_or("`line` must be an integer >= 1")?;
    let label = num("label")
        .filter(|n| *n <= 1)
        .ok_or("`label` must be 0 or 1")?;
    let issue = num("issue")
        .filter(|n| *n >= 1)
        .ok_or("`issue` must be an integer >= 1")?;
    Ok(FixHistoryRow {
        script: script.to_string(),
        code: code.to_string(),
        line: usize::try_from(line_no).map_err(|_| "`line` too large")?,
        label: u8::try_from(label).map_err(|_| "`label` out of range")?,
        issue,
        severity: text("severity").map(str::to_string),
    })
}

/// Check a seed row against today's lint result and build its row.
pub fn fix_history_row(row: &FixHistoryRow, findings: &[Finding]) -> FixOutcome {
    let Some(source_line) = row.script.lines().nth(row.line - 1) else {
        return FixOutcome::Contradicted;
    };
    let reported = findings
        .iter()
        .find(|f| f.code == row.code && f.start_line == row.line);
    match (row.label, reported) {
        (1, Some(real)) => FixOutcome::Row(Box::new(fix_history_build(
            row,
            real,
            findings,
            "regression_true_positive",
            1,
        ))),
        (0, None) => {
            let synthetic = Finding {
                code: row.code.clone(),
                severity: row
                    .severity
                    .clone()
                    .unwrap_or_else(|| "warning".to_string()),
                start_line: row.line,
                start_col: 1,
                end_line: row.line,
                end_col: source_line.chars().count() + 1,
            };
            FixOutcome::Row(Box::new(fix_history_build(
                row,
                &synthetic,
                findings,
                "fixed_false_positive",
                0,
            )))
        }
        _ => FixOutcome::Contradicted,
    }
}

fn fix_history_build(
    row: &FixHistoryRow,
    finding: &Finding,
    all: &[Finding],
    rule: &'static str,
    value: u8,
) -> TriageRow {
    let neighbours: Vec<&str> = all
        .iter()
        .filter(|f| f.start_line == finding.start_line && *f != finding)
        .map(|f| f.code.as_str())
        .collect();
    make_row(
        &row.script,
        FileKind::Shell,
        Source::FixHistory,
        finding,
        &neighbours,
        Label { value, rule },
    )
}

// ---------------------------------------------------------------------------
// mutation files
// ---------------------------------------------------------------------------

/// A script from an external mutation file, with the class it was made for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MutationScript {
    /// Script text.
    pub script: String,
    /// Class its rule family is matched against.
    pub class: MutationClass,
}

/// Read an external mutation file (the verificar schema of
/// `normalize_verificar_entry`).
///
/// The script is the first of `script`, `unsafe_script`, `input`. The class is
/// `class` or `classification` (`safe` skips the row); failing that a binary
/// `label` (0 skips, anything else is `unsafe`); failing that `unsafe`, the
/// default of that schema.
pub fn parse_mutations_jsonl(text: &str) -> Result<Vec<MutationScript>, LabelError> {
    let mut out = Vec::new();
    for (i, line) in text
        .lines()
        .enumerate()
        .filter(|(_, l)| !l.trim().is_empty())
    {
        let parsed =
            mutation_line(line).map_err(|m| err(format!("mutations line {}: {m}", i + 1)))?;
        out.extend(parsed);
    }
    Ok(out)
}

fn mutation_line(line: &str) -> Result<Option<MutationScript>, String> {
    let v: serde_json::Value = serde_json::from_str(line).map_err(|e| format!("not JSON: {e}"))?;
    let script = ["script", "unsafe_script", "input"]
        .iter()
        .find_map(|k| v.get(*k).and_then(serde_json::Value::as_str))
        .ok_or("no string `script`, `unsafe_script` or `input`")?;
    Ok(mutation_class(&v)?.map(|class| MutationScript {
        script: script.to_string(),
        class,
    }))
}

fn mutation_class(v: &serde_json::Value) -> Result<Option<MutationClass>, String> {
    for key in ["class", "classification"] {
        if let Some(name) = v.get(key).and_then(serde_json::Value::as_str) {
            if name.trim().eq_ignore_ascii_case("safe") {
                return Ok(None);
            }
            return MutationClass::from_name(name)
                .map(Some)
                .ok_or_else(|| format!("unknown class `{name}`"));
        }
    }
    match v.get("label").and_then(serde_json::Value::as_i64) {
        Some(0) => Ok(None),
        _ => Ok(Some(MutationClass::Unsafe)),
    }
}

// ---------------------------------------------------------------------------
// wild manifest
// ---------------------------------------------------------------------------

/// One entry of the wild manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WildEntry {
    /// `https://github.com/<owner>/<repo>`.
    pub repo_url: String,
    /// Pinned commit, 40 lowercase hex.
    pub commit: String,
    /// Path of the file in the repository.
    pub path: String,
    /// SPDX licence, one of [`LICENCE_ALLOW_LIST`].
    pub licence: String,
    /// SHA-256 of the file at that commit, 64 lowercase hex.
    pub sha256: String,
}

impl WildEntry {
    /// `<owner>/<repo>/<path>`: where the file lives under the wild dir.
    pub fn relative_path(&self) -> String {
        let repo = self.repo_url.strip_prefix(GITHUB).unwrap_or(&self.repo_url);
        format!("{repo}/{}", self.path)
    }
}

fn is_lower_hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Read the manifest: tab-separated `repo URL, commit, path, licence, sha256`;
/// blank lines and lines starting with `#` are skipped.
pub fn parse_wild_manifest(text: &str) -> Result<Vec<WildEntry>, LabelError> {
    let mut entries: Vec<WildEntry> = Vec::new();
    for (i, line) in text.lines().enumerate() {
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let entry =
            wild_line(line).map_err(|m| err(format!("wild manifest line {}: {m}", i + 1)))?;
        if entries
            .iter()
            .any(|e| e.relative_path() == entry.relative_path())
        {
            return Err(err(format!(
                "wild manifest line {}: duplicate entry {}",
                i + 1,
                entry.relative_path()
            )));
        }
        entries.push(entry);
    }
    if entries.is_empty() {
        return Err(err("wild manifest has no entries".to_string()));
    }
    Ok(entries)
}

fn wild_line(line: &str) -> Result<WildEntry, String> {
    let cols: Vec<&str> = line.split('\t').collect();
    let [url, commit, path, licence, sha256] = cols[..] else {
        return Err(format!(
            "expected 5 tab-separated columns, found {}",
            cols.len()
        ));
    };
    let repo = url.strip_prefix(GITHUB).unwrap_or("");
    if repo.split('/').filter(|p| !p.is_empty()).count() != 2 || repo.matches('/').count() != 1 {
        return Err(format!("`{url}` is not {GITHUB}<owner>/<repo>"));
    }
    if repo.contains("..") {
        return Err("repo URL contains `..`".to_string());
    }
    if !is_lower_hex(commit, 40) {
        return Err(format!(
            "commit `{commit}` is not 40 lowercase hex characters"
        ));
    }
    if path.is_empty() || path.starts_with('/') || path.contains("..") {
        return Err(format!("unsafe path `{path}`"));
    }
    if !LICENCE_ALLOW_LIST.contains(&licence) {
        return Err(format!(
            "licence `{licence}` is not in the allow-list {LICENCE_ALLOW_LIST:?}"
        ));
    }
    if !is_lower_hex(sha256, 64) {
        return Err(format!(
            "sha256 `{sha256}` is not 64 lowercase hex characters"
        ));
    }
    Ok(WildEntry {
        repo_url: url.to_string(),
        commit: commit.to_string(),
        path: path.to_string(),
        licence: licence.to_string(),
        sha256: sha256.to_string(),
    })
}

/// A manifest entry with the text of its verified file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WildScript {
    /// The manifest entry.
    pub entry: WildEntry,
    /// File text; its SHA-256 equals `entry.sha256`.
    pub text: String,
}

/// Read every manifest entry from `dir/<owner>/<repo>/<path>`.
///
/// A missing file, a SHA-256 that differs from the manifest or a file that is
/// not UTF-8 is an error; every problem is listed. Other files in `dir` are
/// ignored.
pub fn load_wild_scripts(entries: &[WildEntry], dir: &Path) -> Result<Vec<WildScript>, LabelError> {
    let mut scripts = Vec::new();
    let mut problems = String::new();
    for entry in entries {
        match load_one(entry, dir) {
            Ok(script) => scripts.push(script),
            Err(message) => {
                let _ = writeln!(problems, "{message}");
            }
        }
    }
    if problems.is_empty() {
        Ok(scripts)
    } else {
        Err(err(format!(
            "wild dir {} does not match the manifest:\n{}",
            dir.display(),
            problems.trim_end()
        )))
    }
}

fn load_one(entry: &WildEntry, dir: &Path) -> Result<WildScript, String> {
    let rel = entry.relative_path();
    let file = dir.join(&rel);
    let bytes = std::fs::read(&file).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => {
            format!("  {rel}: manifest entry not present in the wild dir")
        }
        _ => format!("  {rel}: cannot read: {e}"),
    })?;
    let got: String = Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if got != entry.sha256 {
        return Err(format!(
            "  {rel}: SHA-256 mismatch (manifest {}, file {got})",
            entry.sha256
        ));
    }
    let text = String::from_utf8(bytes).map_err(|_| format!("  {rel}: not valid UTF-8"))?;
    Ok(WildScript {
        entry: entry.clone(),
        text,
    })
}

#[cfg(test)]
#[path = "triage_sources_tests.rs"]
mod tests;
