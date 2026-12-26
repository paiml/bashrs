#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
#![allow(non_snake_case)]
//! Provable Contract Tests: corpus-registry-v1.yaml (PMAT-245 / #284)
//!
//! The corpus registry is the project's regression corpus. From 2026-03-25
//! through v7.0.1 it silently held zero entries, and `bashrs corpus run`
//! reported 0 failures / 0 entries as a clean run. Every test here is a way
//! for an empty, truncated, or filler-populated registry to FAIL loudly.
//!
//! Reference: docs/audit/quality-report09-2026.md §2, GH-284, PR #285.

use std::collections::HashSet;
use std::sync::OnceLock;

use bashrs::corpus::{CorpusEntry, CorpusFormat, CorpusRegistry, CorpusRunner, CorpusTier};
use bashrs::Config;

/// The data file the registry is compiled from, read here independently of
/// the loader so a truncated parse cannot agree with itself.
const CORPUS_DATA: &str = include_str!("../src/corpus/registry/corpus_data.jsonl");

/// Release bar (CLAUDE.md, Release Schedule): `bashrs corpus run` must report
/// at least this many entries before a release may ship. The bar is the
/// count the previous release shipped with, so it ratchets: 17,942 at the
/// #284 restore, 18,592 at v7.3.0 (PMAT-263 raised it when v7.4.0 grew the
/// corpus to 18,795).
const RELEASE_BAR: usize = 18_592;

fn shared_full() -> &'static CorpusRegistry {
    static FULL: OnceLock<CorpusRegistry> = OnceLock::new();
    FULL.get_or_init(CorpusRegistry::load_full)
}

fn ids(registry: &CorpusRegistry) -> Vec<&str> {
    registry.entries.iter().map(|e| e.id.as_str()).collect()
}

fn id_set(registry: &CorpusRegistry) -> HashSet<&str> {
    ids(registry).into_iter().collect()
}

// ============================================================================
// F-CORPUS-001: load_full() meets the release bar
// ============================================================================

#[test]
fn F_CORPUS_001_load_full_meets_release_bar() {
    let n = shared_full().len();
    assert!(
        n >= RELEASE_BAR,
        "load_full() returned {n} entries, release bar is {RELEASE_BAR} — \
         the corpus has been stubbed or truncated again (GH-284)"
    );
}

// ============================================================================
// F-CORPUS-002: a known entry is present and is not filler
// ============================================================================

#[test]
fn F_CORPUS_002_b001_is_pinned_and_not_filler() {
    let registry = shared_full();
    let b001 = registry
        .entries
        .iter()
        .find(|e| e.id == "B-001")
        .expect("entry B-001 missing — the registry is populated but not with the corpus");
    assert!(!b001.input.is_empty(), "B-001 has an empty input");
    assert!(
        !b001.expected_output.is_empty(),
        "B-001 has an empty expected_output"
    );
    assert_eq!(b001.format, CorpusFormat::Bash, "B-001 is a Bash entry");
    assert_eq!(
        b001.name, "variable-assignment",
        "B-001 is the variable-assignment entry"
    );
}

// ============================================================================
// F-CORPUS-003: entry ids are unique
// ============================================================================

#[test]
fn F_CORPUS_003_entry_ids_are_unique() {
    let registry = shared_full();
    let mut seen = HashSet::new();
    let dups: Vec<&str> = ids(registry)
        .into_iter()
        .filter(|id| !seen.insert(*id))
        .collect();
    assert!(
        dups.is_empty(),
        "{} duplicate entry ids inflate the count without adding coverage; first: {:?}",
        dups.len(),
        dups.first()
    );
}

// ============================================================================
// F-CORPUS-004: no entry is empty
// ============================================================================

#[test]
fn F_CORPUS_004_no_entry_is_empty() {
    let registry = shared_full();
    let empty: Vec<String> = registry
        .entries
        .iter()
        .filter(|e| {
            e.id.is_empty()
                || e.name.is_empty()
                || e.input.is_empty()
                || e.expected_output.is_empty()
        })
        .map(|e| e.id.clone())
        .collect();
    assert!(
        empty.is_empty(),
        "{} entries have an empty id, name, input or expected_output and would pass every \
         dimension vacuously; first: {:?}",
        empty.len(),
        empty.first()
    );
}

