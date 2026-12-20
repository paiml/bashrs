//! CE-7 (#1238): every kernel contract cites a real Kani proof with a recorded successful run, and no
//! contract cites a proof that does not exist.
//!
//! Contract: `.pmat-work/1238/contract.json`. A `kani_harnesses:` entry in a contract names a proof harness in
//! its `harness:` field. Before this gate, 40 of the 48 entries named functions that did not exist: a claim of
//! a proof that was never written. The gate reads `contracts/*.yaml` and `provable-contracts/contracts/*.yaml`
//! (a file reachable from both is read once) and holds these together:
//!
//! * the name is a `#[kani::proof] fn` in tracked Rust source (KANI-001);
//! * `contracts/kani-runs.json` records a `cargo kani` run of that harness that returned
//!   `VERIFICATION:- SUCCESSFUL` (KANI-002), and every record still points at a proof that exists (KANI-003),
//!   whose `#[kani::unwind]` bound is the one that was measured (KANI-004);
//! * an entry with no `harness:` is a stub and a problem (KANI-009);
//! * a kernel-kind contract with no cited harness is a problem (KANI-010);
//! * the one list of kernel contracts exempted from KANI-010 (`EXEMPT`, each with its reason) holds only
//!   contracts that exist, are kernel contracts, and still cite no harness (KANI-011), so an exemption cannot
//!   outlive its reason.
//!
//! WHAT THIS CANNOT DO. It does not run Kani: CI has no Kani, so it cannot tell that a proof still verifies.
//! A record is evidence of a run on the host that made it; the test reads the record and the source, nothing
//! else. It does not notice that the production function under proof changed after the run; it does notice a
//! deleted, renamed or moved harness and a changed unwind bound. It does not judge whether a harness is
//! relevant to the contract that cites it: that is review, and the harness's own `property:` text says what is
//! proven. Re-measuring is `cargo kani -p <package> --harness <name>`, one harness at a time.
//!
//! Every check has a planted failure beside it: the inputs are copied to a temporary directory, one thing is
//! broken, and the checker must report that exact problem.
#![allow(non_snake_case, clippy::unwrap_used, clippy::expect_used)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use provable_contracts::schema::parse_contract_str;
use serde_json::Value;

const RUNS: &str = "contracts/kani-runs.json";
const VERDICTS: [&str; 3] = ["SUCCESSFUL", "FAILURE", "TIMEOUT"];

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// A `#[kani::proof]` function found in a source file.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Proof {
    file: String,
    name: String,
    unwind: Option<u64>,
}

/// The digits of `#[kani::unwind(24)]`, when `line` is that attribute.
fn unwind_bound(line: &str) -> Option<u64> {
    let rest = line.strip_prefix("#[kani::unwind(")?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

/// The identifier after `fn ` on `line`, when there is one.
fn fn_name(line: &str) -> Option<String> {
    let after = line.split("fn ").nth(1)?;
    let name: String = after
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect();
    (!name.is_empty()).then_some(name)
}

/// Every `#[kani::proof]` function in `text`. A comment is not a proof, and a function without the attribute
/// is not one either; the attribute must be followed (past other attributes) by the `fn` line.
fn proofs_in(file: &str, text: &str) -> Vec<Proof> {
    let mut found = Vec::new();
    let mut pending = false;
    let mut unwind = None;
    for line in text.lines().map(str::trim) {
        if line.starts_with("//") {
            continue;
        }
        if line.starts_with("#[kani::proof") {
            pending = true;
            unwind = None;
        } else if pending && line.starts_with("#[kani::unwind(") {
            unwind = unwind_bound(line);
        } else if pending && !line.starts_with("#[") {
            // the first line after the attributes decides: a `fn` line is the proof
            if let Some(name) = fn_name(line) {
                found.push(Proof {
                    file: file.to_string(),
                    name,
                    unwind,
                });
            }
            pending = false;
        }
    }
    found
}

/// Tracked `*.rs` files of the repository, relative to `root`.
fn tracked_rust_files(root: &Path) -> Vec<String> {
    let out = Command::new("git")
        .args(["ls-files", "-z", "--", "*.rs"])
        .current_dir(root)
        .output()
        .expect("git must be on PATH: the gate reads the tracked files");
    assert!(out.status.success(), "git ls-files failed: {out:?}");
    String::from_utf8(out.stdout)
        .unwrap()
        .split('\0')
        .filter(|f| !f.is_empty())
        .map(str::to_string)
        .collect()
}

/// Directories of contract YAML the gate reads, relative to the repository root. The files of `contracts/`
/// that are symlinks into `provable-contracts/contracts/` are the same file and are read once. The legacy
/// `provable-contracts/contracts/bashrs/` subdirectory is not read: its two files are not in the contract
/// schema (no `metadata`) and `pv` does not parse them either.
const CONTRACT_DIRS: [&str; 2] = ["contracts", "provable-contracts/contracts"];

/// A contract as the gate reads it: its file name, whether it is a kernel contract (the kind that must carry
/// proofs), and its `kani_harnesses` entries as `(entry id, harness name when not blank)`.
#[derive(Debug)]
struct Loaded {
    name: String,
    kernel: bool,
    entries: Vec<(String, Option<String>)>,
}

/// The contract YAML files under `root`, each real file once, `binding.yaml` excluded.
fn contract_files(root: &Path) -> Vec<PathBuf> {
    let mut seen = BTreeSet::new();
    let mut files = Vec::new();
    for dir in CONTRACT_DIRS {
        let Ok(read) = std::fs::read_dir(root.join(dir)) else {
            continue;
        };
        let mut found: Vec<PathBuf> = read
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|ext| ext == "yaml"))
            .filter(|p| p.file_name().is_some_and(|n| n != "binding.yaml"))
            .collect();
        found.sort();
        for p in found {
            if seen.insert(p.canonicalize().unwrap_or_else(|_| p.clone())) {
                files.push(p);
            }
        }
    }
    files
}

