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

use proc_macro2::{Delimiter, TokenTree};
use serde_json::Value;
use std::collections::BTreeMap;
use syn::punctuated::Punctuated;
use syn::{Attribute, Expr, Item, Lit, Meta, Token};

/// Cargo package name and its directory; the packages whose `--lib` target `ci / test` runs.
const PACKAGES: [(&str, &str); 3] = [
    ("bashrs", "rash"),
    ("bashrs-specs", "."),
    ("bashrs-oracle", "bashrs-oracle"),
];

/// The test functions of one `--lib` test target: name -> number of definitions.
type LibTests = BTreeMap<String, usize>;
/// The two readings of one lib test target. `sure` holds the tests a default host
/// build runs, provided the lib target compiles (the reader checks no type and
/// resolves no name). `wide` holds every test some build could
/// compile: each `cfg` taken as on, `#[ignore]` not honoured, any attribute whose
/// name holds `test` taken as a test. cargo's filter can select any test of `wide`.
#[derive(Default)]
struct Target {
    sure: LibTests,
    wide: LibTests,
    /// `include!` calls whose file is not a string literal, so not read.
    unread: usize,
}
/// Package name -> its lib test functions.
type Index = BTreeMap<String, Target>;

// The sources are read with `syn`, the parser rustc's own macros use, so comments,
// string literals, attributes and inline modules are what the compiler sees and
// not what a line of text looks like (review round 3 on PR #1263).

/// Feature name -> the names its list holds, read with a TOML parser, so quoted
/// keys, comments and lists over several lines are what cargo sees (review round
/// 4 on PR #1263). A manifest that is not TOML fails the gate.
fn feature_table(manifest: &str) -> BTreeMap<String, Vec<String>> {
    let doc: toml::Table = manifest.parse().expect("a package manifest is TOML");
    let listed = |value: &toml::Value| -> Vec<String> {
        let items = value.as_array().map(Vec::as_slice).unwrap_or_default();
        let names = items.iter().filter_map(toml::Value::as_str);
        names.map(str::to_string).collect()
    };
    let features = doc.get("features").and_then(toml::Value::as_table);
    let pairs = features.into_iter().flatten();
    pairs
        .map(|(name, value)| (name.clone(), listed(value)))
        .collect()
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

/// A comma-separated list of attribute arguments.
type MetaList = Punctuated<Meta, Token![,]>;

/// `any` (`decider` true) or `all` (`decider` false) over values of which some are
/// not known: one deciding value settles it, otherwise an unknown leaves it unknown.
fn decided(values: &[Option<bool>], decider: bool) -> Option<bool> {
    if values.contains(&Some(decider)) {
        Some(decider)
    } else if values.contains(&None) {
        None
    } else {
        Some(!decider)
    }
}

/// `name = "text"` read as (is the name `name`, text).
fn string_value(pair: &syn::MetaNameValue) -> Option<String> {
    match &pair.value {
        Expr::Lit(lit) => match &lit.lit {
            Lit::Str(text) => Some(text.value()),
            _ => None,
        },
        _ => None,
    }
}

/// The value of a `cfg` predicate in a default host `cargo test --lib`, or `None`
/// when this reader does not know it. Known: `test` is on, `target_arch = "wasm32"`
/// is off, `feature = "x"` is on exactly when a default build enables `x`, and
/// `all`, `any` and `not` over those. Nothing else is known (`kani`, `unix`,
/// `debug_assertions`, `target_os`, ...).
fn cfg_value(pred: &Meta, enabled: &[String]) -> Option<bool> {
    match pred {
        Meta::Path(path) => path.is_ident("test").then_some(true),
        Meta::NameValue(pair) => cfg_pair(pair, enabled),
        Meta::List(list) => cfg_list(list, enabled),
    }
}

/// `feature = "x"` and `target_arch = "wasm32"`; any other pair is not known.
fn cfg_pair(pair: &syn::MetaNameValue, enabled: &[String]) -> Option<bool> {
    let text = string_value(pair)?;
    if pair.path.is_ident("feature") {
        // A feature that `default` does not reach is off under `cargo test -p` and
        // may be on in the workspace build of `ci / test`, so its value is not known.
        return enabled.contains(&text).then_some(true);
    }
    (pair.path.is_ident("target_arch") && text == "wasm32").then_some(false)
}

/// `all(..)`, `any(..)` and `not(x)`; any other list is not known.
fn cfg_list(list: &syn::MetaList, enabled: &[String]) -> Option<bool> {
    let parts = list.parse_args_with(MetaList::parse_terminated).ok()?;
    let values: Vec<Option<bool>> = parts.iter().map(|p| cfg_value(p, enabled)).collect();
    if list.path.is_ident("all") {
        return decided(&values, false);
    }
    if list.path.is_ident("any") {
        return decided(&values, true);
    }
    match values.as_slice() {
        [one] if list.path.is_ident("not") => one.map(|v| !v),
        _ => None,
    }
}

/// Attribute names that decide whether an item is compiled, where it is read from,
/// or whether it runs as a test.
const DECIDING: [&str; 5] = ["cfg", "cfg_attr", "path", "test", "ignore"];

/// True when a `cfg_attr` leaves the item as it is: its predicate is known to be
/// off, or known to be on with no deciding attribute inside.
fn cfg_attr_is_inert(attr: &Attribute, enabled: &[String]) -> bool {
    let Ok(parts) = attr.parse_args_with(MetaList::parse_terminated) else {
        return false;
    };
    let mut parts = parts.iter();
    match parts.next().map(|pred| cfg_value(pred, enabled)) {
        Some(Some(false)) => true,
        Some(Some(true)) => parts.all(|m| !DECIDING.iter().any(|d| m.path().is_ident(d))),
        _ => false,
    }
}

/// What the attributes on an item that IS compiled say about it.
#[derive(Default)]
struct Marks {
    test: bool,
    ignored: bool,
    path: Option<String>,
    /// Files a `cfg_attr` may name with `path`; only the `wide` reading fills it.
    also: Vec<String>,
    /// A `path` whose value is not a string literal; only the `wide` reading sets it.
    unread: bool,
}

/// The marks of an item, or `None` when its attributes do not show that a default
/// host `cargo test --lib` compiles it.
fn marks(attrs: &[Attribute], enabled: &[String]) -> Option<Marks> {
    let mut marks = Marks::default();
    for attr in attrs {
        let name = attr.path();
        if name.is_ident("cfg") || name.is_ident("cfg_attr") {
            compiled(attr, enabled).then_some(())?;
        } else if name.is_ident("path") {
            marks.path = Some(path_value(attr)?);
        }
        marks.test |= name.is_ident("test");
        marks.ignored |= name.is_ident("ignore");
    }
    Some(marks)
}

/// The marks an item could have in some build: no `cfg` or `#[ignore]` is honoured,
/// and an attribute whose name holds `test` (`#[tokio::test]`, `#[rstest]`, a
/// `cfg_attr` that adds one) makes it a test.
fn wide_marks(attrs: &[Attribute]) -> Marks {
    let last = |path: &syn::Path| path.segments.last().map(|s| s.ident.to_string());
    let testy = |path: &syn::Path| last(path).is_some_and(|name| name.contains("test"));
    let mut marks = Marks::default();
    for attr in attrs {
        let mut added = Vec::new();
        cfg_attr_adds(&attr.meta, &mut added);
        marks.test |= testy(attr.path()) || added.iter().any(|m| testy(m.path()));
        if attr.path().is_ident("path") {
            marks.path = path_value(attr);
            marks.unread |= marks.path.is_none();
        }
        for meta in added {
            if !meta.path().is_ident("path") {
                continue;
            }
            let named = match &meta {
                Meta::NameValue(pair) => string_value(pair),
                _ => None,
            };
            marks.unread |= named.is_none();
            marks.also.extend(named);
        }
    }
    marks
}

/// Every attribute a `cfg_attr` may add, through any depth of nested `cfg_attr`.
fn cfg_attr_adds(meta: &Meta, out: &mut Vec<Meta>) {
    let Meta::List(list) = meta else { return };
    if !list.path.is_ident("cfg_attr") {
        return;
    }
    let inner = list.parse_args_with(MetaList::parse_terminated).ok();
    for added in inner.into_iter().flatten().skip(1) {
        cfg_attr_adds(&added, out);
        out.push(added);
    }
}

/// True when a `cfg` or `cfg_attr` attribute is known to leave the item compiled.
fn compiled(attr: &Attribute, enabled: &[String]) -> bool {
    if attr.path().is_ident("cfg_attr") {
        return cfg_attr_is_inert(attr, enabled);
    }
    let pred: Option<Meta> = attr.parse_args().ok();
    pred.and_then(|pred| cfg_value(&pred, enabled)) == Some(true)
}

/// The file `#[path = "file"]` names.
fn path_value(attr: &Attribute) -> Option<String> {
    match &attr.meta {
        Meta::NameValue(pair) => string_value(pair),
        _ => None,
    }
}

/// True when an item carrying only the attribute text `attr` is compiled.
fn attribute_is_on(attr: &str, enabled: &[String]) -> bool {
    let Ok(file) = syn::parse_file(&format!("{attr}\nfn f() {{}}\n")) else {
        return false;
    };
    match file.items.first() {
        Some(Item::Fn(f)) => marks(&f.attrs, enabled).is_some(),
        _ => false,
    }
}

/// The `#[test] fn name` definitions inside the tokens of a `proptest!` block. One
/// carrying `ignore`, `cfg` or `cfg_attr` is left out, unless the reading is `wide`.
fn macro_tests(tokens: proc_macro2::TokenStream, wide: bool) -> Vec<String> {
    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    let mut found = Vec::new();
    let mut attrs: Vec<String> = Vec::new();
    // `wide` only: some attribute of the fn names a word holding `test`.
    let mut testy = false;
    let mut at = 0;
    while at < trees.len() {
        if let (TokenTree::Punct(p), Some(TokenTree::Group(g))) = (&trees[at], trees.get(at + 1)) {
            if p.as_char() == '#' && g.delimiter() == Delimiter::Bracket {
                let first = g.stream().into_iter().next();
                testy |= wide && mentions_test(g.stream());
                attrs.push(first.map(|t| t.to_string()).unwrap_or_default());
                at += 2;
                continue;
            }
        }
        if let (TokenTree::Ident(word), Some(TokenTree::Ident(name))) =
            (&trees[at], trees.get(at + 1))
        {
            let plain = wide
                || !attrs
                    .iter()
                    .any(|a| DECIDING[..2].contains(&a.as_str()) || a == "ignore");
            if *word == "fn" && plain && (testy || attrs.iter().any(|a| a == "test")) {
                found.push(name.to_string());
            }
        }
        attrs.clear();
        testy = false;
        at += 1;
    }
    found
}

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

/// Where the items being read sit.
#[derive(Clone)]
struct Place {
    /// The file that holds them.
    file: PathBuf,
    /// The directory a `mod name;` among them is read from.
    dir: PathBuf,
    /// True inside an inline `mod name { }` block.
    inline: bool,
    /// The module path of the items, `a::b`, empty at the crate root.
    module: String,
}

impl Place {
    fn sibling(&self, rel: &str) -> PathBuf {
        normal(&self.file.parent().unwrap_or(Path::new("")).join(rel))
    }

    /// The path cargo prints for `name` here, and matches its filter against.
    fn path_of(&self, name: &str) -> String {
        match self.module.as_str() {
            "" => name.to_string(),
            module => format!("{module}::{name}"),
        }
    }
}

/// The two macros the walk reads, and the crates whose macro of that name is the
/// real one. A bare name is the real one unless the crate shadows it.
const MACROS: [(&str, &[&str]); 2] = [("include", &["std", "core"]), ("proptest", &["proptest"])];

/// Which of `MACROS` the path of a macro call names for certain: the bare name, or
/// `owner::name`. Any other path may be another macro, so it is not read.
fn known_macro(path: &syn::Path) -> Option<&'static str> {
    let segments: Vec<String> = path.segments.iter().map(|s| s.ident.to_string()).collect();
    MACROS.into_iter().find_map(|(name, owners)| {
        let known = match segments.as_slice() {
            [only] => only == name,
            [owner, last] => last == name && owners.contains(&owner.as_str()),
            _ => false,
        };
        known.then_some(name)
    })
}

