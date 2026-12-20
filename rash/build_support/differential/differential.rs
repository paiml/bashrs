//! Differential: `../binding_yaml.rs` (the reader `rash/build.rs` uses for
//! provable-contracts `binding.yaml`) against `serde_yaml_ng`, the YAML crate
//! `build.rs` used before it (RUSTSEC-2024-0449).
//!
//! For every input the old script read, the reader must return the same
//! bindings, and every input it refuses must be a shape it documents as
//! refused. This package is its own workspace (see Cargo.toml), not a bashrs member, so
//! `serde_yaml_ng` never enters bashrs's dependency graph or Cargo.lock.
//!
//! The last two tests compare `contract_equations` (`../binding_check.rs`) with
//! `serde_yaml_ng` the other way round: on generated documents and on the
//! committed contracts it must never return Ok without an equation serde reads.
//!
//! The committed corpus is the bashrs `binding.yaml` fixture plus the inline
//! cases below. To run the same comparison over a provable-contracts
//! checkout, point `BINDING_YAML_CORPUS` at its `contracts/` directory; every
//! `*/binding.yaml` under it is compared, and the test fails if it finds none,
//! so a wrong path cannot pass by reading nothing:
//!
//! ```text
//! BINDING_YAML_CORPUS=../provable-contracts/contracts \
//!   cargo test --manifest-path rash/build_support/differential/Cargo.toml -- --nocapture
//! ```
#![cfg(test)]

#[path = "../binding_yaml.rs"]
#[allow(dead_code)]
mod binding_yaml;

#[path = "../binding_check.rs"]
#[allow(dead_code)]
mod binding_check;

use binding_yaml::{parse_bindings, Binding};

/// The shape the old `build.rs` deserialized, field for field.
#[derive(serde::Deserialize)]
struct OldFile {
    #[allow(dead_code)]
    version: String,
    bindings: Vec<OldBinding>,
}

#[derive(serde::Deserialize)]
struct OldBinding {
    contract: String,
    equation: String,
    status: String,
    #[serde(default)]
    function: Option<String>,
    #[serde(default)]
    file: Option<String>,
    #[serde(default)]
    ticket: Option<String>,
    #[serde(default)]
    requires: Vec<String>,
    #[serde(default)]
    ensures: Vec<String>,
}

fn old_reader(src: &str) -> Option<Vec<Binding>> {
    let f: OldFile = serde_yaml_ng::from_str(src).ok()?;
    Some(
        f.bindings
            .into_iter()
            .map(|b| Binding {
                contract: b.contract,
                equation: b.equation,
                status: b.status,
                function: b.function,
                file: b.file,
                ticket: b.ticket,
                requires: b.requires,
                ensures: b.ensures,
            })
            .collect(),
    )
}

/// Compares one input. Returns `true` when both readers agree on the
/// bindings, `false` when the new reader refuses what the old one read.
/// Panics on any other disagreement.
fn compare(name: &str, src: &str) -> bool {
    match (parse_bindings(src), old_reader(src)) {
        (Ok(new), Some(old)) => {
            assert_eq!(new, old, "{name}: readers disagree");
            true
        }
        (Ok(new), None) => {
            panic!(
                "{name}: the reader accepted {} binding(s) serde_yaml_ng refused",
                new.len()
            )
        }
        (Err(_), Some(_)) => false,
        (Err(e), None) => panic!("{name}: neither reader read it ({e}); not a differential case"),
    }
}

const FIXTURE: &str = include_str!("../../tests/data/binding_yaml/bashrs-binding.yaml");

#[test]
fn bashrs_fixture_reads_the_same() {
    assert!(compare("bashrs-binding.yaml", FIXTURE));
    assert!(parse_bindings(FIXTURE).map(|b| b.len()).unwrap_or(0) > 10);
}

#[test]
fn accepted_shapes_read_the_same() {
    let cases = [
        (
            "quotes, comment, null function",
            "version: 1.0.0\nbindings:\n- contract: a-v1.yaml\n  equation: 'it''s'\n  function: \"x::y\" # c\n  status: implemented\n- contract: b.yaml\n  equation: e\n  status: partial\n  function: ~\n",
        ),
        (
            "unused keys with nested lines",
            "version: '1'\ntarget_crate: x\ncritical_path:\n- a\n- b\npolicy:\n  k: v\nbindings:\n  - contract: c\n    notes: >-\n      long: text\n      - more\n    signature: 'fn f(a: u32, cache:\n      &mut C)'\n    equation: e\n    status: implemented\n",
        ),
        ("empty flow list", "version: '1'\nbindings: []\n"),
        (
            "condition lists (CE-4b), deeper than the key and at its column",
            "version: '1'\nbindings:\n- contract: c\n  equation: e\n  status: implemented\n  requires:\n    - x > 0\n    - '!v.is_empty()'  # c\n  ensures:\n  - 'ret.starts_with(\"a: b\")'\n  - \"ret.len() > 1\"\n  function: f\n- contract: c\n  equation: g\n  status: pending\n",
        ),
        (
            "a plain value that starts with # is a comment",
            "version: 1.0.0\nbindings:\n- contract: c.yaml\n  equation: e\n  status: pending\n  ticket: #1225\n- contract: c.yaml\n  equation: f\n  status: pending\n  ticket: '#1225'\n",
        ),
    ];
    for (name, src) in cases {
        assert!(compare(name, src), "{name}: refused, serde_yaml_ng read it");
    }
}

