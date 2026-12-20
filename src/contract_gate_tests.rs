//! CE-5 (#1236): the contract gates, run inside `cargo test --workspace --lib`.
//!
//! Contract: `.pmat-work/1236/contract.json`. The `ci / test` job runs library
//! tests only, so these tests call the `pv` command surface in-process from the
//! `aprender-contracts-cli` library. Its version is pinned to
//! `contracts/TOOLCHAIN` and locked in `Cargo.lock`, so every runner checks the
//! contracts with the same verifier and none needs a `pv` binary.
//!
//! Each gate has a planted failure beside it: a gate that cannot return
//! non-zero would read green whatever the contracts say.
#![allow(non_snake_case, clippy::unwrap_used, clippy::expect_used)]

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

/// The verifier prints to the process's standard output; one call at a time
/// keeps the reports of two gates apart when tests share a process.
static PV: Mutex<()> = Mutex::new(());

fn lock() -> MutexGuard<'static, ()> {
    PV.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn contracts() -> PathBuf {
    repo().join("contracts")
}

/// Run `pv <args>` in-process and return its exit code.
fn pv(args: &[&Path]) -> i32 {
    let _one_at_a_time = lock();
    let mut argv: Vec<OsString> = vec![OsString::from("pv")];
    argv.extend(args.iter().map(|a| a.as_os_str().to_os_string()));
    aprender_contracts_cli::run_cli_code(argv)
}

fn p(text: &str) -> &Path {
    Path::new(text)
}

/// Every contract file a gate reads one at a time: `contracts/*.yaml` without
/// the binding registry, sorted.
fn contract_files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "yaml"))
        .filter(|path| path.file_name().is_some_and(|name| name != "binding.yaml"))
        .collect();
    files.sort();
    files
}

/// Copy `contracts/*` (files only, links followed) into `<dir>/contracts`.
fn copy_contracts(dir: &Path) -> PathBuf {
    let to = dir.join("contracts");
    std::fs::create_dir_all(&to).unwrap();
    for entry in std::fs::read_dir(contracts()).unwrap() {
        let from = entry.unwrap().path();
        if from.is_file() {
            std::fs::copy(&from, to.join(from.file_name().unwrap())).unwrap();
        }
    }
    to
}