/// Every contract under `root`, plus the files that could not be read.
fn load_contracts(root: &Path) -> (Vec<Loaded>, Vec<String>) {
    let mut loaded = Vec::new();
    let mut problems = Vec::new();
    for file in contract_files(root) {
        let name = file.file_name().unwrap().to_string_lossy().to_string();
        let text = std::fs::read_to_string(&file).unwrap();
        match parse_contract_str(&text) {
            Ok(contract) => loaded.push(Loaded {
                name,
                kernel: contract.requires_proofs(),
                entries: contract
                    .kani_harnesses
                    .into_iter()
                    .map(|e| (e.id, e.harness.filter(|h| !h.trim().is_empty())))
                    .collect(),
            }),
            Err(e) => problems.push(format!("KANI-001 {name}: contract does not parse: {e}")),
        }
    }
    (loaded, problems)
}

/// `(contract file, entry id, harness)` for every cited harness.
fn citations(loaded: &[Loaded]) -> Vec<(String, String, String)> {
    let mut cited = Vec::new();
    for c in loaded {
        for (id, harness) in &c.entries {
            if let Some(h) = harness {
                cited.push((c.name.clone(), id.clone(), h.clone()));
            }
        }
    }
    cited
}

/// Kernel contracts that cite no Kani harness, each with the reason. Two kinds, and the reason says which:
/// the subject is code of another repository (trueno, entrenar) or a GPU training run, so this repository has
/// no function to put under `#[kani::proof]`; or the subject is not a property Kani can state (a corpus-wide
/// "every rule fires", wall-clock latency, a shell script, text generation) and no pure helper could be
/// extracted without inventing one. A harness over a copy of that logic would prove nothing about production.
/// KANI-011 keeps the list honest: an entry that has a harness, is not a kernel contract, or does not exist is
/// a problem.
const EXEMPT: [(&str, &str); 14] = [
    (
        "backward-cache-key-v1.yaml",
        "subject is the trueno CUDA backward-kernel cache (warm! macro); not in this repository",
    ),
    (
        "cpu-gpu-forward-parity-v1.yaml",
        "subject is entrenar CPU/GPU attention parity on a GPU; not in this repository",
    ),
    (
        "dimension-independent-kernels-v1.yaml",
        "subject is trueno PTX emission and cubin loading; not in this repository",
    ),
    (
        "nf4-codebook-parity-v1.yaml",
        "subject is the trueno NF4 codebook compared with bitsandbytes; not in this repository",
    ),
    (
        "nf4-cublas-parity-v2.yaml",
        "subject is the trueno NF4 cuBLAS GEMM on a GPU; not in this repository",
    ),
    (
        "nf4-cublas-throughput-v1.yaml",
        "subject is trueno NF4 GEMM throughput on a GPU; not in this repository",
    ),
    (
        "wgpu-training-v1.yaml",
        "subject is WGPU training of a transformer on AMD GPUs; not in this repository",
    ),
    (
        "qwen3-4b-qlora-training-v1.yaml",
        "subject is an entrenar QLoRA training run on a GPU; no function of this repository",
    ),
    (
        "chat-model-training-v1.yaml",
        "subject is an entrenar fine-tuning run; no function of this repository",
    ),
    (
        "chat-inference-pipeline-v1.yaml",
        "subject is entrenar InstructPipeline::generate_chat (token loop, sampling); bashrs only passes max_tokens; no helper was extracted (not attempted beyond inspection)",
    ),
    (
        "mcdc-coverage-v1.yaml",
        "subject is `bashrs coverage --mcdc`; no MC/DC code exists in the tracked tree",
    ),
    (
        "property-dsl-v1.yaml",
        "subject is bash_quality::property (custom TOML properties); that module is no longer in the tree",
    ),
    (
        "lint-perf-v1.yaml",
        "subject is lint wall-clock scaling; latency is not a property Kani states and no timing code is in the tree",
    ),
    (
        "test-gen-ext-v1.yaml",
        "subject is a generator of test-script text (String building); no integer or byte helper was found by inspection and none was extracted (not attempted beyond inspection)",
    ),
];

