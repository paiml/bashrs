//! CE-9 (#1240): the Lean proofs of the purifier model and of the oracle model (#1423), and the discharge summary `pv proof-status` reads.
//!
//! Contract: `.pmat-work/1240/contract.json`. The theorems are about a Lean MODEL of a subset of the purifier
//! (`lean/ProvableContracts/Theorems/Purify/Model.lean`), not about the Rust code.
//!
//! These tests run in `cargo test --workspace --lib`, so they never start `lean` or `lake`: they check the
//! committed Lean sources and the committed `discharge-summary.json` with the verifier's own code
//! (`provable_contracts::discharge`, pinned to `contracts/TOOLCHAIN`). They cannot show that the proofs still
//! build; `pv discharge run lean --contracts contracts` does that, and a CI job that has `lean`, `lake` and
//! `leanchecker` would have to run it (open item of #1240).
//!
//! Every gate has a planted failure beside it, built in a temporary directory of its own. A planted git repository
//! is created with `git init` inside that directory, so `git rev-parse` never reads a repository above it.
#![allow(non_snake_case, clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, MutexGuard};

use provable_contracts::discharge::summary::{self, Summary};
use provable_contracts::discharge::{self, Tree, ESCAPE_KINDS};
use provable_contracts::schema::parse_contract_str;

/// The verifier prints to the process's standard output; one call at a time keeps two reports apart.
static PV: Mutex<()> = Mutex::new(());

fn lock() -> MutexGuard<'static, ()> {
    PV.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn lean_dir() -> PathBuf {
    repo().join("lean")
}

fn contracts() -> PathBuf {
    repo().join("contracts")
}

const CONTRACT: &str = "purification-pipeline-v1.yaml";

/// How the error oracle chooses its answer (#1423). A bug fix in training or inference has a proof.
const ORACLE_CONTRACT: &str = "oracle-classify-v1.yaml";

/// The theorems the contracts name: those of the purifier, and those of the oracle.
const NAMED: [&str; 11] = [
    "ProvableContracts.Purify.purify_deterministic",
    "ProvableContracts.Purify.purify_idempotent",
    "ProvableContracts.Purify.purify_deterministic_and_idempotent",
    "ProvableContracts.Oracle.leading_class_leads",
    "ProvableContracts.Oracle.leading_class_answers",
    "ProvableContracts.Oracle.confidence_is_a_share",
    "ProvableContracts.Oracle.no_constant_confidence",
    "ProvableContracts.Oracle.classify_answers_only_when_trained",
    "ProvableContracts.Oracle.a_model_that_loads_answers",
    "ProvableContracts.Oracle.keyword_confidence_bounds",
    "ProvableContracts.Oracle.missing_file_iff",
];

/// Run `pv <args>` in-process and return its exit code.
fn pv(args: &[&Path]) -> i32 {
    pv_strs(
        &args
            .iter()
            .map(|a| a.as_os_str().to_os_string())
            .collect::<Vec<_>>(),
    )
}

fn pv_strs(args: &[OsString]) -> i32 {
    let _one_at_a_time = lock();
    let mut argv: Vec<OsString> = vec![OsString::from("pv")];
    argv.extend(args.iter().cloned());
    aprender_contracts_cli::run_cli_code(argv)
}

/// Copy `from` into `to` (created), skipping the build output `.lake` and the untracked log `discharge.json`.
fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_owned();
        if name == ".lake" || name == "discharge.json" {
            continue;
        }
        if path.is_dir() {
            copy_tree(&path, &to.join(&name));
        } else {
            std::fs::copy(&path, to.join(&name)).unwrap();
        }
    }
}

fn contract_text() -> String {
    std::fs::read_to_string(contracts().join(CONTRACT)).unwrap()
}

/// A temporary `<dir>/lean` holding a copy of the Lean project, `<dir>/discharge-summary.json`, and `<dir>/contracts` holding `contract` and the contract of the oracle.
fn planted(contract: &str) -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let lean = dir.path().join("lean");
    copy_tree(&lean_dir(), &lean);
    std::fs::copy(
        repo().join("discharge-summary.json"),
        dir.path().join("discharge-summary.json"),
    )
    .unwrap();
    let contracts = dir.path().join("contracts");
    std::fs::create_dir_all(&contracts).unwrap();
    std::fs::write(contracts.join(CONTRACT), contract).unwrap();
    std::fs::copy(
        self::contracts().join(ORACLE_CONTRACT),
        contracts.join(ORACLE_CONTRACT),
    )
    .unwrap();
    (dir, lean, contracts)
}