/// `text` without its top-level `key:` block.
fn without_block(text: &str, key: &str) -> String {
    let mut out = String::new();
    let mut skipping = false;
    for line in text.lines() {
        let top_level = !line.starts_with([' ', '-', '#']) && line.contains(':');
        if top_level {
            skipping = line.starts_with(&format!("{key}:"));
        }
        if !skipping {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

// ---------------------------------------------------------------- GATE-001

#[test]
fn test_CE_005_gate_lint_passes_on_the_committed_contracts() {
    let dir = contracts();
    let code = pv(&[
        p("lint"),
        &dir,
        p("--no-cache"),
        p("--armed-baseline-ref"),
        p("HEAD"),
        // CE-6: Gate 4 only counts `test_`/`prop_` names; the strict gate binds every
        // entry, and fails the run on a dangling one only together with `--strict`.
        p("--strict-test-binding"),
        p("--strict"),
    ]);
    assert_eq!(code, 0, "`pv lint contracts` must pass");
}

#[test]
fn test_CE_005_gate_lint_fails_without_the_source_it_refers_to() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = copy_contracts(tmp.path());
    let code = pv(&[
        p("lint"),
        &dir,
        p("--no-cache"),
        p("--strict-test-binding"),
        p("--strict"),
    ]);
    assert_ne!(
        code, 0,
        "contracts with no source beside them must fail lint"
    );
}

// ---------------------------------------------------------------- GATE-002

#[test]
fn test_CE_005_gate_obligations_pass_on_the_committed_contracts() {
    assert_eq!(pv(&[p("obligations"), p("--gate"), &repo()]), 0);
}

#[test]
fn test_CE_005_gate_obligations_fail_without_falsification_tests() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = copy_contracts(tmp.path());
    assert_eq!(
        pv(&[p("obligations"), p("--gate"), tmp.path()]),
        0,
        "the unchanged copy must pass, or the planted failure proves nothing"
    );
    let file = dir.join("transpiler-core-v1.yaml");
    let text = std::fs::read_to_string(&file).unwrap();
    let cut = without_block(&text, "falsification_tests");
    assert_ne!(
        cut, text,
        "the contract must have falsification tests to lose"
    );
    std::fs::write(&file, cut).unwrap();
    assert_ne!(pv(&[p("obligations"), p("--gate"), tmp.path()]), 0);
}

// ---------------------------------------------------------------- GATE-003

#[test]
fn test_CE_005_gate_bindings_resolve_on_the_committed_tree() {
    // pv looks for the source tree in `<three parents of the binding>/<target_crate>`
    // first, and only then in the nearest ancestor holding `src/` or `crates/`.
    // Reached through a link named after `target_crate` in a directory of our own,
    // both rules name this checkout, whatever it is called and whatever sits
    // beside it (a sibling checkout named `bashrs` would otherwise be read instead).
    let tmp = tempfile::tempdir().unwrap();
    let link = tmp.path().join("bashrs");
    std::os::unix::fs::symlink(repo(), &link).unwrap();
    let dir = link.join("contracts");
    let binding = dir.join("binding.yaml");
    assert_eq!(
        pv(&[p("proof-status"), p("--binding"), &binding, &dir]),
        0,
        "`pv proof-status --binding` must find every bound function"
    );
    assert_eq!(pv(&[p("verify-bindings"), &binding]), 0);
}

#[test]
fn test_CE_005_gate_bindings_fail_for_functions_that_are_not_there() {
    // Same two rules as above. The copy sits two levels inside a directory of
    // our own, so `<three parents>/bashrs` is a path we know is absent, and the
    // empty `src/` beside the copy makes the nearest ancestor a tree with no
    // function in it. pv also reads `src/` under the working directory, which
    // here is this checkout, so one binding is renamed to a function that no
    // tree has: the failure cannot depend on what this checkout holds (#1253).
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("outer").join("tree");
    std::fs::create_dir_all(root.join("src")).unwrap();
    let dir = copy_contracts(&root);
    let binding = dir.join("binding.yaml");
    let text = std::fs::read_to_string(&binding).unwrap();
    let absent = ["ce5", "planted", "absent", "function"].join("_");
    let planted = text.replacen(
        "  function: extract\n",
        &format!("  function: {absent}\n"),
        1,
    );
    assert_ne!(planted, text, "the binding to rename is gone");
    std::fs::write(&binding, planted).unwrap();
    assert_ne!(
        pv(&[p("proof-status"), p("--binding"), &binding, &dir]),
        0,
        "a binding with no source beside it must fail proof-status"
    );
    assert_ne!(pv(&[p("verify-bindings"), &binding]), 0);
}

// ---------------------------------------------------------------- GATE-004

#[test]
fn test_CE_005_gate_no_invariant_contradicts_its_formula() {
    let files = contract_files(&contracts());
    assert!(files.len() >= 19, "found only {} contracts", files.len());
    for file in files {
        assert_eq!(
            pv(&[p("check-symbolic"), &file]),
            0,
            "{} states an invariant its formula violates",
            file.display()
        );
    }
}

#[test]
fn test_CE_005_gate_a_contradicted_invariant_fails() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("planted-v1.yaml");
    let text = std::fs::read_to_string(contracts().join("transpiler-core-v1.yaml")).unwrap();
    let mut planted = String::new();
    for line in text.lines() {
        if line.trim_start().starts_with("formula:") {
            planted.push_str("    formula: f(x) = x + 1\n");
        } else if line.trim() == "- Same input produces identical output (deterministic)" {
            planted.push_str("    - f(0) = 2\n");
        } else {
            planted.push_str(line);
            planted.push('\n');
        }
    }
    assert!(planted.contains("f(x) = x + 1") && planted.contains("- f(0) = 2"));
    std::fs::write(&file, planted).unwrap();
    assert_ne!(pv(&[p("check-symbolic"), &file]), 0);
}