/// KANI-009 and KANI-010 for one contract; `exempt` names the kernel contracts excused from KANI-010.
fn entry_problems(c: &Loaded, exempt: &[(&str, &str)]) -> Vec<String> {
    let mut out = Vec::new();
    for (id, harness) in &c.entries {
        if harness.is_none() {
            out.push(format!(
                "KANI-009 {}: entry {id} names no harness (a stub entry claims a proof that does not exist)",
                c.name
            ));
        }
    }
    let excused = exempt.iter().any(|(n, _)| *n == c.name);
    if c.kernel && !excused && !c.entries.iter().any(|(_, h)| h.is_some()) {
        out.push(format!(
            "KANI-010 {}: kernel contract cites no Kani harness",
            c.name
        ));
    }
    out
}

/// KANI-011: every exemption names a contract that exists, is a kernel contract, and cites no harness.
fn exemption_problems(loaded: &[Loaded], exempt: &[(&str, &str)]) -> Vec<String> {
    let mut out = Vec::new();
    for (name, reason) in exempt {
        let at = format!("KANI-011 {name}");
        if reason.trim().is_empty() {
            out.push(format!("{at}: exemption has no reason"));
        }
        match loaded.iter().find(|c| c.name == *name) {
            None => out.push(format!("{at}: exempt, but no such contract exists")),
            Some(c) if !c.kernel => out.push(format!(
                "{at}: exempt, but it is not a kernel contract (the exemption is dead)"
            )),
            Some(c) if c.entries.iter().any(|(_, h)| h.is_some()) => out.push(format!(
                "{at}: exempt, but it cites a harness (remove the exemption)"
            )),
            Some(_) => {}
        }
    }
    out
}

/// One record of `contracts/kani-runs.json`, with the fields the checks read.
#[derive(Debug)]
struct Run {
    harness: String,
    file: String,
    verdict: String,
    unwind: Option<u64>,
}

/// One record of kani-runs.json, or the KANI-005 problems that make it unusable.
fn parse_run(item: &Value) -> Result<(Run, Vec<String>), String> {
    let text_field = |k: &str| {
        item.get(k)
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string)
    };
    let harness = text_field("harness").unwrap_or_default();
    let at = format!("KANI-005 {harness}");
    let (Some(file), Some(verdict), Some(_), Some(_)) = (
        text_field("file"),
        text_field("verdict"),
        text_field("kani_version"),
        text_field("package"),
    ) else {
        return Err(format!(
            "{at}: record lacks one of harness, package, file, verdict, kani_version"
        ));
    };
    if harness.is_empty() {
        return Err(format!("{at}: record names no harness"));
    }
    let mut soft = Vec::new();
    if !VERDICTS.contains(&verdict.as_str()) {
        soft.push(format!(
            "{at}: verdict `{verdict}` is not one of {VERDICTS:?}"
        ));
    }
    if item.get("seconds").and_then(Value::as_u64).unwrap_or(0) == 0 {
        soft.push(format!("{at}: `seconds` is not a positive integer"));
    }
    let unwind = match item.get("unwind") {
        Some(Value::Null) | None => None,
        Some(v) => match v.as_u64() {
            Some(n) => Some(n),
            None => return Err(format!("{at}: `unwind` is neither null nor an integer")),
        },
    };
    Ok((
        Run {
            harness,
            file,
            verdict,
            unwind,
        },
        soft,
    ))
}