// ============================================================================
// F-CORPUS-005: all three formats are represented at their measured scale
// ============================================================================

#[test]
fn F_CORPUS_005_all_three_formats_present() {
    let registry = shared_full();
    let count = |f: CorpusFormat| registry.by_format(f).len();
    let (bash, make, docker) = (
        count(CorpusFormat::Bash),
        count(CorpusFormat::Makefile),
        count(CorpusFormat::Dockerfile),
    );
    // Measured at the restore (PR #285): 16,431 / 804 / 707.
    assert!(bash >= 16_000, "Bash entries: {bash}, expected >= 16000");
    assert!(make >= 800, "Makefile entries: {make}, expected >= 800");
    assert!(
        docker >= 700,
        "Dockerfile entries: {docker}, expected >= 700"
    );
    assert_eq!(
        bash + make + docker,
        registry.len(),
        "every entry has one of the three formats"
    );
}

// ============================================================================
// F-CORPUS-006: load_full() is deterministic
// ============================================================================

#[test]
fn F_CORPUS_006_load_full_is_deterministic() {
    let first = CorpusRegistry::load_full();
    let second = CorpusRegistry::load_full();
    assert_eq!(first.len(), second.len(), "two loads disagree on the count");
    assert_eq!(
        ids(&first),
        ids(&second),
        "two loads return different ids or a different order"
    );
}

// ============================================================================
// F-CORPUS-007: the registry agrees with the data file
// ============================================================================

#[test]
fn F_CORPUS_007_registry_agrees_with_data_file() {
    let lines = CORPUS_DATA.lines().filter(|l| !l.trim().is_empty()).count();
    let loaded = shared_full().len();
    assert_eq!(
        loaded, lines,
        "load_full() has {loaded} entries but corpus_data.jsonl has {lines} non-empty lines — \
         the parser dropped lines, so the count the runner reports is not the corpus that ships"
    );
    assert!(
        lines >= RELEASE_BAR,
        "the shipped data file itself is below the release bar: {lines}"
    );
}

// ============================================================================
// F-CORPUS-008: tier loaders are non-empty subsets of load_full()
// ============================================================================

#[test]
fn F_CORPUS_008_tier_loads_are_subsets_of_full() {
    let full = shared_full();
    let full_ids = id_set(full);
    let chain = [
        ("load_tier1", CorpusRegistry::load_tier1()),
        (
            "load_tier1_and_tier2",
            CorpusRegistry::load_tier1_and_tier2(),
        ),
        ("load_all", CorpusRegistry::load_all()),
        (
            "load_all_with_adversarial",
            CorpusRegistry::load_all_with_adversarial(),
        ),
    ];
    let mut prev: Option<(&str, HashSet<&str>)> = None;
    for (name, registry) in &chain {
        let this = id_set(registry);
        assert!(!this.is_empty(), "{name}() returned no entries");
        assert!(
            this.is_subset(&full_ids),
            "{name}() selects entries load_full() does not contain"
        );
        if let Some((prev_name, prev_ids)) = &prev {
            assert!(
                prev_ids.is_subset(&this),
                "{prev_name}() is not a subset of {name}() — the tier chain is not monotone"
            );
        }
        prev = Some((name, this));
    }
    assert!(
        chain[3].1.len() < full.len(),
        "load_full() must be strictly larger than the adversarial subset, else the bitmask is unused"
    );
}

// ============================================================================
// F-CORPUS-009: a deterministic sample transpiles to its pinned output
//
// Review quorum on PR #285 (3/3 lanes): F-CORPUS-007 parses the same
// include_str! the loader parses, so 17,942 unique synthetic entries plus
// B-001 would satisfy F-001..F-008. This test is the independent check: the
// entries must actually transpile, through the same runner that produces the
// V2 score, to the output they claim.
// ============================================================================