fn append(path: &Path, text: &str) {
    let mut body = std::fs::read_to_string(path).unwrap();
    body.push_str(text);
    std::fs::write(path, body).unwrap();
}

fn load_summary(lean: &Path) -> Result<Summary, String> {
    summary::load(&summary::summary_path(lean))
}

/// `Tree::load` is the verifier's own reader: the root `ProvableContracts.lean` and every file under
/// `ProvableContracts/`, comments and strings blanked before the tokens are cut.
fn tree(lean: &Path) -> Tree {
    Tree::load(lean).unwrap()
}

/// The escapes of the tree as `file:line kind`, by the verifier's scan (`sorry admit axiom native_decide
/// implemented_by extern unsafe partial`, as tokens: a comment or a string that says "sorry" is no escape).
fn escape_lines(lean: &Path) -> Vec<String> {
    discharge::escapes(&tree(lean))
        .into_iter()
        .map(|e| format!("{}:{} {}", e.file, e.line, e.kind))
        .collect()
}

/// Is `d` a public theorem or lemma? The verifier's `is_theorem` is private; this is its rule.
fn is_public_theorem(d: &discharge::lex::Decl) -> bool {
    matches!(d.keyword.as_str(), "theorem" | "lemma") && !d.private
}

/// Every way the contract's Lean claims fail to rest on the sources and the summary: an exact `lean_theorem:`
/// that names no declaration, a bound theorem the summary does not list, a `lean:` block whose theorem is not a
/// public theorem of its module or is not listed. Returns the problems and the number of claims checked.
fn claim_problems(contracts_dir: &Path, tree: &Tree, summary: &Summary) -> (Vec<String>, usize) {
    let derived = summary.derived();
    let mut problems = Vec::new();
    let mut claims = 0usize;

    let binding = discharge::bind(tree, contracts_dir);
    for (stem, reference) in &binding.missing {
        problems.push(format!(
            "{stem}: lean_theorem {reference} names no declaration"
        ));
    }
    for root in &binding.roots {
        claims += 1;
        if !derived.contains(root.fqn.as_str()) {
            problems.push(format!("{}: bound but not listed by the summary", root.fqn));
        }
    }

    let mut files: Vec<PathBuf> = std::fs::read_dir(contracts_dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "yaml"))
        .filter(|p| p.file_name().is_some_and(|n| n != "binding.yaml"))
        .collect();
    files.sort();
    for file in files {
        let Ok(contract) = parse_contract_str(&std::fs::read_to_string(&file).unwrap()) else {
            continue;
        };
        for ob in &contract.proof_obligations {
            let Some(lean) = &ob.lean else { continue };
            claims += 1;
            let full = format!("ProvableContracts.{}", lean.theorem);
            if !summary::claim_derived(&derived, &lean.theorem) {
                problems.push(format!(
                    "lean: block {} is not listed by the summary",
                    lean.theorem
                ));
            }
            let Some(module) = &lean.module else {
                problems.push(format!("lean: block {} names no module", lean.theorem));
                continue;
            };
            let declared = tree
                .files
                .iter()
                .filter(|f| &f.module == module)
                .flat_map(|f| f.decls.iter())
                .any(|d| is_public_theorem(d) && d.fqn == full);
            if !declared {
                problems.push(format!(
                    "lean: block {full} is not a public theorem of {module}"
                ));
            }
        }
    }
    (problems, claims)
}