// ---------------------------------------------------------------- GATE-007

/// The programs the contract tests in this workspace start. A runner without
/// one fails here by name, not somewhere inside another test.
#[test]
fn test_CE_005_gate_every_program_the_contract_tests_start_is_present() {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let missing: Vec<&str> = ["cargo", "git", "make", "sh", "shellcheck"]
        .into_iter()
        .filter(|tool| !std::env::split_paths(&path).any(|dir| dir.join(tool).is_file()))
        .collect();
    assert!(missing.is_empty(), "not on PATH: {missing:?}");
}

// ---------------------------------------------------------------- GATE-008

#[test]
fn test_CE_005_gate_ci_workflow_has_the_same_jobs() {
    let text = std::fs::read_to_string(repo().join(".github/workflows/ci.yml")).unwrap();
    let jobs: Vec<&str> = text
        .lines()
        .skip_while(|line| *line != "jobs:")
        .skip(1)
        .filter(|line| line.starts_with("  ") && !line.starts_with("   "))
        .filter(|line| !line.trim_start().starts_with('#'))
        .map(|line| line.trim().trim_end_matches(':'))
        .collect();
    assert_eq!(
        jobs,
        [
            "ci",
            "gate",
            "gate-truth",
            "no-pull-request-target",
            "runner-smells"
        ]
    );
}

// ---------------------------------------------------------------- CE-6 (#1237)
//
// Contract: `.pmat-work/1237/contract.json`. Every `falsification_tests:` entry of a
// top-level contract names one real test that `ci / test` runs, and every proof
// obligation is cited by an entry. `pv lint --strict-test-binding` classifies prose
// as unbindable and never flags it, so these checks read the YAML and the sources
// themselves. They are pure functions of (contract text, source index): the planted
// cases below edit strings and build an in-memory index, so they read no temporary
// directory, no working directory and nothing outside the repository.

use serde_json::Value;
use std::collections::BTreeMap;

/// Cargo package name and its directory; the packages whose `--lib` target `ci / test` runs.
const PACKAGES: [(&str, &str); 3] = [
    ("bashrs", "rash"),
    ("bashrs-specs", "."),
    ("bashrs-oracle", "bashrs-oracle"),
];

/// The test functions of one `--lib` test target: name -> number of definitions.
type LibTests = BTreeMap<String, usize>;
/// Package name -> its lib test functions.
type Index = BTreeMap<String, LibTests>;

/// Name of the function declared on `line`, if it declares one.
fn fn_name(line: &str) -> Option<String> {
    let mut rest = line;
    for prefix in ["pub(crate) ", "pub(super) ", "pub ", "async ", "unsafe "] {
        rest = rest.strip_prefix(prefix).unwrap_or(rest);
    }
    let name: String = rest
        .strip_prefix("fn ")?
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect();
    (!name.is_empty()).then_some(name)
}

/// Names of the functions in `text` that carry `#[test]` and are not `#[ignore]`d.
/// Line based, like `pv`'s own scan; comment lines are skipped.
fn runnable_tests(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut attrs: Vec<&str> = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        if line.starts_with("#[") {
            attrs.push(line);
            continue;
        }
        let runs = attrs.iter().any(|a| a.starts_with("#[test]"))
            && !attrs.iter().any(|a| a.contains("ignore"));
        if let (true, Some(name)) = (runs, fn_name(line)) {
            out.push(name);
        }
        attrs.clear();
    }
    out
}

/// Every `.rs` file under `dir`, sorted.
fn rs_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(rs_files(&path));
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
    out.sort();
    out
}