/// The records, and the problems found while reading them (KANI-005 shape checks).
fn records(root: &Path) -> (Vec<Run>, Vec<String>) {
    let mut problems = Vec::new();
    let text = match std::fs::read_to_string(root.join(RUNS)) {
        Ok(t) => t,
        Err(e) => return (vec![], vec![format!("KANI-005 {RUNS}: cannot read: {e}")]),
    };
    let doc: Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(e) => return (vec![], vec![format!("KANI-005 {RUNS}: not JSON: {e}")]),
    };
    let Some(items) = doc.get("runs").and_then(Value::as_array) else {
        return (vec![], vec![format!("KANI-005 {RUNS}: no `runs` array")]);
    };
    let mut runs: Vec<Run> = Vec::new();
    for item in items {
        match parse_run(item) {
            Err(p) => problems.push(p),
            Ok((run, soft)) => {
                problems.extend(soft);
                if runs.iter().any(|r| r.harness == run.harness) {
                    problems.push(format!("KANI-005 {}: recorded twice", run.harness));
                } else {
                    runs.push(run);
                }
            }
        }
    }
    (runs, problems)
}

/// The `#[kani::proof]` functions of `sources`, by name.
fn proof_index(root: &Path, sources: &[String]) -> BTreeMap<String, Vec<Proof>> {
    let mut proofs: BTreeMap<String, Vec<Proof>> = BTreeMap::new();
    for rel in sources {
        let text = std::fs::read_to_string(root.join(rel))
            .unwrap_or_else(|e| panic!("tracked source {rel} unreadable: {e}"));
        if text.contains("kani::proof") {
            for p in proofs_in(rel, &text) {
                proofs.entry(p.name.clone()).or_default().push(p);
            }
        }
    }
    proofs
}

/// KANI-001 and KANI-002 for one citation.
fn citation_problems(
    cite: &(String, String, String),
    proofs: &BTreeMap<String, Vec<Proof>>,
    runs: &[Run],
) -> Vec<String> {
    let (contract, id, harness) = cite;
    let mut out = Vec::new();
    if !proofs.contains_key(harness) {
        out.push(format!(
            "KANI-001 {harness}: cited by {contract} {id}, but no `#[kani::proof] fn {harness}` exists in tracked source"
        ));
    }
    match runs.iter().find(|r| &r.harness == harness) {
        None => out.push(format!(
            "KANI-002 {harness}: cited by {contract} {id}, but {RUNS} has no record of it"
        )),
        Some(r) if r.verdict != "SUCCESSFUL" => out.push(format!(
            "KANI-002 {harness}: cited by {contract} {id}, but its record says {}, not SUCCESSFUL",
            r.verdict
        )),
        Some(_) => {}
    }
    out
}

/// KANI-003 and KANI-004 for one record.
fn record_problems(root: &Path, r: &Run, proofs: &BTreeMap<String, Vec<Proof>>) -> Option<String> {
    let here = proofs
        .get(&r.harness)
        .and_then(|v| v.iter().find(|p| p.file == r.file));
    if !root.join(&r.file).is_file() {
        return Some(format!(
            "KANI-003 {}: record names file {} which does not exist",
            r.harness, r.file
        ));
    }
    match here {
        Some(p) if p.unwind != r.unwind => Some(format!(
            "KANI-004 {}: recorded unwind {:?} but the source has {:?}; re-measure and re-record",
            r.harness, r.unwind, p.unwind
        )),
        Some(_) => None,
        None => Some(format!(
            "KANI-003 {}: record names {} but that file holds no `#[kani::proof] fn {}`",
            r.harness, r.file, r.harness
        )),
    }
}

/// Every problem of the tree at `root`, reading `sources` (paths relative to `root`) for proofs.
/// Empty means the contracts, the records and the source agree.
fn problems(root: &Path, sources: &[String]) -> Vec<String> {
    check(root, sources, &EXEMPT)
}

/// `problems` with the exemption list given, so a planted failure can exercise KANI-011.
fn check(root: &Path, sources: &[String], exempt: &[(&str, &str)]) -> Vec<String> {
    let proofs = proof_index(root, sources);
    let (loaded, mut out) = load_contracts(root);
    let (runs, shape) = records(root);
    out.extend(shape);
    out.extend(loaded.iter().flat_map(|c| entry_problems(c, exempt)));
    out.extend(exemption_problems(&loaded, exempt));
    let cited = citations(&loaded);
    for cite in &cited {
        out.extend(citation_problems(cite, &proofs, &runs));
    }
    out.extend(
        runs.iter()
            .filter_map(|r| record_problems(root, r, &proofs)),
    );
    out
}

// ------------------------------------------------------------------- the real tree

#[test]
fn test_CE_007_every_cited_harness_is_a_real_proof_with_a_successful_record() {
    let root = repo();
    let found = problems(&root, &tracked_rust_files(&root));
    assert!(
        found.is_empty(),
        "Kani gate problems:\n{}",
        found.join("\n")
    );
}