/// The names of `MACROS` a `use` brings in from somewhere that does not own them:
/// `use x as proptest`, or `use other::proptest`. `first` is the first path segment.
fn use_shadows(tree: &syn::UseTree, first: Option<String>, found: &mut Vec<String>) {
    let owned = |name: &str| {
        let owners = MACROS.iter().find(|(n, _)| *n == name).map(|(_, o)| *o);
        owners.is_some_and(|o| first.as_deref().is_some_and(|f| o.contains(&f)))
    };
    let listed = |name: &str| MACROS.iter().any(|(n, _)| *n == name);
    match tree {
        syn::UseTree::Path(p) => {
            let first = first.clone().or_else(|| Some(p.ident.to_string()));
            use_shadows(&p.tree, first, found);
        }
        syn::UseTree::Group(g) => {
            for inner in &g.items {
                use_shadows(inner, first.clone(), found);
            }
        }
        syn::UseTree::Rename(r) if listed(&r.rename.to_string()) => {
            found.push(r.rename.to_string());
        }
        syn::UseTree::Name(n) if first.is_some() => {
            let name = n.ident.to_string();
            if listed(&name) && !owned(&name) {
                found.push(name);
            }
        }
        _ => {}
    }
}

/// The walk over one `--lib` test target.
struct Walk<'a> {
    read: Read<'a>,
    enabled: Vec<String>,
    /// The files being read now, outermost first.
    open: Vec<PathBuf>,
    /// True for the `wide` reading of `Target`.
    wide: bool,
    tests: LibTests,
    /// `include!` calls whose argument is not a string literal.
    unread: usize,
    /// Names of `MACROS` the crate defines or imports for itself.
    shadowed: Vec<String>,
    /// Names of `MACROS` this walk does not read.
    distrusted: Vec<String>,
}