#[test]
fn refused_shapes_are_the_documented_ones() {
    // serde_yaml_ng reads both; the reader refuses both by design (a null
    // required value, a block scalar in a key it uses).
    let item = "version: '1'\nbindings:\n- contract: c\n  equation: e\n";
    for (name, src) in [
        (
            "block scalar status",
            format!("{item}  status: |\n    implemented\n"),
        ),
        ("anchor", format!("{item}  status: &a implemented\n")),
    ] {
        assert!(!compare(name, &src), "{name}: expected a refusal");
    }
}

#[test]
fn corpus_from_env_reads_the_same() {
    let Ok(dir) = std::env::var("BINDING_YAML_CORPUS") else {
        eprintln!("BINDING_YAML_CORPUS unset: the corpus comparison did not run");
        return;
    };
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("BINDING_YAML_CORPUS={dir}: {e}"))
        .filter_map(|e| e.ok())
        .map(|e| e.path().join("binding.yaml"))
        .filter(|p| p.is_file())
        .collect();
    files.sort();
    assert!(
        !files.is_empty(),
        "BINDING_YAML_CORPUS={dir}: no */binding.yaml found"
    );
    let (mut same, mut refused) = (0usize, Vec::new());
    for p in &files {
        let src = std::fs::read_to_string(p).expect("read binding.yaml");
        if compare(&p.display().to_string(), &src) {
            same += 1;
        } else {
            refused.push(p.display().to_string());
        }
    }
    eprintln!(
        "binding.yaml corpus: {} file(s), {same} identical, {} refused {refused:?}",
        files.len(),
        refused.len()
    );
    assert!(
        refused.is_empty(),
        "the reader refused corpus files serde_yaml_ng read: {refused:?}"
    );
}

// ---- contract_equations (../binding_check.rs) against serde_yaml_ng ----

/// What serde reads as the keys of a top-level `equations` mapping, or `None`
/// when the text is not one document with such a mapping.
fn serde_equations(src: &str) -> Option<Vec<String>> {
    let doc: serde_yaml_ng::Value = serde_yaml_ng::from_str(src).ok()?;
    let equations = doc.as_mapping()?.get("equations")?.as_mapping()?;
    let name = |key: &serde_yaml_ng::Value| match key {
        serde_yaml_ng::Value::String(s) => s.clone(),
        serde_yaml_ng::Value::Number(n) => n.to_string(),
        serde_yaml_ng::Value::Bool(b) => b.to_string(),
        other => format!("{other:?}"),
    };
    Some(equations.keys().map(name).collect())
}

/// The equation serde reads and `contract_equations` returns Ok without.
fn hidden_equation(src: &str) -> Option<String> {
    let ours = binding_check::contract_equations(src).ok()?;
    let theirs = serde_equations(src)?;
    theirs.into_iter().find(|key| !ours.contains(key))
}

const TOP_LINES: &[&str] = &[
    "b: x'",
    "b: x\"",
    "b: 1]",
    "b: 1}",
    "a: 'x ''",
    "equations: '",
    "equations: [",
    "equations:\u{a0}",
    "equations:",
    "equations: ",
    "equations: {}",
    "equations: {z: 1}",
    "equations: # c",
    "equations:\t",
    "equations:#c",
    "equations: &a",
    "equations: *a",
    "equations: |",
    "equations: >",
    "equations: !!map",
    "equations :",
    "\"equations\":",
    "'equations':",
    "&k equations:",
    "!!str equations:",
    "? equations",
    ": {z: 1}",
    "{equations: {z: 1}}",
    "--- {equations: {z: 1}}",
    "---",
    "--- # c",
    "...",
    "%YAML 1.2",
    "%TAG ! tag:x,2000:",
    "a: 1",
    "a:",
    "a: &a",
    "a: |",
    "a: >-",
    "a: \"x",
    "a: 'x",
    "x\"",
    "x'",
    "a: [1,",
    "]",
    "a: {b: 1,",
    "}",
    "<<: *a",
    "- x",
    "-",
    "- equations:",
    "# c",
    "",
    "\tequations:",
    "Equations:",
    "equations",
    "equations::",
    "a: 1 # equations:",
];