#[test]
fn test_CE_007_the_records_are_not_empty_and_the_scanner_sees_the_real_proofs() {
    // A gate over an empty list passes whatever the tree says; pin that the inputs are not empty.
    let root = repo();
    let (runs, shape) = records(&root);
    assert!(shape.is_empty(), "{shape:?}");
    assert!(!runs.is_empty(), "{RUNS} holds no record");
    let (loaded, bad) = load_contracts(&root);
    assert!(bad.is_empty(), "{bad:?}");
    let cited = citations(&loaded);
    assert!(!cited.is_empty(), "no contract cites a harness");
    let mut proofs = 0;
    for rel in tracked_rust_files(&root) {
        let text = std::fs::read_to_string(root.join(&rel)).unwrap();
        proofs += proofs_in(&rel, &text).len();
    }
    assert!(
        proofs >= runs.len(),
        "{proofs} proofs for {} records",
        runs.len()
    );
}

// ------------------------------------------------------------------- the scanner

#[test]
fn test_CE_007_scanner_reads_proofs_and_their_unwind_bound() {
    let text = "\
#[cfg(kani)]
mod p {
    /// doc
    #[kani::proof]
    #[kani::unwind(24)]
    fn a() {}

    #[kani::proof]
    pub fn b() {}
}
";
    let got = proofs_in("f.rs", text);
    let names: Vec<_> = got.iter().map(|p| (p.name.as_str(), p.unwind)).collect();
    assert_eq!(names, vec![("a", Some(24)), ("b", None)]);
}

#[test]
fn test_CE_007_scanner_ignores_comments_and_functions_without_the_attribute() {
    let text = "\
// #[kani::proof]
// fn commented_out() {}
fn plain() {}
#[kani::unwind(3)]
fn unwind_without_proof() {}
#[kani::proof]
const NOT_A_FN: u8 = 1;
";
    assert!(proofs_in("f.rs", text).is_empty());
}

// ------------------------------------------------------------------- planted failures

/// Copy the files of `from` into `to`; a symlink is recreated as a symlink, so a contract reachable from two
/// directories is still one file in the copy.
fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        let target = to.join(path.file_name().unwrap());
        if path.is_symlink() {
            std::os::unix::fs::symlink(std::fs::read_link(&path).unwrap(), &target).unwrap();
        } else if path.is_file() {
            std::fs::copy(&path, &target).unwrap();
        }
    }
}

/// A temporary tree holding the contracts, the records and every source file that holds a proof.
struct Fixture {
    dir: tempfile::TempDir,
    sources: Vec<String>,
}

impl Fixture {
    fn new() -> Self {
        let real = repo();
        let dir = tempfile::tempdir().unwrap();
        for sub in CONTRACT_DIRS {
            copy_dir(&real.join(sub), &dir.path().join(sub));
        }
        let mut sources = Vec::new();
        for rel in tracked_rust_files(&real) {
            let text = std::fs::read_to_string(real.join(&rel)).unwrap();
            if text.contains("kani::proof") {
                let to = dir.path().join(&rel);
                std::fs::create_dir_all(to.parent().unwrap()).unwrap();
                std::fs::write(&to, text).unwrap();
                sources.push(rel);
            }
        }
        Fixture { dir, sources }
    }

    fn problems(&self) -> Vec<String> {
        problems(self.dir.path(), &self.sources)
    }

    /// Replace the single occurrence of `from` in `rel` by `to`; the plant must really change the file.
    fn edit(&self, rel: &str, from: &str, to: &str) {
        let path = self.dir.path().join(rel);
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            text.matches(from).count(),
            1,
            "{from:?} must occur once in {rel}"
        );
        std::fs::write(path, text.replace(from, to)).unwrap();
    }

    /// Change the records through `f`.
    fn edit_runs(&self, f: impl FnOnce(&mut Vec<Value>)) {
        let path = self.dir.path().join(RUNS);
        let mut doc: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        f(doc["runs"].as_array_mut().unwrap());
        std::fs::write(path, serde_json::to_string_pretty(&doc).unwrap()).unwrap();
    }
}

/// A harness that is cited, recorded SUCCESSFUL and defined in `rash/src/verifier/kani_harnesses.rs`.
const ESC: &str = "verify_escape_roundtrip";
const ESC_FILE: &str = "rash/src/verifier/kani_harnesses.rs";

#[test]
fn test_CE_007_planted_clean_copy_has_no_problem() {
    let fx = Fixture::new();
    assert_eq!(fx.problems(), Vec::<String>::new());
}