/// The files `#[path = "..."]` attributes of `lib_rs` pull into the crate, resolved from `src`.
fn path_attribute_files(lib_rs: &str, src: &Path) -> Vec<PathBuf> {
    lib_rs
        .lines()
        .map(str::trim)
        .filter_map(|line| line.strip_prefix("#[path = \""))
        .filter_map(|rest| rest.split('"').next())
        .filter_map(|rel| src.join(rel).canonicalize().ok())
        .collect()
}

/// The source files of the `--lib` test target of the package in `dir`: its `src/`
/// tree plus the files its `src/lib.rs` includes with `#[path]`. A file under `src/`
/// counts without proof that a `mod` reaches it (see the limits of the contract).
fn lib_files(dir: &Path) -> Vec<PathBuf> {
    let src = dir.join("src");
    let mut files: Vec<PathBuf> = rs_files(&src)
        .into_iter()
        .filter_map(|f| f.canonicalize().ok())
        .collect();
    let lib = std::fs::read_to_string(src.join("lib.rs")).unwrap_or_default();
    files.extend(path_attribute_files(&lib, &src));
    files.sort();
    files.dedup();
    files
}

/// Count the runnable tests of every source text.
fn lib_tests<'a>(sources: impl IntoIterator<Item = &'a str>) -> LibTests {
    let mut tests = LibTests::new();
    for text in sources {
        for name in runnable_tests(text) {
            *tests.entry(name).or_insert(0) += 1;
        }
    }
    tests
}

/// The index of the committed tree.
fn repo_index() -> Index {
    let mut index = Index::new();
    for (package, dir) in PACKAGES {
        let manifest = std::fs::read_to_string(repo().join(dir).join("Cargo.toml")).unwrap();
        assert!(
            manifest.contains(&format!("name = \"{package}\"")),
            "{dir}/Cargo.toml is not package {package}"
        );
        let texts: Vec<String> = lib_files(&repo().join(dir))
            .iter()
            .map(|file| std::fs::read_to_string(file).unwrap())
            .collect();
        index.insert(
            package.to_string(),
            lib_tests(texts.iter().map(String::as_str)),
        );
    }
    index
}

/// Why `test` is not a binding to exactly one runnable test of the index, if it is not.
fn binding_fault(test: &str, index: &Index) -> Option<String> {
    let words: Vec<&str> = test.split_whitespace().collect();
    let [cargo, run, flag_p, package, lib, filter] = words[..] else {
        return Some(format!(
            "not `cargo test -p <package> --lib <test fn>`: {test:?}"
        ));
    };
    if [cargo, run, flag_p, lib] != ["cargo", "test", "-p", "--lib"] {
        return Some(format!(
            "not `cargo test -p <package> --lib <test fn>`: {test:?}"
        ));
    }
    let Some(tests) = index.get(package) else {
        return Some(format!("package {package:?} has no lib test target here"));
    };
    let selected: usize = tests
        .iter()
        .filter(|(name, _)| name.contains(filter))
        .map(|(_, defined)| *defined)
        .sum();
    match (tests.get(filter), selected) {
        (None, 0) => Some(format!(
            "no runnable test fn named {filter:?} in the {package} lib target"
        )),
        (None, _) => Some(format!(
            "{filter:?} is a fragment of a test name, not a test fn"
        )),
        (Some(&1), 1) => None,
        _ => Some(format!("{filter:?} selects {selected} tests, not one")),
    }
}

/// The `falsification_tests` entries of a parsed contract.
fn falsification_entries(doc: &Value) -> Vec<&Value> {
    doc["falsification_tests"]
        .as_array()
        .map(|list| list.iter().collect())
        .unwrap_or_default()
}

fn parse_contract(text: &str) -> Result<Value, String> {
    serde_saphyr::from_str(text).map_err(|e| format!("unreadable YAML: {e}"))
}

/// Entries whose feature is not built yet. They keep prose in `test:` and are exempt
/// only while they are listed here AND carry `status: pending` with a `ticket:`. The
/// list is closed: a new entry cannot join it by marking itself pending, and a
/// finished feature has to leave it by getting a real test.
const PENDING: [(&str, &str); 4] = [
    ("lint-triage-v1", "F-LT-011"),
    ("lint-triage-v1", "F-LT-012"),
    ("lint-triage-v1", "F-LT-013"),
    ("lint-triage-v1", "F-LT-014"),
];