/// True when a word of `tokens`, at any depth, holds `test` (`tokio::test`,
/// `cfg_attr(unix, test)`).
fn mentions_test(tokens: proc_macro2::TokenStream) -> bool {
    tokens.into_iter().any(|tree| match tree {
        TokenTree::Ident(word) => word.to_string().contains("test"),
        TokenTree::Group(group) => mentions_test(group.stream()),
        _ => false,
    })
}

/// True when rustc accepts a `#[test]` on this signature: no parameter, not
/// `async`, not `unsafe`, no generic parameter, and a return type that is written as
/// nothing, `()` or `Result<(), _>`. Any other return type is refused, also one
/// libtest would take (`ExitCode`, `!`, an alias of one of these). This reads the
/// syntax only: whether `Result` is the std one and its error is `Debug` is left to
/// the compiler.
fn can_be_a_test(sig: &syn::Signature) -> bool {
    let plain = sig.inputs.is_empty()
        && sig.asyncness.is_none()
        && matches!(sig.safety, syn::Safety::Default)
        && sig.generics.params.is_empty();
    plain && returns_unit(&sig.output)
}

/// True for no return type, `()`, and a path ending in `Result` whose first type
/// argument is `()`.
fn returns_unit(output: &syn::ReturnType) -> bool {
    let unit = |ty: &syn::Type| matches!(ty, syn::Type::Tuple(t) if t.elems.is_empty());
    let syn::ReturnType::Type(_, ty) = output else {
        return true;
    };
    let syn::Type::Path(named) = ty.as_ref() else {
        return unit(ty);
    };
    let Some(last) = named.path.segments.last().filter(|s| s.ident == "Result") else {
        return false;
    };
    let syn::PathArguments::AngleBracketed(args) = &last.arguments else {
        return false;
    };
    matches!(args.args.first(), Some(syn::GenericArgument::Type(first)) if unit(first))
}

impl Walk<'_> {
    fn count(&mut self, at: &Place, name: &str) {
        *self.tests.entry(at.path_of(name)).or_insert(0) += 1;
    }

    fn marks(&self, attrs: &[Attribute]) -> Option<Marks> {
        if self.wide {
            return Some(wide_marks(attrs));
        }
        marks(attrs, &self.enabled)
    }

    /// Read the file of `at`, at this module path. A file reached at two module
    /// paths holds two tests for cargo, so it is read each time; only a file that
    /// is already being read (a module naming itself) is skipped. A file that is
    /// missing, does not parse, or is switched off by an inner attribute adds nothing.
    fn file(&mut self, at: Place) {
        if self.open.contains(&at.file) {
            return;
        }
        let parsed = (self.read)(&at.file).and_then(|text| syn::parse_file(&text).ok());
        if let Some(parsed) = parsed {
            if self.marks(&parsed.attrs).is_some() {
                self.open.push(at.file.clone());
                self.items(&parsed.items, &at);
                self.open.pop();
            }
        }
    }

    fn items(&mut self, items: &[Item], at: &Place) {
        for item in items {
            match item {
                Item::Fn(f) => {
                    let runs = self.marks(&f.attrs).is_some_and(|m| m.test && !m.ignored);
                    if runs && (self.wide || can_be_a_test(&f.sig)) {
                        let listed = self.listed(&f.sig.ident.to_string());
                        self.count(at, &listed);
                    }
                }
                Item::Mod(m) => self.module(m, at),
                Item::Macro(m) => self.invocation(m, at),
                Item::Use(u) => use_shadows(&u.tree, None, &mut self.shadowed),
                _ => {}
            }
        }
    }

    /// An inline module is read in place, with its own directory. A `mod name;` is
    /// read from the file rustc reads: the one `#[path]` names (which then owns its
    /// directory, as `mod.rs` does), else `name.rs` or `name/mod.rs`. `#[path]` on
    /// or inside an inline module is not worked out, so that module is not read.
    /// The name libtest lists for a written identifier. A raw one loses its `r#`
    /// unless the word is a keyword (rustc 1.100.1, edition 2021, measured:
    /// `r#falsify_x` is listed as `falsify_x`, `r#loop` and `r#match` keep the
    /// prefix). Five words are a keyword in some editions only; the gate does not
    /// read the edition, so a package that writes one of them raw is refused.
    fn listed(&mut self, written: &str) -> String {
        let Some(word) = written.strip_prefix("r#") else {
            return written.to_string();
        };
        if ["async", "await", "dyn", "try", "gen"].contains(&word) {
            self.unread += 1;
        }
        if syn::parse_str::<syn::Ident>(word).is_ok() {
            word.to_string()
        } else {
            written.to_string()
        }
    }

    fn module(&mut self, m: &syn::ItemMod, at: &Place) {
        let Some(marks) = self.marks(&m.attrs) else {
            return;
        };
        let name = m.ident.to_string();
        let listed = self.listed(&name);
        let name = name.trim_start_matches("r#");
        let inside = at.dir.join(name);
        let module = at.path_of(&listed);
        if marks.unread {
            self.unread += 1;
        }
        // A `path` a `cfg_attr` may give is one more file this module can be.
        for rel in marks
            .also
            .iter()
            .filter(|_| m.content.is_none() && !at.inline)
        {
            let file = at.sibling(rel);
            let dir = file.parent().unwrap_or(Path::new("")).to_path_buf();
            self.file(Place {
                file,
                dir,
                inline: false,
                module: module.clone(),
            });
        }
        match (&m.content, marks.path) {
            (Some((_, items)), None) => {
                let place = Place {
                    dir: inside,
                    inline: true,
                    module,
                    ..at.clone()
                };
                self.items(items, &place);
            }
            (None, Some(rel)) if !at.inline => {
                let file = at.sibling(&rel);
                let dir = file.parent().unwrap_or(Path::new("")).to_path_buf();
                self.file(Place {
                    file,
                    dir,
                    inline: false,
                    module,
                });
            }
            (None, None) => {
                let found = [at.dir.join(format!("{name}.rs")), inside.join("mod.rs")]
                    .into_iter()
                    .find(|candidate| (self.read)(candidate).is_some());
                if let Some(file) = found {
                    self.file(Place {
                        file,
                        dir: inside,
                        inline: false,
                        module,
                    });
                }
            }
            _ => {}
        }
    }

    /// `include!("file")` splices that file's items in here, and a `mod name;` among
    /// them is read from the included file's own directory (measured with rustc
    /// 1.100.1). `proptest! { }` holds tests. No other macro is read, so a test only
    /// a macro writes is not found. A `macro_rules!` that defines one of the two
    /// names is noted, wherever it is and whether or not it is compiled; the crate
    /// is then read again without that name (see `lib_tests`).
    fn invocation(&mut self, m: &syn::ItemMacro, at: &Place) {
        if let Some(defined) = &m.ident {
            let defined = defined.to_string();
            if MACROS.iter().any(|(name, _)| *name == defined) {
                self.shadowed.push(defined);
            }
            return;
        }
        if self.marks(&m.attrs).is_none() {
            return;
        }
        let name = self.macro_read(&m.mac.path);
        match name {
            Some("include") => {
                let Ok(rel) = syn::parse2::<syn::LitStr>(m.mac.tokens.clone()) else {
                    self.unread += 1;
                    return;
                };
                let file = at.sibling(&rel.value());
                let dir = file.parent().unwrap_or(Path::new("")).to_path_buf();
                self.file(Place {
                    file,
                    dir,
                    inline: false,
                    module: at.module.clone(),
                });
            }
            Some("proptest") => {
                for test in macro_tests(m.mac.tokens.clone(), self.wide) {
                    let listed = self.listed(&test);
                    self.count(at, &listed);
                }
            }
            _ => {}
        }
    }
}

