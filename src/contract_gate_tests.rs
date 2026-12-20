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
    ]);
    assert_eq!(code, 0, "`pv lint contracts` must pass");
}

#[test]
fn test_CE_005_gate_lint_fails_without_the_source_it_refers_to() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = copy_contracts(tmp.path());
    let code = pv(&[p("lint"), &dir, p("--no-cache")]);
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