/// Why a listed pending entry is not a well-formed pending entry, if it is not.
fn pending_fault(entry: &Value) -> Option<String> {
    let marked = entry["status"].as_str() == Some("pending");
    let ticket = entry["ticket"]
        .as_str()
        .is_some_and(|t| !t.trim().is_empty());
    (!(marked && ticket))
        .then(|| "is on the pending list but is not `status: pending` with a `ticket:`".to_string())
}

/// Every way an entry of the contract in `text` is not bound to a test that runs in a lib target.
fn binding_problems(stem: &str, text: &str, index: &Index) -> Vec<String> {
    let doc = match parse_contract(text) {
        Ok(doc) => doc,
        Err(why) => return vec![format!("{stem}: {why}")],
    };
    let mut problems = Vec::new();
    for entry in falsification_entries(&doc) {
        let id = entry["id"].as_str().unwrap_or("?");
        if PENDING.contains(&(stem, id)) {
            problems.extend(pending_fault(entry).map(|why| format!("{stem} {id}: {why}")));
            continue;
        }
        let fault = match entry["test"].as_str() {
            None => Some("has no `test:`".to_string()),
            Some(test) => binding_fault(test, index),
        };
        problems.extend(fault.map(|why| format!("{stem} {id}: {why}")));
    }
    problems
}