impl Walk<'_> {
    /// Which of `MACROS` a call is read as. The `wide` reading takes any path that
    /// ends in the name; the sure one takes only the real macro, and not a name the
    /// crate has made its own.
    fn macro_read(&self, path: &syn::Path) -> Option<&'static str> {
        if self.wide {
            let last = path.segments.last().map(|s| s.ident.to_string())?;
            return MACROS
                .into_iter()
                .map(|(name, _)| name)
                .find(|name| *name == last);
        }
        known_macro(path).filter(|n| !self.distrusted.iter().any(|d| d == n))
    }
}

/// One walk of the lib target. The sure reading does not read the macros named in
/// `distrusted`; `None` asks for the `wide` reading.
fn walk_lib<'a>(root: &Path, read: Read<'a>, distrusted: Option<Vec<String>>) -> Walk<'a> {
    let manifest = read(&root.join("Cargo.toml")).unwrap_or_default();
    let file = normal(&root.join("src/lib.rs"));
    let dir = file.parent().unwrap_or(Path::new("")).to_path_buf();
    let mut walk = Walk {
        read,
        enabled: enabled_features(&manifest),
        open: Vec::new(),
        wide: distrusted.is_none(),
        tests: LibTests::new(),
        unread: 0,
        shadowed: Vec::new(),
        distrusted: distrusted.unwrap_or_default(),
    };
    walk.file(Place {
        file,
        dir,
        inline: false,
        module: String::new(),
    });
    walk
}

/// The runnable tests of the `--lib` test target of the package at `root`: those in
/// `src/lib.rs` and in every file a chain of `mod` and `include!` items reaches
/// from it in a default host build. A file nothing reaches, or an item behind a
/// `cfg` not known to be on, is not part of the target, so a test there cannot be
/// bound.
///
/// The keys are full paths, `module::test`, as cargo prints them. If the crate
/// defines or imports its own `proptest` or `include`, a call by that name may not
/// be the real macro, so the crate is read again with that name left unread.
fn lib_tests(root: &Path, read: Read<'_>) -> Target {
    let all = walk_lib(root, read, None);
    let (wide, unread) = (all.tests, all.unread);
    let first = walk_lib(root, read, Some(Vec::new()));
    if first.shadowed.is_empty() {
        let sure = first.tests;
        return Target { sure, wide, unread };
    }
    let sure = walk_lib(root, read, Some(first.shadowed)).tests;
    Target { sure, wide, unread }
}

