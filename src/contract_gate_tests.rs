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

/// The lines of `text` with comment and blank lines dropped and an attribute that
/// runs over several lines joined into one. Indentation is kept.
fn logical_lines(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut open: Option<String> = None;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        let joined = match open.take() {
            Some(head) => format!("{head} {line}"),
            None => raw.trim_end().to_string(),
        };
        let opened = joined.matches(['[', '(']).count();
        let closed = joined.matches([']', ')']).count();
        if joined.trim_start().starts_with('#') && opened > closed {
            open = Some(joined);
        } else {
            out.push(joined);
        }
    }
    out.extend(open);
    out
}

/// Names of the functions in `text` that carry `#[test]` and are not `#[ignore]`d.
/// Line based, like `pv`'s own scan; comment lines are skipped.
fn runnable_tests(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut attrs: Vec<String> = Vec::new();
    for line in logical_lines(text) {
        let line = line.trim_start();
        if line.starts_with("#[") {
            attrs.push(line.to_string());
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

/// The lines of the `[features]` table of a manifest, comments dropped.
fn feature_lines(manifest: &str) -> Vec<&str> {
    manifest
        .lines()
        .map(str::trim)
        .skip_while(|line| *line != "[features]")
        .skip(1)
        .take_while(|line| !line.starts_with('['))
        .filter(|line| !line.starts_with('#'))
        .collect()
}

/// Feature name -> the names its list holds. A list may run over several lines.
fn feature_table(manifest: &str) -> BTreeMap<String, Vec<String>> {
    let mut table: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut key = String::new();
    for line in feature_lines(manifest) {
        let (name, values) = match line.split_once('=') {
            Some((name, rest)) if !name.contains('"') => (name.trim(), rest),
            _ => (key.as_str(), line),
        };
        let quoted = values.split('"').skip(1).step_by(2).map(str::to_string);
        table.entry(name.to_string()).or_default().extend(quoted);
        key = name.to_string();
    }
    table
}

/// The features a default build of the package with manifest text `manifest` turns
/// on: `default` and everything it reaches inside `[features]`.
fn enabled_features(manifest: &str) -> Vec<String> {
    let table = feature_table(manifest);
    let mut enabled = vec!["default".to_string()];
    let mut next = 0;
    while next < enabled.len() {
        let reached = table.get(&enabled[next]).cloned().unwrap_or_default();
        let fresh: Vec<String> = reached
            .into_iter()
            .filter(|r| !enabled.contains(r))
            .collect();
        enabled.extend(fresh);
        next += 1;
    }
    enabled
}

/// `list` split at its top-level commas.
fn top_level(list: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let (mut depth, mut start, mut quoted) = (0usize, 0usize, false);
    for (at, c) in list.char_indices() {
        match c {
            '"' => quoted = !quoted,
            '(' if !quoted => depth += 1,
            ')' if !quoted => depth = depth.saturating_sub(1),
            ',' if !quoted && depth == 0 => {
                parts.push(&list[start..at]);
                start = at + 1;
            }
            _ => {}
        }
    }
    parts.push(&list[start..]);
    parts
        .into_iter()
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect()
}

/// `all(...)` (`stop` false) or `any(...)` (`stop` true) over its members: `stop`
/// when a member has that value, unknown when one is unknown, else the opposite.
fn cfg_fold(list: &str, enabled: &[String], stop: bool) -> Option<bool> {
    let values: Vec<Option<bool>> = top_level(list)
        .into_iter()
        .map(|member| cfg_value(member, enabled))
        .collect();
    if values.contains(&Some(stop)) {
        return Some(stop);
    }
    (!values.contains(&None)).then_some(!stop)
}

/// The value of a `cfg` predicate in a default host `cargo test --lib`, or `None`
/// when this reader does not know it. Known: `test`, `feature = "..."`, the wasm
/// target, and `all`, `any`, `not` over those.
fn cfg_value(pred: &str, enabled: &[String]) -> Option<bool> {
    let pred = pred.trim();
    let inner = |op: &str| pred.strip_prefix(op)?.strip_prefix('(')?.strip_suffix(')');
    if let Some(list) = inner("all") {
        return cfg_fold(list, enabled, false);
    }
    if let Some(list) = inner("any") {
        return cfg_fold(list, enabled, true);
    }
    if let Some(one) = inner("not") {
        return cfg_value(one, enabled).map(|value| !value);
    }
    match pred {
        "test" => Some(true),
        "target_arch = \"wasm32\"" => Some(false),
        _ => {
            let name = pred.strip_prefix("feature = \"")?.strip_suffix('"')?;
            Some(enabled.iter().any(|e| e == name))
        }
    }
}

/// Whether an attribute lets its item into a default host test build. An attribute
/// with no `cfg` does. A `#[cfg(...)]` does only when its predicate is known to be
/// true; a `cfg_attr` that sets a `path` is not read. What is not read is "off".
fn attribute_is_on(attr: &str, enabled: &[String]) -> bool {
    if !attr.contains("cfg") {
        return true;
    }
    let body = attr.trim().trim_start_matches(['#', '!']);
    let Some(body) = body.strip_prefix('[').and_then(|b| b.strip_suffix(']')) else {
        return false;
    };
    match body.strip_prefix("cfg(").and_then(|p| p.strip_suffix(')')) {
        Some(pred) => cfg_value(pred, enabled) == Some(true),
        None => body.starts_with("cfg_attr") && !body.contains("path"),
    }
}

/// Opening minus closing braces on `line`.
fn brace_depth(line: &str) -> i64 {
    line.matches('{').count() as i64 - line.matches('}').count() as i64
}

/// Whether `line` is an outer attribute.
fn is_attr(line: &str) -> bool {
    line.trim_start().starts_with("#[")
}

/// What `live_lines` has kept so far, whether the attributes waiting for their item
/// are off, and how deep it is inside a block it is dropping.
#[derive(Default)]
struct Live {
    out: Vec<String>,
    attrs_off: bool,
    skipped: i64,
}

impl Live {
    /// Take the first line of an item: keep it, or drop it with its attributes and
    /// start dropping the block it opens.
    fn item(&mut self, line: String) {
        if !self.attrs_off {
            self.out.push(line);
            return;
        }
        while self.out.last().is_some_and(|kept| is_attr(kept)) {
            self.out.pop();
        }
        self.skipped = brace_depth(&line).max(0);
        self.attrs_off = false;
    }
}

/// The logical lines of `text` that a default host test build compiles, or `None`
/// when an inner attribute gates the whole file off. An item whose attributes are
/// off is dropped with its attributes and, when it opens a `{ }` block, the block.
fn live_lines(text: &str, enabled: &[String]) -> Option<Vec<String>> {
    let mut live = Live::default();
    for line in logical_lines(text) {
        if live.skipped > 0 {
            live.skipped = (live.skipped + brace_depth(&line)).max(0);
        } else if line.trim_start().starts_with("#![") {
            if !attribute_is_on(&line, enabled) {
                return None;
            }
        } else if is_attr(&line) {
            live.attrs_off |= !attribute_is_on(&line, enabled);
            live.out.push(line);
        } else {
            live.item(line);
        }
    }
    Some(live.out)
}

/// The module `line` declares in another file (`mod name;`), if it declares one.
fn mod_declared(line: &str) -> Option<&str> {
    let mut rest = line;
    for prefix in ["pub(crate) ", "pub(super) ", "pub "] {
        rest = rest.strip_prefix(prefix).unwrap_or(rest);
    }
    let name = rest.strip_prefix("mod ")?.strip_suffix(';')?.trim();
    (!name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_')).then_some(name)
}

/// A source file of the lib target and the directory its `mod name;` lines look in.
type Unit = (PathBuf, PathBuf);

/// How the walk reads a file: its text, or `None` when there is no such file.
type Read<'a> = &'a dyn Fn(&Path) -> Option<String>;

/// A file of the working tree.
fn disk(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

/// `path` with `.` and `..` resolved by name, without touching the file system.
fn normal(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

/// The directory the child modules of the module in `file` live in.
fn mod_dir(file: &Path) -> PathBuf {
    let parent = file.parent().unwrap_or(Path::new(""));
    let stem = file.file_stem().unwrap_or_default().to_string_lossy();
    if ["lib", "main", "mod"].contains(&stem.as_ref()) {
        parent.to_path_buf()
    } else {
        parent.join(stem.as_ref())
    }
}

/// The file a top-level `mod name;` of `unit` names, given the attributes on it. A
/// file named by `#[path]` owns its directory, as `mod.rs` does.
fn mod_unit(unit: &Unit, name: &str, attrs: &[String], read: Read<'_>) -> Option<Unit> {
    let (file, dir) = unit;
    let given = attrs
        .iter()
        .filter_map(|a| a.strip_prefix("#[path = \""))
        .find_map(|rest| rest.split('"').next());
    if let Some(rel) = given {
        let target = normal(&file.parent()?.join(rel));
        let owns = target.parent()?.to_path_buf();
        return Some((target, owns));
    }
    [
        dir.join(format!("{name}.rs")),
        dir.join(name).join("mod.rs"),
    ]
    .into_iter()
    .find(|candidate| read(candidate).is_some())
    .map(|found| (found.clone(), mod_dir(&found)))
}

/// The file `line` splices in with `include!("...")`, if it does.
fn included(file: &Path, line: &str) -> Option<PathBuf> {
    let rel = line.strip_prefix("include!(\"")?.split('"').next()?;
    Some(normal(&file.parent()?.join(rel)))
}

/// The files the `mod name;` and `include!` lines among the live `lines` of `unit`
/// bring in. An included file keeps the module directory of its includer. A
/// `mod name;` that is indented sits inside an inline `mod { }` block, whose
/// directory this reader does not work out, so it is not followed.
fn units_of(unit: &Unit, lines: &[String], read: Read<'_>) -> Vec<Unit> {
    let mut found = Vec::new();
    let mut attrs: Vec<String> = Vec::new();
    for line in lines {
        let code = line.trim_start();
        if code.starts_with("#[") {
            attrs.push(code.to_string());
            continue;
        }
        if let (true, Some(name)) = (code.len() == line.len(), mod_declared(code)) {
            found.extend(mod_unit(unit, name, &attrs, read));
        }
        found.extend(included(&unit.0, code).map(|file| (file, unit.1.clone())));
        attrs.clear();
    }
    found
}

/// The live source of every file in the `--lib` test target of the package at
/// `root`: `src/lib.rs` and every file a chain of `mod name;` or `include!` lines
/// reaches from it in a default host build. A file nothing reaches, or code behind
/// a `cfg` not known to be on, is not part of the target, so a test there cannot
/// be bound.
fn lib_sources(root: &Path, read: Read<'_>) -> Vec<String> {
    let manifest = read(&root.join("Cargo.toml")).unwrap_or_default();
    let enabled = enabled_features(&manifest);
    let lib = normal(&root.join("src/lib.rs"));
    let mut seen: Vec<PathBuf> = Vec::new();
    let mut sources = Vec::new();
    let mut queue: Vec<Unit> = vec![(lib.clone(), mod_dir(&lib))];
    while let Some(unit) = queue.pop() {
        if seen.contains(&unit.0) {
            continue;
        }
        seen.push(unit.0.clone());
        let live = read(&unit.0).and_then(|text| live_lines(&text, &enabled));
        if let Some(lines) = live {
            queue.extend(units_of(&unit, &lines, read));
            sources.push(lines.join("\n"));
        }
    }
    sources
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
        let sources = lib_sources(&repo().join(dir), &disk);
        index.insert(
            package.to_string(),
            lib_tests(sources.iter().map(String::as_str)),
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

// ---------------------------------------------------------------- FALS-004 (review round 1 on PR #1263)

/// A package held in memory (no file is written). `src/lib.rs` reaches `a.rs`, a
/// module behind a default feature, one named by `#[path]` and an inline test
/// module. It also holds every way this gate knows a test can be left out of a
/// default `cargo test --lib`: a feature that is off, a `cfg` the reader does not
/// know, an attribute over several lines, a negated group, an inner attribute, a
/// gated inline module, a gated test function, and files no `mod` reaches.
fn planted_package() -> Index {
    let test = |name: &str| format!("#[test]\nfn {name}() {{}}\n");
    let lib = [
        "mod a;",
        "#[cfg(feature = \"on\")]",
        "mod on;",
        "#[cfg(feature = \"off\")]",
        "mod gated;",
        "mod whole;",
        "#[cfg(kani)]",
        "mod proofs;",
        "#[cfg(all(",
        "    feature = \"off\"",
        "))]",
        "mod multi;",
        "#[cfg(not(all(feature = \"on\")))]",
        "mod negated;",
        "#[cfg(test)]",
        "#[path = \"../extra/pulled.rs\"]",
        "mod pulled;",
        "#[cfg(feature = \"off\")]",
        "mod inline_off {",
        "    #[test]",
        "    fn falsify_in_inline_off() {}",
        "}",
        "#[cfg(test)]",
        "mod inline_on {",
        "    #[test]",
        "    fn falsify_in_inline_on() {}",
        "    mod nested;",
        "}",
        "#[cfg(feature = \"off\")]",
        "#[test]",
        "fn falsify_fn_off() {",
        "    assert!(true);",
        "}",
        "#[test]",
        "fn falsify_fn_on() {}",
    ]
    .join("\n");
    let files: BTreeMap<PathBuf, String> = [
        (
            "Cargo.toml",
            "[package]\nname = \"planted\"\n\n[features]\ndefault = [\"base\"]\nbase = [\n  \"on\",\n]\non = []\noff = []\n".to_string(),
        ),
        ("src/lib.rs", lib),
        (
            "src/a.rs",
            format!("mod deep;\ninclude!(\"a_more.rs\");\n{}", test("falsify_in_a")),
        ),
        (
            "src/a_more.rs",
            format!("mod spliced;\n{}", test("falsify_in_include")),
        ),
        ("src/a/spliced.rs", test("falsify_in_spliced")),
        ("src/a/deep.rs", test("falsify_in_deep")),
        ("src/on.rs", test("falsify_in_on")),
        ("src/gated.rs", test("falsify_in_gated")),
        (
            "src/whole.rs",
            format!("#![cfg(feature = \"off\")]\n{}", test("falsify_in_whole")),
        ),
        ("src/proofs.rs", test("falsify_in_proofs")),
        ("src/multi.rs", test("falsify_in_multi")),
        ("src/negated.rs", test("falsify_in_negated")),
        ("src/orphan.rs", test("falsify_in_orphan")),
        // rustc reads `mod nested;` of `inline_on` from `src/inline_on/nested.rs`.
        ("src/nested.rs", test("falsify_in_nested_wrong_dir")),
        (
            "extra/pulled.rs",
            format!("mod kid;\n{}", test("falsify_in_pulled")),
        ),
        ("extra/kid.rs", test("falsify_in_kid")),
        // rustc never reads this one: a `#[path]` file owns its own directory.
        ("extra/pulled/kid.rs", test("falsify_in_kid_wrong_dir")),
    ]
    .into_iter()
    .map(|(rel, text)| (Path::new("/planted").join(rel), text))
    .collect();
    let read = |path: &Path| files.get(path).cloned();
    let sources = lib_sources(Path::new("/planted"), &read);
    let mut index = Index::new();
    index.insert(
        "planted".to_string(),
        lib_tests(sources.iter().map(String::as_str)),
    );
    index
}

/// Why `name` cannot be bound in the planted package, if it cannot.
fn planted_fault(name: &str) -> Option<String> {
    binding_fault(
        &format!("cargo test -p planted --lib {name}"),
        &planted_package(),
    )
}

#[test]
fn test_CE_006_gate_refuses_a_test_in_a_file_no_mod_reaches() {
    // Controls: a file `mod` reaches, one a nested `mod` reaches, an included file
    // and a module it declares, one behind a default feature (through a multi-line
    // feature list), one pulled in with `#[path]` and the child that file declares.
    for reached in [
        "falsify_in_a",
        "falsify_in_deep",
        "falsify_in_include",
        "falsify_in_spliced",
        "falsify_in_on",
        "falsify_in_pulled",
        "falsify_in_kid",
    ] {
        assert_eq!(planted_fault(reached), None, "{reached}");
    }
    for unreached in [
        "falsify_in_orphan",
        "falsify_in_nested_wrong_dir",
        "falsify_in_kid_wrong_dir",
    ] {
        let fault = planted_fault(unreached).expect("the file is not in the lib target");
        assert!(
            fault.contains("no runnable test fn"),
            "{unreached}: {fault}"
        );
    }
}

#[test]
fn test_CE_006_gate_refuses_a_test_a_default_build_leaves_out() {
    for compiled in ["falsify_in_on", "falsify_in_inline_on", "falsify_fn_on"] {
        assert_eq!(planted_fault(compiled), None, "{compiled}");
    }
    for left_out in [
        "falsify_in_gated",
        "falsify_in_whole",
        "falsify_in_proofs",
        "falsify_in_multi",
        "falsify_in_negated",
        "falsify_in_inline_off",
        "falsify_fn_off",
    ] {
        let fault = planted_fault(left_out).expect("a default build does not compile this test");
        assert!(fault.contains("no runnable test fn"), "{left_out}: {fault}");
    }
}

#[test]
fn test_CE_006_attribute_reader_treats_what_it_cannot_read_as_off() {
    let enabled = vec!["default".to_string(), "on".to_string()];
    let on = |attr: &str| attribute_is_on(attr, &enabled);
    for attr in [
        "#[cfg(test)]",
        "#[allow(dead_code)]",
        "#[cfg(feature = \"on\")]",
        "#[cfg(any(feature = \"off\", feature = \"on\"))]",
        "#[cfg(not(target_arch = \"wasm32\"))]",
        "#[cfg(not(feature = \"off\"))]",
        "#[cfg(all(test, any(feature = \"on\", kani)))]",
        "#[cfg_attr(test, allow(unused))]",
    ] {
        assert!(on(attr), "{attr}");
    }
    for attr in [
        "#[cfg(feature = \"off\")]",
        "#[cfg(all(feature = \"on\", feature = \"off\"))]",
        "#[cfg(not(feature = \"on\"))]",
        "#[cfg(target_arch = \"wasm32\")]",
        "#[cfg(kani)]",
        "#[cfg(not(test))]",
        "#[cfg(not(unix))]",
        "#[cfg(windows)]",
        "#[cfg(target_os = \"linux\")]",
        "#[cfg(not(all(feature = \"on\")))]",
        "#[cfg(not(any(feature = \"on\")))]",
        "#[cfg(all(any(feature = \"on\", feature = \"off\"), feature = \"off\"))]",
        "#[cfg(any(all(feature = \"on\", feature = \"off\"), kani))]",
        "#[cfg(feature = \"on\")] // trailing text",
        "#[cfg_attr(test, path = \"other.rs\")]",
    ] {
        assert!(!on(attr), "{attr}");
    }
}