/// The obligation ids an entry cites with `obligation:` (a string, comma separated, or a list).
fn cited_ids(entry: &Value) -> Vec<String> {
    let field = &entry["obligation"];
    let raw: Vec<&str> = match (field.as_str(), field.as_array()) {
        (Some(one), _) => vec![one],
        (None, Some(many)) => many.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    };
    raw.iter()
        .flat_map(|s| s.split(','))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Every way the proof obligations of the contract in `text` are not covered by its entries.
fn obligation_problems(stem: &str, text: &str) -> Vec<String> {
    let doc = match parse_contract(text) {
        Ok(doc) => doc,
        Err(why) => return vec![format!("{stem}: {why}")],
    };
    let mut problems = Vec::new();
    let mut ids: Vec<String> = Vec::new();
    for (n, ob) in doc["proof_obligations"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        match ob["id"].as_str().filter(|id| !id.is_empty()) {
            Some(id) if ids.iter().any(|seen| seen == id) => {
                problems.push(format!("{stem}: obligation id {id} is used twice"));
            }
            Some(id) => ids.push(id.to_string()),
            None => problems.push(format!("{stem}: proof_obligations[{n}] has no id")),
        }
    }
    let mut cited: Vec<String> = Vec::new();
    for entry in falsification_entries(&doc) {
        for id in cited_ids(entry) {
            if !ids.contains(&id) {
                let who = entry["id"].as_str().unwrap_or("?");
                problems.push(format!(
                    "{stem} {who}: cites {id}, which is no obligation of the contract"
                ));
            }
            cited.push(id);
        }
    }
    for id in ids.iter().filter(|id| !cited.contains(id)) {
        problems.push(format!(
            "{stem}: obligation {id} is cited by no falsification entry"
        ));
    }
    problems
}

/// `text` with the `test:` of entry `id` set to `test`.
fn with_test(text: &str, id: &str, test: &str) -> String {
    let marker = format!("- id: {id}");
    let mut in_entry = false;
    let mut out = String::new();
    for line in text.lines() {
        if line.trim_start().starts_with("- id:") {
            in_entry = line.trim_start() == marker;
        }
        if in_entry && line.starts_with("  test:") {
            out.push_str(&format!("  test: {test}\n"));
            in_entry = false;
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// The top-level contracts: (stem, text), sorted.
fn contract_texts() -> Vec<(String, String)> {
    contract_files(&contracts())
        .into_iter()
        .map(|file| {
            let stem = file.file_stem().unwrap().to_string_lossy().into_owned();
            (stem, std::fs::read_to_string(&file).unwrap())
        })
        .collect()
}

fn contract_text(stem: &str) -> String {
    std::fs::read_to_string(contracts().join(format!("{stem}.yaml"))).unwrap()
}

const SAMPLE: &str = "transpiler-core-v1";
const SAMPLE_ID: &str = "F-CORE-001";
const GOOD_TEST: &str = "cargo test -p bashrs --lib falsify_ESC_001_metachar_injection";

// ---------------------------------------------------------------- FALS-001

#[test]
fn test_CE_006_every_falsification_entry_names_a_test_that_runs_in_ci() {
    let index = repo_index();
    let contracts = contract_texts();
    assert!(
        contracts.len() >= 19,
        "found only {} contracts",
        contracts.len()
    );
    let mut entries = 0;
    let mut problems = Vec::new();
    for (stem, text) in &contracts {
        let doc = parse_contract(text).unwrap();
        entries += falsification_entries(&doc).len();
        problems.extend(binding_problems(stem, text, &index));
    }
    assert!(entries >= 250, "only {entries} falsification entries read");
    assert!(
        problems.is_empty(),
        "{} of {entries} entries are not bound to a test that runs in a lib target:\n{}",
        problems.len(),
        problems.join("\n")
    );
}

// ---------------------------------------------------------------- FALS-004, FALS-005

/// A copy of `transpiler-core-v1` whose first entry holds `test`, with the unchanged
/// copy passing first: a planted case is only evidence when its control passes.
fn planted(test: &str) -> Vec<String> {
    let index = repo_index();
    let text = contract_text(SAMPLE);
    let control = with_test(&text, SAMPLE_ID, GOOD_TEST);
    assert_eq!(
        binding_problems(SAMPLE, &control, &index)
            .iter()
            .filter(|p| p.starts_with(&format!("{SAMPLE} {SAMPLE_ID}:")))
            .count(),
        0,
        "the control entry must pass before a plant proves anything"
    );
    let cut = with_test(&text, SAMPLE_ID, test);
    assert_ne!(cut, control, "the plant must change the contract");
    binding_problems(SAMPLE, &cut, &index)
        .into_iter()
        .filter(|p| p.starts_with(&format!("{SAMPLE} {SAMPLE_ID}:")))
        .collect()
}

#[test]
fn test_CE_006_gate_refuses_prose_in_test() {
    let found = planted("'Given input, verify: lint result contains SEC001 diagnostic'");
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("not `cargo test -p <package> --lib <test fn>`"));
}

#[test]
fn test_CE_006_gate_refuses_a_test_that_does_not_exist() {
    let found = planted("cargo test -p bashrs --lib falsify_no_such_test_anywhere");
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("no runnable test fn"), "{found:?}");
}

#[test]
fn test_CE_006_gate_refuses_a_test_no_lib_target_compiles() {
    // This test spawns the built binary, so it lives in an integration-only file.
    let found = planted("cargo test -p bashrs --lib falsify_PURIFY_005_posix_shebang_cli");
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("no runnable test fn"), "{found:?}");
}

#[test]
fn test_CE_006_gate_refuses_a_fragment_of_a_test_name() {
    let found = planted("cargo test -p bashrs --lib falsify_ESC_001");
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("fragment"), "{found:?}");
}

#[test]
fn test_CE_006_gate_refuses_another_package_and_another_target() {
    let other_package =
        planted("cargo test -p no-such-package --lib falsify_ESC_001_metachar_injection");
    assert!(
        other_package[0].contains("no lib test target"),
        "{other_package:?}"
    );
    let integration =
        planted("cargo test -p bashrs --test encoder falsify_ESC_001_metachar_injection");
    assert!(
        integration[0].contains("not `cargo test"),
        "{integration:?}"
    );
}