/// Every way the summary is stale or red against the Lean sources, by the verifier's own rules:
/// `discharged` (tree_sha equals `git rev-parse HEAD:./` in the lean dir, every step exit 0, every challenge
/// closed), plus a re-computation of the per-module blake3 and theorem lists (`summary::modules`), which also
/// catches an edit that was never committed.
fn freshness_problems(lean: &Path) -> Vec<String> {
    let summary = match load_summary(lean) {
        Ok(s) => s,
        Err(why) => return vec![format!("no summary: {why}")],
    };
    let mut problems = Vec::new();
    let granted = summary::discharged(&summary, summary::current_tree_sha(lean).as_deref());
    if let Some(why) = granted.withheld {
        problems.push(why);
    }
    let now = summary::modules(&tree(lean));
    for have in &summary.modules {
        match now.iter().find(|m| m.path == have.path) {
            None => problems.push(format!(
                "summary lists {} but the sources do not",
                have.path
            )),
            Some(m) if m != have => {
                problems.push(format!("{} changed since the summary", have.path))
            }
            Some(_) => {}
        }
    }
    for m in &now {
        if !summary.modules.iter().any(|h| h.path == m.path) {
            problems.push(format!(
                "{} is in the import cone but not in the summary",
                m.path
            ));
        }
    }
    problems
}

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args([
            "-c",
            "user.name=ce9",
            "-c",
            "user.email=ce9@example.invalid",
        ])
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .current_dir(dir)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_OBJECT_DIRECTORY")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_ALTERNATE_OBJECT_DIRECTORIES")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A planted repository `<dir>` (`git init` inside it) holding a copy of the Lean project and its summary, with
/// the summary's `tree_sha` set to the planted tree's own, so that the untouched copy is fresh.
fn planted_repo() -> (tempfile::TempDir, PathBuf) {
    let (dir, lean, _contracts) = planted(&contract_text());
    git(dir.path(), &["init", "-q"]);
    git(dir.path(), &["add", "lean"]);
    git(dir.path(), &["commit", "-q", "-m", "lean"]);
    let mut s = load_summary(&lean).unwrap();
    s.tree_sha = summary::current_tree_sha(&lean);
    assert!(
        s.tree_sha.is_some(),
        "the planted repository has no HEAD:lean tree"
    );
    std::fs::write(summary::summary_path(&lean), s.render()).unwrap();
    git(dir.path(), &["add", "discharge-summary.json"]);
    git(dir.path(), &["commit", "-q", "-m", "summary"]);
    (dir, lean)
}

// ---------------------------------------------------------------------------------------------------------
// No escape token

#[test]
fn test_CE_009_lean_sources_hold_no_escape_token() {
    let lean = lean_dir();
    let tree = tree(&lean);
    let theorem_modules: Vec<&str> = tree
        .files
        .iter()
        .filter(|f| f.decls.iter().any(is_public_theorem))
        .map(|f| f.module.as_str())
        .collect();
    assert_eq!(
        theorem_modules,
        [
            "ProvableContracts.Theorems.Oracle.Classify",
            "ProvableContracts.Theorems.Purify.Determinism",
            "ProvableContracts.Theorems.Purify.Idempotence",
            "ProvableContracts.Theorems.SelfPlay.LearnedRewrite",
            "ProvableContracts.Theorems.SelfPlay.Promotion",
            "ProvableContracts.Theorems.SelfPlay.Reward",
        ],
        "the scan must see the six theorem modules, or it checks nothing"
    );
    for kind in [
        "sorry",
        "axiom",
        "native_decide",
        "implemented_by",
        "unsafe",
    ] {
        assert!(
            ESCAPE_KINDS.contains(&kind),
            "{kind} is not in the verifier's escape list"
        );
    }
    assert_eq!(escape_lines(&lean), Vec::<String>::new());
    let allowlist = discharge::load_allowlist(&lean).unwrap();
    assert!(
        allowlist.is_empty(),
        "an allowlisted escape hides a token from the scan: {allowlist:?}"
    );
}

#[test]
fn test_CE_009_planted_escape_tokens_are_found() {
    for (kind, line) in [
        ("sorry", "theorem planted : False := sorry"),
        ("axiom", "axiom planted : False"),
        (
            "native_decide",
            "theorem planted : 1 + 1 = 2 := by native_decide",
        ),
        (
            "implemented_by",
            "@[implemented_by Nat.add] def planted (a b : Nat) : Nat := a + b",
        ),
        ("unsafe", "unsafe def planted : Nat := 0"),
        ("admit", "theorem planted : False := by admit"),
        ("partial", "partial def planted : Nat := planted"),
        ("extern", "@[extern \"planted\"] opaque planted : Nat"),
    ] {
        let (dir, lean, _contracts) = planted(&contract_text());
        assert!(
            escape_lines(&lean).is_empty(),
            "the unmodified copy must be clean"
        );
        append(
            &lean.join("ProvableContracts/Theorems/Purify/Idempotence.lean"),
            &format!(
                "\nnamespace ProvableContracts.Purify\n{line}\nend ProvableContracts.Purify\n"
            ),
        );
        let found = escape_lines(&lean);
        assert!(
            found.iter().any(|l| l.ends_with(&format!(" {kind}"))),
            "{kind}: not found, scan says {found:?}"
        );
        drop(dir);
    }
}