#[test]
fn test_CE_007_planted_citation_without_a_proof_is_reported() {
    let fx = Fixture::new();
    fx.edit(
        "contracts/encoder-roundtrip-v1.yaml",
        &format!("harness: {ESC}"),
        "harness: verify_that_was_never_written",
    );
    let got = fx.problems();
    assert!(
        got.contains(&"KANI-001 verify_that_was_never_written: cited by encoder-roundtrip-v1.yaml KANI-ENCODER_ROUNDTRIP-004, but no `#[kani::proof] fn verify_that_was_never_written` exists in tracked source".to_string())
            && got.iter().any(|p| p.starts_with("KANI-002 verify_that_was_never_written: ")),
        "{got:#?}"
    );
    // the harness the entry used to cite is still a proof with a record, cited by no one: not a problem
    assert!(got.iter().all(|p| !p.contains(ESC)), "{got:#?}");
}

#[test]
fn test_CE_007_planted_proof_without_a_record_is_reported() {
    let fx = Fixture::new();
    fx.edit_runs(|runs| runs.retain(|r| r["harness"] != ESC));
    let got = fx.problems();
    assert_eq!(
        got,
        vec![format!(
            "KANI-002 {ESC}: cited by encoder-roundtrip-v1.yaml KANI-ENCODER_ROUNDTRIP-004, but {RUNS} has no record of it"
        )]
    );
}

#[test]
fn test_CE_007_planted_unsuccessful_record_is_reported() {
    let fx = Fixture::new();
    fx.edit_runs(|runs| {
        let r = runs.iter_mut().find(|r| r["harness"] == ESC).unwrap();
        r["verdict"] = Value::from("TIMEOUT");
    });
    let got = fx.problems();
    assert_eq!(
        got,
        vec![format!(
            "KANI-002 {ESC}: cited by encoder-roundtrip-v1.yaml KANI-ENCODER_ROUNDTRIP-004, but its record says TIMEOUT, not SUCCESSFUL"
        )]
    );
}

#[test]
fn test_CE_007_planted_record_of_a_harness_that_does_not_exist_is_reported() {
    let fx = Fixture::new();
    fx.edit_runs(|runs| {
        let mut ghost = runs.iter().find(|r| r["harness"] == ESC).unwrap().clone();
        ghost["harness"] = Value::from("verify_ghost");
        runs.push(ghost);
    });
    let got = fx.problems();
    assert_eq!(
        got,
        vec![format!(
            "KANI-003 verify_ghost: record names {ESC_FILE} but that file holds no `#[kani::proof] fn verify_ghost`"
        )]
    );
}

#[test]
fn test_CE_007_planted_record_of_a_file_that_does_not_exist_is_reported() {
    let fx = Fixture::new();
    fx.edit_runs(|runs| {
        let r = runs.iter_mut().find(|r| r["harness"] == ESC).unwrap();
        r["file"] = Value::from("rash/src/gone.rs");
    });
    let got = fx.problems();
    assert_eq!(
        got,
        vec![format!(
            "KANI-003 {ESC}: record names file rash/src/gone.rs which does not exist"
        )]
    );
}

#[test]
fn test_CE_007_planted_proof_that_left_its_file_is_reported() {
    let fx = Fixture::new();
    // The function is still in the tree, but not in the file the record names: the record is stale.
    fx.edit(
        ESC_FILE,
        &format!("fn {ESC}()"),
        "fn verify_escape_roundtrip_renamed()",
    );
    let got = fx.problems();
    assert!(
        got.contains(&format!(
            "KANI-003 {ESC}: record names {ESC_FILE} but that file holds no `#[kani::proof] fn {ESC}`"
        )),
        "{got:#?}"
    );
    assert!(
        got.iter()
            .any(|p| p.starts_with(&format!("KANI-001 {ESC}: "))),
        "the citation of the renamed harness is reported too: {got:#?}"
    );
}

#[test]
fn test_CE_007_planted_proof_attribute_removed_is_reported() {
    let fx = Fixture::new();
    // The function remains, the `#[kani::proof]` above it goes: the name no longer resolves to a proof.
    let path = fx.dir.path().join(ESC_FILE);
    let text = std::fs::read_to_string(&path).unwrap();
    let marker = format!("fn {ESC}()");
    let at = text.find(&marker).unwrap();
    let attr = text[..at].rfind("#[kani::proof]").unwrap();
    let mut broken = text.clone();
    broken.replace_range(attr..attr + "#[kani::proof]".len(), "#[allow(dead_code)]");
    std::fs::write(&path, broken).unwrap();
    let got = fx.problems();
    assert!(
        got.iter()
            .any(|p| p.starts_with(&format!("KANI-001 {ESC}: "))),
        "{got:#?}"
    );
    assert!(
        got.iter()
            .any(|p| p.starts_with(&format!("KANI-003 {ESC}: "))),
        "{got:#?}"
    );
}