/// Both readings of a one-file package whose `src/lib.rs` is `text`.
fn text_target(text: &str) -> Target {
    let read = |path: &Path| (path == Path::new("/one/src/lib.rs")).then(|| text.to_string());
    lib_tests(Path::new("/one"), &read)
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
        index.insert(package.to_string(), lib_tests(&repo().join(dir), &disk));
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
    let Some(target) = index.get(package) else {
        return Some(format!("package {package:?} has no lib test target here"));
    };
    if target.unread > 0 {
        return Some(format!(
            "package {package:?} has {} `include!`, `#[path]` or edition-dependent raw name the gate cannot resolve",
            target.unread
        ));
    }
    // cargo matches the filter against the full path `module::test`, and selects
    // every test of that name some build compiles, so those are counted in `wide`.
    let total = |tests: &LibTests, keep: &dyn Fn(&str) -> bool| -> usize {
        let kept = tests.iter().filter(|(path, _)| keep(path));
        kept.map(|(_, defined)| *defined).sum()
    };
    let is_named = |path: &str| path.rsplit("::").next() == Some(filter);
    let named = total(&target.sure, &is_named);
    let written = total(&target.wide, &is_named);
    let selected = total(&target.wide, &|path| path.contains(filter));
    match (named, selected) {
        (0, 1..) if written == 0 => Some(format!(
            "{filter:?} is a fragment of a test name, not a test fn"
        )),
        (0, _) => Some(format!(
            "no runnable test fn named {filter:?} in the {package} lib target"
        )),
        (1, 1) => None,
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
const PENDING: [(&str, &str); 60] = [
    ("lint-triage-v1", "F-LT-011"),
    ("lint-triage-v1", "F-LT-012"),
    ("lint-triage-v1", "F-LT-013"),
    ("lint-triage-v1", "F-LT-014"),
    ("selfplay-bundle-v1", "F-SPB-001"),
    ("selfplay-bundle-v1", "F-SPB-002"),
    ("selfplay-bundle-v1", "F-SPB-003"),
    ("selfplay-bundle-v1", "F-SPB-004"),
    ("selfplay-bundle-v1", "F-SPB-005"),
    ("selfplay-bundle-v1", "F-SPB-006"),
    ("selfplay-bundle-v1", "F-SPB-007"),
    ("selfplay-bundle-v1", "F-SPB-008"),
    ("selfplay-bundle-v1", "F-SPB-009"),
    ("selfplay-bundle-v1", "F-SPB-010"),
    ("selfplay-codegen-v1", "F-SPC-001"),
    ("selfplay-codegen-v1", "F-SPC-002"),
    ("selfplay-codegen-v1", "F-SPC-003"),
    ("selfplay-codegen-v1", "F-SPC-004"),
    ("selfplay-codegen-v1", "F-SPC-005"),
    ("selfplay-codegen-v1", "F-SPC-006"),
    ("selfplay-oracle-v1", "F-SPO-001"),
    ("selfplay-oracle-v1", "F-SPO-002"),
    ("selfplay-oracle-v1", "F-SPO-003"),
    ("selfplay-oracle-v1", "F-SPO-004"),
    ("selfplay-oracle-v1", "F-SPO-005"),
    ("selfplay-oracle-v1", "F-SPO-006"),
    ("selfplay-oracle-v1", "F-SPO-007"),
    ("selfplay-policy-v1", "F-SPP-001"),
    ("selfplay-policy-v1", "F-SPP-002"),
    ("selfplay-policy-v1", "F-SPP-003"),
    ("selfplay-policy-v1", "F-SPP-004"),
    ("selfplay-policy-v1", "F-SPP-005"),
    ("selfplay-protocol-v1", "F-SPT-001"),
    ("selfplay-protocol-v1", "F-SPT-002"),
    ("selfplay-protocol-v1", "F-SPT-003"),
    ("selfplay-protocol-v1", "F-SPT-004"),
    ("selfplay-protocol-v1", "F-SPT-005"),
    ("selfplay-protocol-v1", "F-SPT-006"),
    ("selfplay-protocol-v1", "F-SPT-007"),
    ("selfplay-protocol-v1", "F-SPT-008"),
    ("selfplay-protocol-v1", "F-SPT-009"),
    ("selfplay-protocol-v1", "F-SPT-010"),
    ("selfplay-protocol-v1", "F-SPT-011"),
    ("selfplay-protocol-v1", "F-SPT-012"),
    ("selfplay-reward-v1", "F-SPR-001"),
    ("selfplay-reward-v1", "F-SPR-002"),
    ("selfplay-reward-v1", "F-SPR-003"),
    ("selfplay-reward-v1", "F-SPR-004"),
    ("selfplay-reward-v1", "F-SPR-005"),
    ("selfplay-reward-v1", "F-SPR-006"),
    ("selfplay-reward-v1", "F-SPR-007"),
    ("selfplay-reward-v1", "F-SPR-008"),
    ("selfplay-reward-v1", "F-SPR-009"),
    ("selfplay-reward-v1", "F-SPR-010"),
    ("selfplay-reward-v1", "F-SPR-011"),
    ("selfplay-sandbox-v1", "F-SPS-001"),
    ("selfplay-sandbox-v1", "F-SPS-002"),
    ("selfplay-sandbox-v1", "F-SPS-003"),
    ("selfplay-sandbox-v1", "F-SPS-004"),
    ("selfplay-sandbox-v1", "F-SPS-005"),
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
    let source = |tests: &[&str]| text_target(&tests.concat());
    let index = |tests: Target| Index::from([("bashrs".to_string(), tests)]);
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
    let twice = source(&[
        "#[test]\nfn alpha() {}\n",
        "mod m {\n#[test]\nfn alpha() {}\n}\n",
    ]);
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
        // Review round 3: text that only looks like a test.
        "/*",
        "#[test]",
        "fn falsify_in_block_comment() {}",
        "*/",
        "const TEXT: &str = r#\"",
        "#[test]",
        "fn falsify_in_string() {}",
        "\"#;",
        "#[test] fn falsify_same_line() {}",
        "fn falsify_plain_after() {}",
        "mod flat {",
        "mod flatkid;",
        "}",
        "mod pathbox {",
        "    #[path = \"boxed_file.rs\"]",
        "    mod boxed;",
        "}",
        "#[cfg(feature = \"off\")] mod oneline {",
        "    fn helper() {}",
        "    #[test]",
        "    fn falsify_single_line_off() {}",
        "}",
        "#[cfg(test)]",
        "#[path=\"../extra/tight.rs\"]",
        "mod tight;",
        "#[cfg_attr(test, cfg(feature = \"off\"))]",
        "#[test]",
        "fn falsify_cfg_attr_off() {}",
        "#[test]",
        "#[ignore]",
        "fn falsify_ignored() {}",
        "proptest! {",
        "    #[test]",
        "    fn prop_planted(x in 0..3u8) {}",
        "    #[test]",
        "    #[ignore]",
        "    fn prop_skipped_planted(x in 0..3u8) {}",
        "}",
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
        ("src/spliced.rs", test("falsify_in_spliced")),
        // rustc reads a `mod` of an included file from that file's directory.
        ("src/a/spliced.rs", test("falsify_in_spliced_wrong_dir")),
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
        ("src/inline_on/nested.rs", test("falsify_in_nested")),
        ("src/flat/flatkid.rs", test("falsify_in_flatkid")),
        // rustc reads `mod flatkid;` of the inline `flat` from `src/flat/`.
        ("src/flatkid.rs", test("falsify_in_flatkid_wrong_dir")),
        // `#[path]` inside an inline module is not worked out: neither is read.
        ("src/boxed_file.rs", test("falsify_in_boxed_beside")),
        ("src/pathbox/boxed_file.rs", test("falsify_in_boxed_inside")),
        ("extra/tight.rs", test("falsify_in_tight")),
        // `#[path=...]` without spaces still names `extra/tight.rs`.
        ("src/tight.rs", test("falsify_in_tight_wrong_file")),
    ]
    .into_iter()
    .map(|(rel, text)| (Path::new("/planted").join(rel), text))
    .collect();
    let read = |path: &Path| files.get(path).cloned();
    let mut index = Index::new();
    index.insert(
        "planted".to_string(),
        lib_tests(Path::new("/planted"), &read),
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
        "falsify_in_nested",
        "falsify_in_flatkid",
        "falsify_in_tight",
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
        "falsify_in_flatkid_wrong_dir",
        "falsify_in_tight_wrong_file",
        "falsify_in_spliced_wrong_dir",
        "falsify_in_boxed_beside",
        "falsify_in_boxed_inside",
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
    for compiled in [
        "falsify_in_on",
        "falsify_in_inline_on",
        "falsify_fn_on",
        "falsify_same_line",
        "prop_planted",
    ] {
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
        "falsify_in_block_comment",
        "falsify_in_string",
        "falsify_plain_after",
        "falsify_single_line_off",
        "falsify_cfg_attr_off",
        "falsify_ignored",
        "prop_skipped_planted",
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
        "#[cfg(all(test, any(feature = \"on\", kani)))]",
        "#[cfg_attr(test, allow(unused))]",
        // A comment is not part of the attribute.
        "#[cfg(feature = \"on\")] // trailing text",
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
        "#[cfg_attr(test, path = \"other.rs\")]",
        "#[cfg_attr(test, cfg(feature = \"off\"))]",
        "#[cfg_attr(test, cfg(feature = \"on\"))]",
        "#[cfg_attr(kani, allow(unused))]",
        "#[cfg(feature = \"on\", )]",
        "#[cfg(feature = \"on\"",
    ] {
        assert!(!on(attr), "{attr}");
    }
}

// Review round 4 on PR #1263 (lane 2 at c45b41a): a macro that only shares the name
// of `proptest!` or `include!`, a quoted key in `[features]`, and a module whose
// name holds the filter.

/// Why `filter` cannot be bound in a one-file package whose `src/lib.rs` is `text`.
fn one_file_fault(filter: &str, text: &str) -> Option<String> {
    let index = Index::from([("bashrs".to_string(), text_target(text))]);
    binding_fault(&format!("cargo test -p bashrs --lib {filter}"), &index)
}

#[test]
fn test_CE_006_gate_refuses_a_macro_that_only_shares_the_name() {
    let block = "proptest! {\n#[test]\nfn prop_real(x in 0..3u8) {}\n}\n";
    for real in [
        block.to_string(),
        format!("use proptest::proptest;\n{block}"),
        format!("use proptest::prelude::*;\n{block}"),
        block.replace("proptest! {", "proptest::proptest! {"),
        block.replace("proptest! {", "::proptest::proptest! {"),
    ] {
        assert_eq!(one_file_fault("prop_real", &real), None, "{real}");
    }
    for other in [
        format!("macro_rules! proptest {{ ($($t:tt)*) => {{}} }}\n{block}"),
        format!("{block}mod later {{\nmacro_rules! proptest {{ ($($t:tt)*) => {{}} }}\n}}\n"),
        format!("use crate::noop as proptest;\n{block}"),
        format!("use crate::fake::proptest;\n{block}"),
        format!("use crate::fake::{{other, proptest}};\n{block}"),
        block.replace("proptest! {", "fake::proptest! {"),
        block.replace("proptest! {", "proptest::other::proptest! {"),
    ] {
        let fault = one_file_fault("prop_real", &other).expect("not the proptest macro");
        assert!(fault.contains("no runnable test fn"), "{other}: {fault}");
    }
}

#[test]
fn test_CE_006_gate_refuses_an_include_that_is_not_the_builtin() {
    let tests = |lib: &str| {
        let lib = lib.to_string();
        let read = move |path: &Path| match path.to_str() {
            Some("/p/src/lib.rs") => Some(lib.clone()),
            Some("/p/src/x.rs") => Some("#[test]\nfn falsify_in_x() {}\n".to_string()),
            _ => None,
        };
        let index = Index::from([("p".to_string(), lib_tests(Path::new("/p"), &read))]);
        binding_fault("cargo test -p p --lib falsify_in_x", &index)
    };
    for real in [
        "include!(\"x.rs\");\n",
        "std::include!(\"x.rs\");\n",
        "core::include!(\"x.rs\");\n",
    ] {
        assert_eq!(tests(real), None, "{real}");
    }
    for other in [
        "macro_rules! include { ($($t:tt)*) => {} }\ninclude!(\"x.rs\");\n",
        "use crate::noop as include;\ninclude!(\"x.rs\");\n",
        "use crate::fake::include;\ninclude!(\"x.rs\");\n",
        "fake::include!(\"x.rs\");\n",
    ] {
        let fault = tests(other).expect("not the builtin include");
        assert!(fault.contains("no runnable test fn"), "{other}: {fault}");
    }
}

#[test]
fn test_CE_006_feature_table_is_read_as_toml() {
    let has = |manifest: &str, name: &str| enabled_features(manifest).contains(&name.to_string());
    // A quoted key is its own feature: `off` belongs to `extra`, which nothing reaches.
    let apart = "[features]\ndefault = [\"base\"]\nbase = []\n\"extra\" = [\"off\"]\n";
    assert!(has(apart, "base"));
    assert!(!has(apart, "off"));
    assert!(!has(apart, "extra"));
    // Controls: quoted keys, a list over several lines, comments, a literal string.
    let reached = "[features]\n\"default\" = ['extra'] # why\n\"extra\" = [\n  \"on\", # why\n]\n";
    assert!(has(reached, "extra"));
    assert!(has(reached, "on"));
    // A `#` or `=` inside a string is text, and a later table ends the features.
    let tricky =
        "[features]\ndefault = [\"a#b\"]\n\"a#b\" = [\"x=y\"]\n[dependencies]\noff = \"1\"\n";
    assert!(has(tricky, "x=y"));
    assert!(!has(tricky, "off"));
    assert_eq!(enabled_features(""), vec!["default".to_string()]);
}

#[test]
fn test_CE_006_gate_counts_what_the_cargo_filter_selects_by_full_path() {
    // cargo's filter is a substring of the full path `module::test`.
    let module_hit = "#[test]\nfn alpha() {}\nmod alpha_helpers {\n#[test]\nfn other() {}\n}\n";
    let fault = one_file_fault("alpha", module_hit).expect("the filter also selects other");
    assert!(fault.contains("selects 2"), "{fault}");
    let module_only = "mod alpha {\n#[test]\nfn other() {}\n}\n";
    let fault = one_file_fault("alpha", module_only).expect("no test fn has this name");
    assert!(fault.contains("fragment of a test name"), "{fault}");
    // Controls: a module that does not hold the filter, and the test inside a module.
    let apart = "#[test]\nfn alpha() {}\nmod helpers {\n#[test]\nfn other() {}\n}\n";
    assert_eq!(one_file_fault("alpha", apart), None);
    let nested = "mod outer {\nmod inner {\n#[test]\nfn alpha() {}\n}\n}\n";
    assert_eq!(one_file_fault("alpha", nested), None);
}

// Review round 5 on PR #1263 (lane 2 at 8fbbc8b): a file reached at two module
// paths, a test the filter also selects but that is ignored or behind a `cfg` the
// reader does not know, and a feature another workspace member may switch on.

#[test]
fn test_CE_006_gate_counts_a_file_at_every_module_path_that_reaches_it() {
    let fault = |lib: &str| {
        let lib = lib.to_string();
        let read = move |path: &Path| match path.to_str() {
            Some("/p/src/lib.rs") => Some(lib.clone()),
            Some("/p/src/x.rs") => Some("#[test]\nfn falsify_in_x() {}\n".to_string()),
            _ => None,
        };
        let index = Index::from([("p".to_string(), lib_tests(Path::new("/p"), &read))]);
        binding_fault("cargo test -p p --lib falsify_in_x", &index)
    };
    assert_eq!(fault("#[path = \"x.rs\"]\nmod a;\n"), None);
    for twice in [
        "#[path = \"x.rs\"]\nmod a;\n#[path = \"x.rs\"]\nmod b;\n",
        "mod x;\n#[path = \"x.rs\"]\nmod b;\n",
        "mod a { include!(\"x.rs\"); }\nmod b { include!(\"x.rs\"); }\n",
    ] {
        let fault = fault(twice).expect("cargo runs the test at both paths");
        assert!(fault.contains("selects 2 tests"), "{twice}: {fault}");
    }
    // A file that names itself as its own module ends the walk; it is not read forever.
    assert_eq!(
        fault("#[path = \"lib.rs\"]\nmod again;\n#[path = \"x.rs\"]\nmod a;\n"),
        None
    );
}

#[test]
fn test_CE_006_gate_counts_tests_the_filter_selects_but_may_not_run() {
    let alone = "#[test]\nfn falsify_x() {}\n";
    assert_eq!(one_file_fault("falsify_x", alone), None);
    for twin in [
        "#[test]\n#[ignore]\nfn falsify_x_slow() {}\n",
        "#[cfg(unix)]\n#[test]\nfn falsify_x_unix() {}\n",
        "#[cfg(feature = \"off\")]\n#[test]\nfn falsify_x_off() {}\n",
        "#[cfg(unix)]\nmod falsify_x_more {\n    #[test]\n    fn other() {}\n}\n",
        "#[tokio::test]\nasync fn falsify_x_async() {}\n",
        "proptest! {\n    #[test]\n    #[ignore]\n    fn falsify_x_prop(a in 0..3u8) {}\n}\n",
    ] {
        let fault = one_file_fault("falsify_x", &format!("{alone}{twin}"));
        let fault = fault.expect("cargo's filter selects the second test as well");
        assert!(fault.contains("selects 2 tests"), "{twin}: {fault}");
    }
    // A test that only may run is still not a test the gate can bind.
    let fault = one_file_fault(
        "falsify_x_slow",
        "#[test]\n#[ignore]\nfn falsify_x_slow() {}\n",
    );
    assert!(fault.expect("ignored").contains("no runnable test fn"));
}

#[test]
fn test_CE_006_a_feature_that_is_not_on_by_default_is_not_known_off() {
    // `ci / test` builds the workspace, where another member can switch a feature
    // on; `cargo test -p` leaves it off. Only a feature reached from `default` has
    // one value in both builds.
    let enabled = vec!["default".to_string(), "on".to_string()];
    for attr in [
        "#[cfg(not(feature = \"off\"))]",
        "#[cfg_attr(feature = \"off\", cfg(kani))]",
        "#[cfg(any(not(feature = \"off\"), kani))]",
    ] {
        assert!(!attribute_is_on(attr, &enabled), "{attr}");
    }
    assert!(attribute_is_on(
        "#[cfg(any(feature = \"off\", feature = \"on\"))]",
        &enabled
    ));
    assert!(!attribute_is_on("#[cfg(feature = \"off\")]", &enabled));
}

// Review round 6 on PR #1263 (lane 2 at 23f71c6): a `#[path]` given through
// `cfg_attr`, an `include!` whose argument is not a string literal, a test
// attribute inside `proptest!` that is not the bare word `test`, and a `#[test]`
// fn rustc does not accept as a test.

#[test]
fn test_CE_006_wide_reading_follows_every_path_an_attribute_may_give() {
    let fault = |lib: &str| {
        let lib = format!("#[test]\nfn falsify_y() {{}}\n{lib}");
        let read = move |path: &Path| match path.to_str() {
            Some("/p/src/lib.rs") => Some(lib.clone()),
            Some("/p/src/y.rs") => Some("#[test]\nfn falsify_y() {}\n".to_string()),
            Some("/p/src/quiet.rs") => Some("fn helper() {}\n".to_string()),
            _ => None,
        };
        let index = Index::from([("p".to_string(), lib_tests(Path::new("/p"), &read))]);
        binding_fault("cargo test -p p --lib falsify_y", &index)
    };
    assert_eq!(fault(""), None);
    assert_eq!(
        fault("#[cfg_attr(unix, path = \"quiet.rs\")]\nmod m;\n"),
        None
    );
    for twice in [
        "#[cfg_attr(unix, path = \"y.rs\")]\nmod m;\n",
        "#[cfg_attr(unix, cfg_attr(test, path = \"y.rs\"))]\nmod m;\n",
        "#[cfg_attr(unix, path = \"quiet.rs\")]\n#[cfg_attr(windows, path = \"y.rs\")]\nmod m;\n",
    ] {
        let fault = fault(twice).expect("on unix cargo runs the test in y.rs as well");
        assert!(fault.contains("selects 2 tests"), "{twice}: {fault}");
    }
}

#[test]
fn test_CE_006_gate_refuses_a_package_with_an_include_it_cannot_resolve() {
    let alone = "#[test]\nfn falsify_x() {}\n";
    assert_eq!(one_file_fault("falsify_x", alone), None);
    let literal = format!("{alone}include!(\"absent.rs\");\n");
    assert_eq!(one_file_fault("falsify_x", &literal), None);
    for unread in [
        "include!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/src/x.rs\"));\n",
        "mod inner {\n    include!(concat!(\"x\", \".rs\"));\n}\n",
        "#[cfg(unix)]\ninclude!(env!(\"GENERATED\"));\n",
    ] {
        let fault = one_file_fault("falsify_x", &format!("{alone}{unread}"));
        let fault = fault.expect("the included file may hold a test the filter selects");
        assert!(fault.contains("cannot resolve"), "{unread}: {fault}");
    }
}

#[test]
fn test_CE_006_wide_reading_takes_any_test_attribute_inside_proptest() {
    let block =
        |more: &str| format!("proptest! {{\n#[test]\nfn prop_a(x in 0..3u8) {{}}\n{more}}}\n");
    assert_eq!(one_file_fault("prop_a", &block("")), None);
    assert_eq!(
        one_file_fault("prop_a", &block("fn prop_a_helper(x in 0..3u8) {}\n")),
        None
    );
    for twin in [
        "#[cfg_attr(unix, test)]\nfn prop_a_unix(x in 0..3u8) {}\n",
        "#[tokio::test]\nfn prop_a_async(x in 0..3u8) {}\n",
        "#[test]\n#[cfg(unix)]\nfn prop_a_gated(x in 0..3u8) {}\n",
    ] {
        let fault = one_file_fault("prop_a", &block(twin));
        let fault = fault.expect("cargo's filter selects the second test as well");
        assert!(fault.contains("selects 2 tests"), "{twin}: {fault}");
    }
}

#[test]
fn test_CE_006_gate_refuses_a_test_fn_rustc_does_not_accept() {
    assert_eq!(
        one_file_fault("falsify_x", "#[test]\nfn falsify_x() {}\n"),
        None
    );
    let with_result = "#[test]\nfn falsify_x() -> Result<(), String> { Ok(()) }\n";
    assert_eq!(one_file_fault("falsify_x", with_result), None);
    for refused in [
        "#[test]\nfn falsify_x(a: u8) {}\n",
        "#[test]\nasync fn falsify_x() {}\n",
        "#[test]\nfn falsify_x<T>() {}\n",
    ] {
        let fault = one_file_fault("falsify_x", refused).expect("rustc refuses this test fn");
        assert!(fault.contains("no runnable test fn"), "{refused}: {fault}");
    }
}

// Review round 7 on PR #1263 (lane 2 at ae0cad2): a `#[test]` fn whose return
// type libtest does not take, and a `#[path]` whose value is not a string literal.

#[test]
fn test_CE_006_gate_refuses_a_test_fn_with_a_return_type_libtest_refuses() {
    for taken in [
        "#[test]\nfn falsify_x() -> () {}\n",
        "#[test]\nfn falsify_x() -> Result<(), String> { Ok(()) }\n",
        "#[test]\nfn falsify_x() -> std::result::Result<(), Box<dyn std::error::Error>> { Ok(()) }\n",
    ] {
        assert_eq!(one_file_fault("falsify_x", taken), None, "{taken}");
    }
    for refused in [
        "#[test]\nfn falsify_x() -> u8 { 0 }\n",
        "#[test]\nfn falsify_x() -> Result<u8, String> { Ok(0) }\n",
        "#[test]\nfn falsify_x() -> Option<()> { None }\n",
        "#[test]\nfn falsify_x() -> (u8,) { (0,) }\n",
    ] {
        let fault = one_file_fault("falsify_x", refused).expect("libtest refuses this return type");
        assert!(fault.contains("no runnable test fn"), "{refused}: {fault}");
    }
}

#[test]
fn test_CE_006_gate_refuses_a_package_with_a_path_it_cannot_read() {
    let alone = "#[test]\nfn falsify_x() {}\n";
    let literal = format!("{alone}#[path = \"absent.rs\"]\nmod m;\n");
    assert_eq!(one_file_fault("falsify_x", &literal), None);
    for unread in [
        "#[path = concat!(\"y\", \".rs\")]\nmod m;\n",
        "#[cfg_attr(unix, path = concat!(\"y\", \".rs\"))]\nmod m;\n",
        "#[cfg_attr(unix, cfg_attr(feature = \"f\", path = env!(\"Y\")))]\nmod m;\n",
        "#[cfg(unix)]\n#[path(\"y.rs\")]\nmod m;\n",
        "#[path = concat!(\"y\", \".rs\")]\nmod m {}\n",
    ] {
        let fault = one_file_fault("falsify_x", &format!("{alone}{unread}"));
        let fault = fault.expect("the module file may hold a test the filter selects");
        assert!(fault.contains("cannot resolve"), "{unread}: {fault}");
    }
}

// Review round 8 on PR #1263 (lane 2 at 18abee2): an `unsafe fn` under `#[test]`,
// and three forms the gate takes that rustc does not.

#[test]
fn test_CE_006_gate_refuses_an_unsafe_test_fn() {
    // rustc 1.100.1 compiles both of these, and each ran as one passing test.
    for taken in [
        "#[test]\nextern \"C\" fn falsify_x() {}\n",
        "#[test]\nconst fn falsify_x() {}\n",
    ] {
        assert_eq!(one_file_fault("falsify_x", taken), None, "{taken}");
    }
    // rustc: "unsafe functions cannot be used for tests".
    for refused in [
        "#[test]\nunsafe fn falsify_x() {}\n",
        "#[test]\nunsafe extern \"C\" fn falsify_x() {}\n",
    ] {
        let fault = one_file_fault("falsify_x", refused).expect("rustc refuses an unsafe test fn");
        assert!(fault.contains("no runnable test fn"), "{refused}: {fault}");
    }
}

/// The gate reads syntax. It does not resolve names or check types, so it takes
/// these three sources, and rustc 1.100.1 refuses each one (measured with
/// `rustc --test`): `Opaque` is not `Debug`, the local `Result` is not
/// `Termination`, and no `proptest` macro is in scope. Such a source cannot back a
/// merged binding: the sure reading only counts code compiled into
/// `cargo test -p <package> --lib`, and that build is the same `ci / test` job, so
/// the job fails on the compile error before this gate's answer matters. This test
/// pins what the gate takes, so the limit stays written down.
#[test]
fn test_CE_006_gate_takes_three_forms_that_only_the_compiler_refuses() {
    for taken_but_does_not_compile in [
        "struct Opaque;\n#[test]\nfn falsify_x() -> Result<(), Opaque> { Ok(()) }\n",
        "struct Result<T>(T);\n#[test]\nfn falsify_x() -> Result<()> { Result(()) }\n",
        "proptest! {\n#[test]\nfn falsify_x(x in 0..3u8) {}\n}\n",
    ] {
        assert_eq!(
            one_file_fault("falsify_x", taken_but_does_not_compile),
            None,
            "{taken_but_does_not_compile}"
        );
    }
}

// Review round 9 on PR #1263 (lane 2 at d43effe): a raw identifier. libtest lists
// `fn r#falsify_x` as `falsify_x`, and `fn r#match` and `mod r#loop` with the
// prefix (rustc 1.100.1, edition 2021, measured with `--list` and filtered runs),
// so the written name is not always the listed one.

#[test]
fn test_CE_006_gate_reads_a_raw_name_as_libtest_lists_it() {
    let alone = "#[test]\nfn r#falsify_x() {}\n";
    let in_loop = "mod outer {\nmod r#loop {\n#[test]\nfn falsify_x() {}\n}\n}\n";
    // Each of these filters selected exactly one test when the source was built and
    // run (rustc 1.100.1, edition 2021: probes raw, raw_match, raw_loop, raw_try, raw_union).
    for (filter, source) in [
        ("falsify_x", alone),
        ("r#match", "#[test]\nfn r#match() {}\n"),
        ("falsify_x", in_loop),
        ("falsify_x", "#[test]\nfn falsify_x() {}\nfn r#try() {}\n"),
        ("union", "#[test]\nfn r#union() {}\n"),
    ] {
        assert_eq!(one_file_fault(filter, source), None, "{filter}: {source}");
    }
    // Measured too (probes raw, raw_union, raw_twin): the first two selected none,
    // the third two. (A filter with a module path is
    // refused by an older rule, so the listed module name is not pinned here.)
    let twin = format!("{alone}mod m {{\n#[test]\nfn falsify_x() {{}}\n}}\n");
    for (filter, source) in [
        ("r#falsify_x", alone),
        ("r#union", "#[test]\nfn r#union() {}\n"),
        ("falsify_x", twin.as_str()),
    ] {
        assert!(
            one_file_fault(filter, source).is_some(),
            "{filter}: {source}"
        );
    }
    // A word that is a keyword in some editions only. (A raw name inside
    // `proptest!` was not measured under libtest; the gate refuses these five there
    // and names the others by the same rule.)
    for word in ["async", "await", "dyn", "try", "gen"] {
        for source in [
            format!("#[test]\nfn falsify_x() {{}}\nmod r#{word} {{}}\n"),
            format!("#[test]\nfn falsify_x() {{}}\n#[test]\nfn r#{word}() {{}}\n"),
            format!("#[test]\nfn falsify_x() {{}}\nproptest! {{\n#[test]\nfn r#{word}(x in 0..3u8) {{}}\n}}\n"),
        ] {
            let fault = one_file_fault("falsify_x", &source).expect("refused");
            assert!(fault.contains("cannot resolve"), "{source}: {fault}");
        }
    }
}

// Review round 11 on PR #1263 (lane 2 at b5ea4c9): the listed-name rule leans on
// which words `syn` refuses as an identifier. Two probes list each word below
// (rustc 1.100.1, edition 2021): raw_top_words as a top-level `#[test] fn r#word`,
// one file per word, the form this test uses (it also ran the filters `r#word`
// and `word`), and raw_words as a test in a raw-named module. In both, the first
// table kept the `r#` and the second lost it. The five refused words are left out.

#[test]
fn test_CE_006_gate_lists_each_reserved_word_as_the_compiler_does() {
    let kept = [
        "as", "break", "const", "continue", "else", "enum", "extern", "false", "fn", "for", "if",
        "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return",
        "static", "struct", "trait", "true", "type", "unsafe", "use", "where", "while", "abstract",
        "become", "box", "do", "final", "macro", "override", "priv", "typeof", "unsized",
        "virtual", "yield",
    ];
    for word in kept {
        let source = format!("#[test]\nfn r#{word}() {{}}\n");
        let raw = format!("r#{word}");
        assert_eq!(one_file_fault(&raw, &source), None, "{word}");
    }
    for word in ["union", "default", "auto", "raw", "macro_rules", "safe"] {
        let source = format!("#[test]\nfn r#{word}() {{}}\n");
        let raw = format!("r#{word}");
        assert_eq!(one_file_fault(word, &source), None, "{word}");
        assert!(one_file_fault(&raw, &source).is_some(), "{word}");
    }
}