#[test]
fn test_CE_009_escape_words_in_comments_and_strings_are_no_escape() {
    let (_dir, lean, _contracts) = planted(&contract_text());
    append(
        &lean.join("ProvableContracts/Theorems/Purify/Idempotence.lean"),
        "\n-- sorry axiom native_decide implemented_by unsafe\n/- sorry /- nested axiom -/ -/\n\
         namespace ProvableContracts.Purify\ndef plantedNote : String := \"sorry axiom unsafe\"\n\
         end ProvableContracts.Purify\n",
    );
    assert_eq!(escape_lines(&lean), Vec::<String>::new());
}

// ---------------------------------------------------------------------------------------------------------
// Named theorems exist and the summary lists them

#[test]
fn test_CE_009_named_theorems_exist_and_are_in_summary() {
    let lean = lean_dir();
    let summary = load_summary(&lean).unwrap();
    let tree = tree(&lean);
    let (problems, claims) = claim_problems(&contracts(), &tree, &summary);
    assert_eq!(problems, Vec::<String>::new());
    // Purifier: 3 bound roots (equation capstone and two obligations) + 2 `lean:` blocks.
    // Oracle: 8 bound roots + 8 `lean:` blocks.
    assert_eq!(claims, 21, "the contracts must carry their Lean claims");
    let derived = summary.derived();
    for name in NAMED {
        assert!(
            derived.contains(name),
            "{name} is not in discharge-summary.json"
        );
    }
    let blocks: Vec<_> = parse_contract_str(&contract_text())
        .unwrap()
        .proof_obligations
        .into_iter()
        .filter_map(|o| o.lean)
        .map(|l| l.theorem)
        .collect();
    assert_eq!(
        blocks,
        ["Purify.purify_deterministic", "Purify.purify_idempotent"]
    );
}

#[test]
fn test_CE_009_contract_naming_a_missing_theorem_fails() {
    let real = contract_text();
    let cases = [
        // the equation's capstone
        real.replace(
            "lean_theorem: ProvableContracts.Purify.purify_deterministic_and_idempotent",
            "lean_theorem: ProvableContracts.Purify.no_such_capstone",
        ),
        // an obligation's `lean_theorem:` reference
        real.replace(
            "lean_theorem: ProvableContracts.Purify.purify_idempotent",
            "lean_theorem: ProvableContracts.Purify.no_such_idempotent",
        ),
        // a `lean:` block
        real.replace(
            "theorem: Purify.purify_idempotent",
            "theorem: Purify.no_such_idempotent",
        ),
        // a `lean:` block naming a theorem of the other module
        real.replace(
            "module: ProvableContracts.Theorems.Purify.Idempotence",
            "module: ProvableContracts.Theorems.Purify.Determinism",
        ),
    ];
    let (_c, lean, contracts) = planted(&real);
    let summary = load_summary(&lean).unwrap();
    let (control, _) = claim_problems(&contracts, &tree(&lean), &summary);
    assert_eq!(
        control,
        Vec::<String>::new(),
        "the unmodified planted copy must pass"
    );
    let names = [
        "no_such_capstone",
        "no_such_idempotent",
        "no_such_idempotent",
        "Determinism",
    ];
    for (i, text) in cases.iter().enumerate() {
        assert_ne!(text, &real, "case {i} did not change the contract");
        let (_dir, lean, contracts) = planted(text);
        let summary = load_summary(&lean).unwrap();
        let (problems, _) = claim_problems(&contracts, &tree(&lean), &summary);
        assert!(
            problems.iter().any(|p| p.contains(names[i])),
            "case {i}: no problem names {}: {problems:?}",
            names[i]
        );
    }
}

/// Each theorem of the oracle is needed: without one of them in the Lean sources, the static arm of `pv` is red.
#[test]
fn test_1423_an_oracle_theorem_that_is_gone_fails() {
    let module = "ProvableContracts/Theorems/Oracle/Classify.lean";
    let names = NAMED
        .iter()
        .filter_map(|name| name.strip_prefix("ProvableContracts.Oracle."));
    for name in names {
        let (_dir, lean, contracts) = planted(&contract_text());
        let text = std::fs::read_to_string(lean.join(module)).unwrap();
        let gone = text.replace(&format!("theorem {name} "), "theorem renamed ");
        assert_ne!(gone, text, "{name}");
        std::fs::write(lean.join(module), gone).unwrap();
        let mut args: Vec<OsString> = vec!["discharge".into(), "check".into(), lean.into()];
        args.extend(["--contracts".into(), contracts.into(), "--no-lake".into()]);
        assert_ne!(pv_strs(&args), 0, "{name}");
    }
}