#[test]
fn test_CE_006_gate_refuses_ignored_ambiguous_and_commented_out_tests() {
    let one = "cargo test -p bashrs --lib alpha";
    let source = |tests: &[&str]| lib_tests(tests.iter().copied());
    let index = |tests: LibTests| Index::from([("bashrs".to_string(), tests)]);
    assert_eq!(
        binding_fault(one, &index(source(&["#[test]\nfn alpha() {}\n"]))),
        None
    );
    for (what, text) in [
        ("an #[ignore]d test", "#[test]\n#[ignore]\nfn alpha() {}\n"),
        (
            "a test that is commented out",
            "// #[test]\n// fn alpha() {}\n",
        ),
        ("a fn without #[test]", "fn alpha() {}\n"),
    ] {
        let fault = binding_fault(one, &index(source(&[text])));
        assert!(
            fault.is_some_and(|f| f.contains("no runnable test fn")),
            "{what}"
        );
    }
    let twice = source(&["#[test]\nfn alpha() {}\n", "#[test]\nfn alpha() {}\n"]);
    assert!(binding_fault(one, &index(twice)).is_some_and(|f| f.contains("selects 2")));
    let longer = source(&["#[test]\nfn alpha() {}\n#[test]\nfn alpha_beta() {}\n"]);
    assert!(binding_fault(one, &index(longer)).is_some_and(|f| f.contains("selects 2")));
}

#[test]
fn test_CE_006_pending_exemption_is_exactly_the_listed_entries() {
    let mut marked_pending = 0;
    for (_, text) in contract_texts() {
        let doc = parse_contract(&text).unwrap();
        for entry in falsification_entries(&doc) {
            marked_pending += usize::from(entry["status"].as_str() == Some("pending"));
        }
    }
    assert_eq!(
        marked_pending,
        PENDING.len(),
        "an entry marked `status: pending` is missing from PENDING, or the reverse"
    );
    for (stem, id) in PENDING {
        let doc = parse_contract(&contract_text(stem)).unwrap();
        let entry = falsification_entries(&doc)
            .into_iter()
            .find(|e| e["id"].as_str() == Some(id))
            .unwrap_or_else(|| panic!("{stem} has no entry {id}"));
        assert_eq!(pending_fault(entry), None, "{stem} {id}");
    }
}

#[test]
fn test_CE_006_gate_refuses_a_pending_mark_that_is_not_on_the_list_or_not_well_formed() {
    let index = repo_index();
    // An unlisted entry cannot excuse itself by saying it is pending.
    let prose = with_test(&contract_text(SAMPLE), SAMPLE_ID, "'prose'");
    let marked = prose.replacen(
        "  test: 'prose'\n",
        "  test: 'prose'\n  status: pending\n  ticket: GH-1\n",
        1,
    );
    assert_ne!(marked, prose);
    let found: Vec<_> = binding_problems(SAMPLE, &marked, &index)
        .into_iter()
        .filter(|p| p.starts_with(&format!("{SAMPLE} {SAMPLE_ID}:")))
        .collect();
    assert_eq!(found.len(), 1, "{found:?}");
    // A listed entry that lost its status, or its ticket, is refused.
    let text = contract_text("lint-triage-v1");
    assert!(binding_problems("lint-triage-v1", &text, &index).is_empty());
    for (what, cut) in [
        ("status", "  status: pending\n"),
        ("ticket", "  ticket: GH-1225\n"),
    ] {
        let broken = text.replacen(cut, "", 1);
        assert_ne!(broken, text, "the {what} line must exist to be removed");
        let found = binding_problems("lint-triage-v1", &broken, &index);
        assert_eq!(found.len(), 1, "{what}: {found:?}");
        assert!(found[0].contains("pending list"), "{found:?}");
    }
}

// ---------------------------------------------------------------- FALS-006