#[test]
fn test_CE_007_planted_unwind_drift_is_reported() {
    let fx = Fixture::new();
    fx.edit(ESC_FILE, "#[kani::unwind(29)]", "#[kani::unwind(30)]");
    let got = fx.problems();
    assert_eq!(
        got,
        vec!["KANI-004 verify_injection_safety: recorded unwind Some(29) but the source has Some(30); re-measure and re-record"
            .to_string()]
    );
}

#[test]
fn test_CE_007_planted_malformed_records_are_reported() {
    let fx = Fixture::new();
    fx.edit_runs(|runs| {
        let r = runs.iter_mut().find(|r| r["harness"] == ESC).unwrap();
        r["verdict"] = Value::from("PROBABLY_FINE");
        r["seconds"] = Value::from(0);
        r["kani_version"] = Value::from("");
    });
    let got = fx.problems();
    assert!(
        got.contains(&format!(
            "KANI-005 {ESC}: record lacks one of harness, package, file, verdict, kani_version"
        )),
        "{got:#?}"
    );
    // and the cited harness whose record was refused has no usable record
    assert!(
        got.iter()
            .any(|p| p.starts_with(&format!("KANI-002 {ESC}: "))),
        "{got:#?}"
    );
}

#[test]
fn test_CE_007_planted_bad_verdict_and_zero_seconds_are_reported() {
    let fx = Fixture::new();
    fx.edit_runs(|runs| {
        let r = runs.iter_mut().find(|r| r["harness"] == ESC).unwrap();
        r["verdict"] = Value::from("PROBABLY_FINE");
        r["seconds"] = Value::from(0);
    });
    let got = fx.problems();
    assert!(
        got.contains(&format!(
            "KANI-005 {ESC}: verdict `PROBABLY_FINE` is not one of {VERDICTS:?}"
        )),
        "{got:#?}"
    );
    assert!(
        got.contains(&format!(
            "KANI-005 {ESC}: `seconds` is not a positive integer"
        )),
        "{got:#?}"
    );
}

#[test]
fn test_CE_007_planted_missing_records_file_is_reported() {
    let fx = Fixture::new();
    std::fs::remove_file(fx.dir.path().join(RUNS)).unwrap();
    let got = fx.problems();
    assert!(
        got.iter()
            .any(|p| p.starts_with(&format!("KANI-005 {RUNS}: cannot read"))),
        "{got:#?}"
    );
    assert!(
        got.iter()
            .any(|p| p.starts_with(&format!("KANI-002 {ESC}: "))),
        "{got:#?}"
    );
}

// ------------------------------------------------------------------- KANI-009, KANI-010, KANI-011

impl Fixture {
    /// Remove the whole `kani_harnesses:` block (the key and its entries) from the contract `rel`.
    fn strip_harness_block(&self, rel: &str) {
        let path = self.dir.path().join(rel);
        let text = std::fs::read_to_string(&path).unwrap();
        let mut kept = Vec::new();
        let mut inside = false;
        let mut seen = 0;
        for line in text.lines() {
            if line.starts_with("kani_harnesses:") {
                inside = true;
                seen += 1;
            } else if inside && !(line.starts_with('-') || line.starts_with(' ')) {
                inside = false;
            }
            if !inside {
                kept.push(line);
            }
        }
        assert_eq!(seen, 1, "{rel} must hold one kani_harnesses block");
        std::fs::write(path, kept.join("\n") + "\n").unwrap();
    }
}

const STUB_ENTRY: &str = "kani_harnesses:\n- id: KANI-PLANT-001\n  obligation: a claim with no proof\n  property: a claim with no proof\n  bound: 4\n  strategy: stub_float\n";

#[test]
fn test_CE_007_planted_entry_without_a_harness_is_reported() {
    let fx = Fixture::new();
    fx.edit(
        "contracts/encoder-roundtrip-v1.yaml",
        "kani_harnesses:\n",
        STUB_ENTRY,
    );
    assert_eq!(
        fx.problems(),
        vec!["KANI-009 encoder-roundtrip-v1.yaml: entry KANI-PLANT-001 names no harness (a stub entry claims a proof that does not exist)".to_string()]
    );
}

#[test]
fn test_CE_007_planted_entry_with_a_blank_harness_is_reported() {
    let fx = Fixture::new();
    fx.edit(
        "contracts/encoder-roundtrip-v1.yaml",
        "kani_harnesses:\n",
        &format!("{STUB_ENTRY}  harness: '   '\n"),
    );
    let got = fx.problems();
    assert!(
        got.contains(&"KANI-009 encoder-roundtrip-v1.yaml: entry KANI-PLANT-001 names no harness (a stub entry claims a proof that does not exist)".to_string()),
        "{got:#?}"
    );
}