#[test]
fn test_CE_009_theorem_missing_from_summary_fails() {
    let (_dir, lean, contracts) = planted(&contract_text());
    let mut summary = load_summary(&lean).unwrap();
    for m in &mut summary.modules {
        m.theorems
            .retain(|t| t != "ProvableContracts.Purify.purify_idempotent");
    }
    let (problems, _) = claim_problems(&contracts, &tree(&lean), &summary);
    assert!(
        problems
            .iter()
            .any(|p| p.contains("purify_idempotent") && p.contains("not listed")),
        "{problems:?}"
    );
    // A summary that is not green derives nothing, so every named theorem is unlisted.
    let mut red = load_summary(&lean).unwrap();
    red.leanchecker_exit = Some(1);
    let (problems, _) = claim_problems(&contracts, &tree(&lean), &red);
    assert!(problems.len() >= NAMED.len(), "{problems:?}");
}

// ---------------------------------------------------------------------------------------------------------
// Freshness

#[test]
fn test_CE_009_summary_is_fresh_against_lean_sources() {
    let lean = lean_dir();
    assert_eq!(freshness_problems(&lean), Vec::<String>::new());
    let s = load_summary(&lean).unwrap();
    assert!(s.is_green(), "the committed summary is not green: {s:?}");
    assert_eq!(s.challenges_closed.as_deref(), Some("11/11"));
    assert_eq!(s.toolchain.as_deref(), Some("leanprover/lean4:v4.29.0-rc4"));
}

#[test]
fn test_CE_009_planted_repository_starts_fresh() {
    let (_dir, lean) = planted_repo();
    assert_eq!(freshness_problems(&lean), Vec::<String>::new());
}

#[test]
fn test_CE_009_planted_committed_edit_makes_summary_stale() {
    let (dir, lean) = planted_repo();
    append(
        &lean.join("ProvableContracts/Theorems/Purify/Model.lean"),
        "\n-- edited after the discharge\n",
    );
    git(dir.path(), &["add", "lean"]);
    git(dir.path(), &["commit", "-q", "-m", "edit"]);
    let problems = freshness_problems(&lean);
    assert!(
        problems.iter().any(|p| p.starts_with("stale discharge")),
        "{problems:?}"
    );
    assert!(
        problems.iter().any(|p| p.contains("Model.lean changed")),
        "{problems:?}"
    );
}

#[test]
fn test_CE_009_planted_uncommitted_edit_makes_summary_stale() {
    let (_dir, lean) = planted_repo();
    append(
        &lean.join("ProvableContracts/Theorems/Purify/Determinism.lean"),
        "\n-- edited, never committed\n",
    );
    // tree_sha still names HEAD:lean, so only the per-module blake3 shows the edit.
    let problems = freshness_problems(&lean);
    assert!(
        problems
            .iter()
            .any(|p| p.contains("Determinism.lean changed")),
        "{problems:?}"
    );
}

#[test]
fn test_CE_009_planted_red_or_missing_summary_fails() {
    let (dir, lean) = planted_repo();
    let mut s = load_summary(&lean).unwrap();
    s.leanchecker_exit = Some(1);
    std::fs::write(summary::summary_path(&lean), s.render()).unwrap();
    let problems = freshness_problems(&lean);
    assert!(
        problems.iter().any(|p| p.starts_with("red discharge")),
        "{problems:?}"
    );

    let mut open = load_summary(&lean).unwrap();
    open.leanchecker_exit = Some(0);
    open.challenges_closed = Some("9/10".to_string());
    std::fs::write(summary::summary_path(&lean), open.render()).unwrap();
    let problems = freshness_problems(&lean);
    assert!(
        problems
            .iter()
            .any(|p| p.starts_with("challenges not closed")),
        "{problems:?}"
    );

    std::fs::remove_file(dir.path().join("discharge-summary.json")).unwrap();
    let problems = freshness_problems(&lean);
    assert!(
        problems.iter().any(|p| p.starts_with("no summary")),
        "{problems:?}"
    );
}

// ---------------------------------------------------------------------------------------------------------
// The static arms of `pv discharge`, in-process (no lean, no lake)