#[test]
fn F_CORPUS_009_sampled_entries_transpile_to_their_pinned_output() {
    let registry = shared_full();
    let runner = CorpusRunner::new(Config::default());
    let sample: Vec<&CorpusEntry> = registry.entries.iter().step_by(50).collect();
    assert!(
        sample.len() >= 300,
        "sample of every 50th entry is {} entries",
        sample.len()
    );

    let run = |entries: &[&CorpusEntry]| -> Vec<(String, bool, bool)> {
        let results = entries.iter().map(|entry| {
            let result = runner.run_entry_with_trace(entry);
            (entry.id.clone(), result.transpiled, result.output_contains)
        });
        results.collect()
    };
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let results: Vec<(String, bool, bool)> = std::thread::scope(|scope| {
        let parts: Vec<_> = sample
            .chunks(sample.len().div_ceil(threads))
            .map(|part| scope.spawn(|| run(part)))
            .collect();
        let part = |handle: std::thread::ScopedJoinHandle<'_, _>| handle.join().unwrap();
        parts.into_iter().flat_map(part).collect()
    });
    assert_eq!(results.len(), sample.len(), "every sampled entry ran");

    let refused: HashSet<&str> = REFUSED_ENTRIES.into_iter().collect();
    let mut not_transpiled = Vec::new();
    let mut not_contained = Vec::new();
    for (id, transpiled, output_contains) in results {
        if !transpiled {
            // F-CORPUS-015 proves that each of these is refused, and why.
            if !refused.contains(id.as_str()) {
                not_transpiled.push(id);
            }
        } else if !output_contains {
            not_contained.push(id);
        }
    }
    // Dimension A (transpilation) measured 17942/17942 at the restore.
    assert!(
        not_transpiled.is_empty(),
        "{} of {} sampled entries do not transpile — the registry holds inputs that are not \
         corpus entries; first: {:?}",
        not_transpiled.len(),
        sample.len(),
        not_transpiled.first()
    );
    // Dimension B1 (containment) measured 17919/17942 = 99.87%; allow 2% in a sample.
    let max_miss = sample.len() / 50;
    assert!(
        not_contained.len() <= max_miss,
        "{} of {} sampled entries transpile to something that does not contain their \
         expected_output (allowed {max_miss}) — the outputs are not the corpus's; first: {:?}",
        not_contained.len(),
        sample.len(),
        not_contained.first()
    );
}

// ============================================================================
// F-CORPUS-010: pinned entries per format, and the corpus has mass
// ============================================================================

/// The entries that `bashrs build` refuses, because it has no translation for them (#1387): an index
/// of an index (`a[i][j]`), a block or a closure as a value, and a bool function that also prints.
/// Up to 8.1.0 they became scripts that did something else, and counted as passed. They stay in the
/// corpus and count as failed. Take an entry off this list when `build` learns its form.
const REFUSED_ENTRIES: [&str; 37] = [
    "B-1195", "B-1197", "B-1227", "B-1228", "B-1240", "B-1280", "B-1286", "B-1383", "B-1685",
    "B-14409", "B-14412", "B-14469", "B-14622", "B-15210", "B-15217", "B-15220", "B-15284",
    "B-15677", "B-15683", "B-15685", "B-15686", "B-15688", "B-15689", "B-15693", "B-15697",
    "B-15698", "B-15700", "B-15701", "B-15702", "B-15703", "B-15704", "B-15705", "B-15706",
    "B-15707", "B-15708", "B-15709", "B-16568",
];