const BLOCK_LINES: &[&str] = &[
    "  z: 'a",
    "  z: \"a",
    "  w: b'",
    "  w: b\"",
    "  z: [a,",
    "  z: {a: 1,",
    "  w: 1]",
    "  w: 1}",
    "    f: 'a",
    "    f: \"a",
    "      b: x'",
    "      b: x\"",
    "    - g: 'a",
    "    - 'a",
    "    b: x'",
    "  '",
    "  # it's",
    "  z: 1 # it's",
    "  z: a'b",
    "  z: |",
    "      it's [",
    "  z: 1",
    "  w:",
    "  y: 2 # c",
    "    formula: q",
    "    z: 1",
    "      v: 1",
    "  equations:",
    " u: 1",
    "   t: 1",
    "\tz: 1",
    "  \tz: 1",
    "  - z",
    "  \"q\": 1",
    "  'q': 1",
    "  ? z",
    "  : 1",
    "  z: {w: 1}",
    "  &b z: 1",
    "  !!str z: 1",
    "  z : 1",
    "  z:1",
    "  z.w: 1",
    "  <<: *a",
    "  z",
    "  1: 2",
    "  true: 1",
    "  ~: 1",
    "  z: |",
    "  z: >",
    "  z: [a,",
    "  w: 1]",
    "  z: \"x",
    "  w: 1\"",
    "  ",
    "\t",
    "  # c",
    "  z: &b",
    "  w: *b",
    "  z: 1, w: 2",
    "  {z: 1}",
    "  z:",
    "  ---",
    "  ...",
];

const BREAKS: &[&str] = &[
    "\n", "\n", "\n", "\n", "\n", "\n", "\n", "\n", "\r\n", "\r", "\u{85}", "\u{2028}", "\u{2029}",
    "\u{c}", "\u{b}", "\u{0}", "\n\n", " ", "",
];

/// A small deterministic generator (xorshift): no dependency, same cases every run.
struct Cases(u64);

impl Cases {
    fn pick<'a>(&mut self, from: &[&'a str]) -> &'a str {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        from[(self.0 % from.len() as u64) as usize]
    }

    fn document(&mut self) -> String {
        let mut doc = String::from(self.pick(&["", "", "", "", "", "\u{feff}", "  ", "\n"]));
        let lines = 1 + self.pick(&["a", "b", "c", "d", "e", "f", "g"]).as_bytes()[0] - b'a';
        for _ in 0..lines {
            let pool = self.pick(&["top", "block", "block"]);
            doc.push_str(self.pick(if pool == "top" {
                TOP_LINES
            } else {
                BLOCK_LINES
            }));
            doc.push_str(self.pick(BREAKS));
        }
        doc
    }
}

#[test]
fn contract_equations_never_hides_an_equation_serde_reads() {
    let mut cases = Cases(0x9E37_79B9_7F4A_7C15);
    let mut both_read = 0;
    for _ in 0..10_000_000 {
        let doc = cases.document();
        if let Some(key) = hidden_equation(&doc) {
            panic!("equation {key:?} is hidden in {doc:?}");
        }
        both_read += usize::from(
            binding_check::contract_equations(&doc).is_ok_and(|keys| !keys.is_empty())
                && serde_equations(&doc).is_some(),
        );
    }
    // The generator must reach the interesting region, or the loop proves nothing.
    assert!(both_read > 1_000, "{both_read} documents read by both");
}

/// Lines that open, continue or close a quoted or flow value, at each depth.
const OPEN_LINES: &[&str] = &[
    "equations:",
    "a: 1",
    "a: 'x",
    "a: \"x",
    "a: [1,",
    "b: x'",
    "b: x\"",
    "b: 1]",
    "  z: 1",
    "  w:",
    "  z: 'a",
    "  z: \"a",
    "  z: [a,",
    "  w: b'",
    "  w: b\"",
    "  w: 1]",
    "  z: |",
    "    f: 'a",
    "    b: x'",
    "      b: x'",
    "    - 'a",
];

// Every document of up to five of those lines, not a sample: a value left open
// across lines is too rare for the random generator above to reach.
#[test]
fn contract_equations_never_hides_an_equation_behind_an_open_value() {
    let (mut both_read, mut total) = (0, 0u64);
    for lines in 1..=5u32 {
        for case in 0..OPEN_LINES.len().pow(lines) {
            let mut doc = String::new();
            let mut rest = case;
            for _ in 0..lines {
                doc.push_str(OPEN_LINES[rest % OPEN_LINES.len()]);
                doc.push('\n');
                rest /= OPEN_LINES.len();
            }
            if let Some(key) = hidden_equation(&doc) {
                panic!("equation {key:?} is hidden in {doc:?}");
            }
            total += 1;
            both_read += usize::from(
                binding_check::contract_equations(&doc).is_ok_and(|keys| !keys.is_empty())
                    && serde_equations(&doc).is_some(),
            );
        }
    }
    assert!(
        total > 4_000_000 && both_read > 1_000,
        "{both_read} of {total} read by both"
    );
}

#[test]
fn committed_contracts_read_the_same_as_serde() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../contracts");
    let mut read = 0;
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap().to_string();
        if !name.ends_with(".yaml") || name == "binding.yaml" {
            continue;
        }
        let src = std::fs::read_to_string(&path).unwrap();
        let mut ours =
            binding_check::contract_equations(&src).unwrap_or_else(|e| panic!("{name}: {e}"));
        let mut theirs = serde_equations(&src).unwrap_or_default();
        ours.sort();
        theirs.sort();
        assert_eq!(ours, theirs, "{name}");
        read += 1;
    }
    assert!(read >= 19, "{read} contracts read");
}