#[test]
fn test_CE_009_discharge_static_arms_pass() {
    let lean = lean_dir();
    let contracts = contracts();
    let args = |extra: &[&str]| -> Vec<OsString> {
        let mut v: Vec<OsString> = vec!["discharge".into(), "check".into(), lean.clone().into()];
        v.extend([
            "--contracts".into(),
            contracts.clone().into(),
            "--no-lake".into(),
        ]);
        v.extend(extra.iter().map(OsString::from));
        v
    };
    assert_eq!(
        pv_strs(&args(&["--validate-formalization"])),
        0,
        "pv discharge check --no-lake"
    );
    assert_eq!(
        pv_strs(&[
            "discharge".into(),
            "gen-axioms".into(),
            lean.clone().into(),
            "--contracts".into(),
            contracts.clone().into(),
            "--check".into(),
        ]),
        0,
        "Axioms.lean is not the regeneration of the contract's bound theorems"
    );
    assert_eq!(
        pv(&[
            Path::new("challenge"),
            Path::new("check"),
            &contracts,
            &lean
        ]),
        0
    );
}

#[test]
fn test_CE_009_planted_contract_fails_the_static_arms() {
    let real = contract_text();
    let text = real.replace(
        "lean_theorem: ProvableContracts.Purify.purify_idempotent",
        "lean_theorem: ProvableContracts.Purify.no_such_idempotent",
    );
    assert_ne!(text, real);
    let (_c, clean_lean, clean_contracts) = planted(&real);
    assert_eq!(
        pv_strs(&[
            "discharge".into(),
            "check".into(),
            clean_lean.clone().into(),
            "--contracts".into(),
            clean_contracts.clone().into(),
            "--no-lake".into(),
            "--validate-formalization".into(),
        ]),
        0,
        "control: the unmodified planted copy must pass the static arm"
    );
    assert_eq!(
        pv_strs(&[
            "discharge".into(),
            "gen-axioms".into(),
            clean_lean.clone().into(),
            "--contracts".into(),
            clean_contracts.clone().into(),
            "--check".into(),
        ]),
        0,
        "control: Axioms.lean of the unmodified planted copy must be current"
    );
    let (_dir, lean, contracts) = planted(&text);
    let check = pv_strs(&[
        "discharge".into(),
        "check".into(),
        lean.clone().into(),
        "--contracts".into(),
        contracts.clone().into(),
        "--no-lake".into(),
    ]);
    assert_ne!(
        check, 0,
        "pv discharge check passed a contract naming a missing theorem"
    );
    let mut stale_axioms = std::fs::read_to_string(lean.join("Axioms.lean")).unwrap();
    stale_axioms = stale_axioms.replace("  ProvableContracts.Purify.purify_idempotent\n", "");
    std::fs::write(lean.join("Axioms.lean"), stale_axioms).unwrap();
    let axioms = pv_strs(&[
        "discharge".into(),
        "gen-axioms".into(),
        lean.clone().into(),
        "--contracts".into(),
        contracts.clone().into(),
        "--check".into(),
    ]);
    assert_ne!(
        axioms, 0,
        "Axioms.lean stayed current after removing a bound theorem"
    );
}

#[test]
fn test_CE_009_planted_edit_of_a_challenge_file_fails() {
    let (_dir, lean, contracts) = planted(&contract_text());
    assert_eq!(
        pv(&[
            Path::new("challenge"),
            Path::new("check"),
            &contracts,
            &lean
        ]),
        0
    );
    append(
        &lean.join("Challenge/purification-pipeline-v1.lean"),
        "\n-- edited\n",
    );
    assert_ne!(
        pv(&[
            Path::new("challenge"),
            Path::new("check"),
            &contracts,
            &lean
        ]),
        0
    );
}

#[test]
fn test_CE_009_pinned_theorem_set_matches_the_lean_declarations() {
    // The names this file expects are the ones `Axioms.lean` pins, so a rename in Lean cannot leave the
    // contract and the gate agreeing on a name that no longer exists.
    let axioms = std::fs::read_to_string(lean_dir().join("Axioms.lean")).unwrap();
    let pinned: BTreeSet<&str> = axioms
        .lines()
        .skip_while(|l| *l != "pvl_axioms_subset")
        .skip(1)
        .take_while(|l| l.starts_with("  "))
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    assert_eq!(pinned, NAMED.into_iter().collect::<BTreeSet<_>>());
}