#[test]
fn F_CORPUS_015_the_refused_entries_are_the_pinned_ones() {
    let config = Config::default();
    let entries: Vec<&CorpusEntry> = shared_full()
        .entries
        .iter()
        .filter(|entry| entry.format == CorpusFormat::Bash)
        .collect();
    let refuse = |part: &[&CorpusEntry]| -> Vec<(String, String)> {
        let errors = part.iter().filter_map(|entry| {
            let error = bashrs::transpile(&entry.input, &config).err()?;
            Some((entry.id.clone(), error.to_string()))
        });
        errors.collect()
    };
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let refused: Vec<(String, String)> = std::thread::scope(|scope| {
        let parts: Vec<_> = entries
            .chunks(entries.len().div_ceil(threads))
            .map(|part| scope.spawn(|| refuse(part)))
            .collect();
        let part = |handle: std::thread::ScopedJoinHandle<'_, _>| handle.join().unwrap();
        parts.into_iter().flat_map(part).collect()
    });

    let ids: Vec<&str> = refused.iter().map(|(id, _)| id.as_str()).collect();
    let found: HashSet<&str> = ids.iter().copied().collect();
    let pinned: HashSet<&str> = REFUSED_ENTRIES.into_iter().collect();
    let new: Vec<_> = found.difference(&pinned).collect();
    let gone: Vec<_> = pinned.difference(&found).collect();
    assert!(new.is_empty(), "entries that build now refuses: {new:?}");
    assert!(gone.is_empty(), "take these off REFUSED_ENTRIES: {gone:?}");

    for (id, error) in &refused {
        let forms = [
            "nested index expression",
            "block expression",
            "prints to stdout",
        ];
        assert!(
            forms.iter().any(|form| error.contains(form)),
            "{id}: the error does not name the form: {error}"
        );
    }
}

#[test]
fn F_CORPUS_010_pinned_entries_per_format_and_corpus_mass() {
    let registry = shared_full();
    // Written here by hand from the restored blob cf5b6e8dd8 — not read from the data file.
    let pins = [
        ("B-001", CorpusFormat::Bash, "greeting='hello'"),
        ("M-001", CorpusFormat::Makefile, "CC := gcc"),
        ("D-001", CorpusFormat::Dockerfile, "FROM alpine:3.18"),
    ];
    for (id, format, expected) in pins {
        let entry = registry
            .entries
            .iter()
            .find(|e| e.id == id)
            .unwrap_or_else(|| panic!("pinned entry {id} is missing"));
        assert_eq!(entry.format, format, "{id} has the wrong format");
        assert_eq!(
            entry.expected_output, expected,
            "{id} expected_output has changed"
        );
    }
    // Measured at the restore: 2,908,886 bytes of Rust input, 352,929 bytes of expected output.
    // Filler with minimal inputs cannot reach these floors.
    let input_bytes: usize = registry.entries.iter().map(|e| e.input.len()).sum();
    let output_bytes: usize = registry
        .entries
        .iter()
        .map(|e| e.expected_output.len())
        .sum();
    assert!(
        input_bytes >= 2_500_000,
        "corpus input mass is {input_bytes} bytes, expected >= 2.5 MB"
    );
    assert!(
        output_bytes >= 300_000,
        "corpus expected-output mass is {output_bytes} bytes, expected >= 300 KB"
    );
}

/// Negative control for F-CORPUS-009: the instrument must fire on filler.
/// Three structurally valid entries (unique ids, non-empty fields) whose
/// inputs are not corpus entries must be reported as not transpiled or not
/// containing their expected output. If this test ever passes vacuously,
/// F-CORPUS-009 has stopped measuring anything.
#[test]
fn F_CORPUS_009_negative_control_filler_is_rejected() {
    let runner = CorpusRunner::new(Config::default());
    let filler = [
        CorpusEntry::new(
            "X-001",
            "filler-whitespace",
            "not a corpus entry",
            CorpusFormat::Bash,
            CorpusTier::Trivial,
            "            ",
            "echo filler",
        ),
        CorpusEntry::new(
            "X-002",
            "filler-wrong-output",
            "valid input, wrong expected output",
            CorpusFormat::Bash,
            CorpusTier::Trivial,
            "fn main() { let greeting = \"hello\"; }",
            "greeting='goodbye'",
        ),
        CorpusEntry::new(
            "X-003",
            "filler-not-rust",
            "shell where Rust should be",
            CorpusFormat::Makefile,
            CorpusTier::Trivial,
            "CC := gcc",
            "CC := gcc",
        ),
    ];
    for entry in &filler {
        let result = runner.run_entry_with_trace(entry);
        assert!(
            !result.transpiled || !result.output_contains,
            "filler entry {} was accepted (transpiled={}, output_contains={}) — F-CORPUS-009 cannot fire",
            entry.id,
            result.transpiled,
            result.output_contains
        );
    }
}