#[test]
fn test_CE_006_every_proof_obligation_is_cited_by_a_falsification_entry() {
    let mut problems = Vec::new();
    let mut with_obligations = 0;
    for (stem, text) in contract_texts() {
        let doc = parse_contract(&text).unwrap();
        with_obligations += usize::from(
            doc["proof_obligations"]
                .as_array()
                .is_some_and(|o| !o.is_empty()),
        );
        problems.extend(obligation_problems(&stem, &text));
    }
    assert!(
        with_obligations >= 18,
        "only {with_obligations} contracts carry obligations"
    );
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn test_CE_006_gate_refuses_an_uncited_or_unknown_obligation() {
    let text = contract_text(SAMPLE);
    assert_eq!(
        obligation_problems(SAMPLE, &text),
        Vec::<String>::new(),
        "control"
    );
    let doc = parse_contract(&text).unwrap();
    let cited = cited_ids(falsification_entries(&doc)[0]);
    assert_eq!(cited.len(), 1, "the first entry must cite one obligation");

    let uncited: String = text
        .lines()
        .filter(|line| !line.trim_start().starts_with("obligation:"))
        .map(|line| format!("{line}\n"))
        .collect();
    assert!(obligation_problems(SAMPLE, &uncited)
        .iter()
        .any(|p| p.contains("is cited by no falsification entry")));

    let unknown = text.replacen(
        &format!("obligation: {}", cited[0]),
        "obligation: NO-SUCH-OBLIGATION",
        1,
    );
    assert_ne!(unknown, text);
    assert!(obligation_problems(SAMPLE, &unknown)
        .iter()
        .any(|p| p.contains("NO-SUCH-OBLIGATION, which is no obligation")));

    let unnamed = text.replacen("  id: ", "  ident: ", 1);
    assert_ne!(unnamed, text);
    assert!(obligation_problems(SAMPLE, &unnamed)
        .iter()
        .any(|p| p.contains("has no id")));
}

// ------------------------------------------------------------------ #1254
// `pv validate` is what dogfood gate G runs on each file under `contracts/`.
// It was red on main for the binding registry while every CI check was green.

/// `text` without the lines that start with `prefix`.
fn without_lines(text: &str, prefix: &str) -> String {
    text.lines()
        .filter(|line| !line.starts_with(prefix))
        .map(|line| format!("{line}\n"))
        .collect()
}

#[test]
fn test_BIND_001_every_committed_contract_file_validates() {
    let mut files = contract_files(&contracts());
    files.push(contracts().join("binding.yaml"));
    assert!(files.len() >= 20, "{} files", files.len());
    let red: Vec<&PathBuf> = files
        .iter()
        .filter(|file| pv(&[p("validate"), file.as_path()]) != 0)
        .collect();
    assert_eq!(red, Vec::<&PathBuf>::new());
}

#[test]
fn test_BIND_001_registry_without_a_module_path_or_notes_does_not_validate() {
    let tmp = tempfile::tempdir().unwrap();
    let file = copy_contracts(tmp.path()).join("binding.yaml");
    let text = std::fs::read_to_string(&file).unwrap();
    assert_eq!(
        pv(&[p("validate"), &file]),
        0,
        "the unchanged copy must pass, or the planted failure proves nothing"
    );
    for key in ["  module_path: ", "  notes: "] {
        let cut = without_lines(&text, key);
        assert_ne!(cut, text, "the registry must have `{key}` lines to lose");
        std::fs::write(&file, cut).unwrap();
        assert_ne!(pv(&[p("validate"), &file]), 0, "without `{key}`");
    }
}

#[test]
fn test_BIND_001_registry_with_one_entry_missing_its_module_path_does_not_validate() {
    let tmp = tempfile::tempdir().unwrap();
    let file = copy_contracts(tmp.path()).join("binding.yaml");
    let text = std::fs::read_to_string(&file).unwrap();
    let first = text
        .lines()
        .find(|line| line.starts_with("  module_path: "))
        .expect("the registry has a module_path line");
    let cut = text.replacen(&format!("{first}\n"), "", 1);
    assert_eq!(cut.lines().count() + 1, text.lines().count());
    std::fs::write(&file, cut).unwrap();
    assert_ne!(pv(&[p("validate"), &file]), 0);
}