#[test]
fn test_CE_007_planted_kernel_contract_without_a_harness_is_reported() {
    let fx = Fixture::new();
    fx.strip_harness_block("contracts/encoder-roundtrip-v1.yaml");
    assert_eq!(
        fx.problems(),
        vec![
            "KANI-010 encoder-roundtrip-v1.yaml: kernel contract cites no Kani harness".to_string()
        ]
    );
}

#[test]
fn test_CE_007_planted_kernel_contract_in_the_second_directory_is_reported() {
    // provable-contracts/contracts/ holds contracts that contracts/ does not link to: the gate reads both.
    let fx = Fixture::new();
    let name = "gates-quality-v1.yaml";
    let rel = format!("provable-contracts/contracts/{name}");
    assert!(
        !fx.dir.path().join("contracts").join(name).exists(),
        "the fixture file must be reachable from the second directory only"
    );
    fx.strip_harness_block(&rel);
    assert_eq!(
        fx.problems(),
        vec![format!(
            "KANI-010 {name}: kernel contract cites no Kani harness"
        )]
    );
}

#[test]
fn test_CE_007_a_contract_reachable_from_both_directories_is_read_once() {
    let fx = Fixture::new();
    fx.strip_harness_block("contracts/encoder-roundtrip-v1.yaml");
    let got = fx.problems();
    let n = got
        .iter()
        .filter(|p| p.starts_with("KANI-010 encoder-roundtrip-v1.yaml"))
        .count();
    assert_eq!(n, 1, "{got:#?}");
}

#[test]
fn test_CE_007_the_exempt_contracts_are_kernel_contracts_with_no_harness() {
    let (loaded, bad) = load_contracts(&repo());
    assert!(bad.is_empty(), "{bad:?}");
    assert_eq!(exemption_problems(&loaded, &EXEMPT), Vec::<String>::new());
    assert!(
        EXEMPT.iter().all(|(_, why)| why.len() > 20),
        "every exemption states a reason"
    );
}

/// The committed exemptions plus one planted entry: the fixture is a copy of the real tree, so the real
/// exempt contracts must stay exempt for the planted entry to be the only problem.
fn exempt_plus(extra: (&'static str, &'static str)) -> Vec<(&'static str, &'static str)> {
    let mut all = EXEMPT.to_vec();
    all.push(extra);
    all
}

#[test]
fn test_CE_007_planted_exemption_of_a_contract_that_cites_a_harness_is_reported() {
    let fx = Fixture::new();
    let got = check(
        fx.dir.path(),
        &fx.sources,
        &exempt_plus((
            "encoder-roundtrip-v1.yaml",
            "claimed to have no subject here",
        )),
    );
    assert_eq!(
        got,
        vec!["KANI-011 encoder-roundtrip-v1.yaml: exempt, but it cites a harness (remove the exemption)".to_string()]
    );
}

#[test]
fn test_CE_007_planted_exemption_of_a_missing_contract_is_reported() {
    let fx = Fixture::new();
    let got = check(
        fx.dir.path(),
        &fx.sources,
        &exempt_plus(("no-such-contract-v1.yaml", "was deleted")),
    );
    assert_eq!(
        got,
        vec!["KANI-011 no-such-contract-v1.yaml: exempt, but no such contract exists".to_string()]
    );
}

#[test]
fn test_CE_007_planted_exemption_of_a_non_kernel_contract_is_reported() {
    let fx = Fixture::new();
    let got = check(
        fx.dir.path(),
        &fx.sources,
        &exempt_plus((
            "bash-parse-json-v1.yaml",
            "a pattern contract needs no proof",
        )),
    );
    assert_eq!(
        got,
        vec!["KANI-011 bash-parse-json-v1.yaml: exempt, but it is not a kernel contract (the exemption is dead)".to_string()]
    );
}

#[test]
fn test_CE_007_planted_exemption_without_a_reason_is_reported() {
    let fx = Fixture::new();
    fx.strip_harness_block("contracts/encoder-roundtrip-v1.yaml");
    let got = check(
        fx.dir.path(),
        &fx.sources,
        &exempt_plus(("encoder-roundtrip-v1.yaml", "  ")),
    );
    assert_eq!(
        got,
        vec!["KANI-011 encoder-roundtrip-v1.yaml: exemption has no reason".to_string()]
    );
}

#[test]
fn test_CE_007_a_kernel_contract_that_is_exempt_is_not_reported_as_harnessless() {
    let fx = Fixture::new();
    fx.strip_harness_block("contracts/encoder-roundtrip-v1.yaml");
    let got = check(
        fx.dir.path(),
        &fx.sources,
        &exempt_plus(("encoder-roundtrip-v1.yaml", "a stated reason for the test")),
    );
    assert_eq!(got, Vec::<String>::new());
}
