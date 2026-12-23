//! Build-profile and build-script caching invariants.
//!
//! Prevents two silent build-speed regressions measured on `main`:
//! 1. `[profile.test]` overriding `codegen-units = 1` / `incremental = false`,
//!    which forces single-threaded LLVM codegen (159s local, 180s CI) and
//!    prevents `[profile.test]` from reusing `[profile.dev]` artifacts.
//! 2. `rash/build.rs` emitting unconditional `cargo:rerun-if-changed=` lines
//!    for non-existent paths (absent `provable-contracts/.../binding.yaml` or
//!    `../.git/HEAD` inside a git worktree where `.git` is a file), which
//!    invalidates Cargo's fingerprint on every warm no-op build.

#[path = "../rash/build_support/rerun_paths.rs"]
mod rerun_paths;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

const WORKSPACE_CARGO_TOML: &str = include_str!("../Cargo.toml");
const RASH_BUILD_RS: &str = include_str!("../rash/build.rs");

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(label: &str) -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "bashrs-build-speed-{label}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir for build_speed_tests");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Extract the body of a TOML table `[header]` up to the next `[...]` header.
fn toml_section<'a>(src: &'a str, header: &str) -> &'a str {
    let marker = format!("[{header}]");
    let start = src
        .find(&marker)
        .unwrap_or_else(|| panic!("missing [{header}] section in Cargo.toml"));
    let after = &src[start + marker.len()..];
    let end = after.find("\n[").map_or(after.len(), |idx| idx + 1);
    &after[..end]
}

#[test]
fn test_speed_001_profile_test_allows_parallel_codegen_and_dev_reuse() {
    let section = toml_section(WORKSPACE_CARGO_TOML, "profile.test");
    for line in section.lines() {
        let code = line.split('#').next().unwrap_or("").trim();
        assert!(
            !code.starts_with("codegen-units") || !code.ends_with("= 1"),
            "[profile.test] must not force single-threaded codegen-units = 1: {line}"
        );
        assert!(
            code != "incremental = false",
            "[profile.test] must not override incremental = false (breaks dev artifact reuse; \
             cargo-llvm-cov and CI sccache set CARGO_INCREMENTAL=0 themselves): {line}"
        );
    }
}

#[test]
fn test_speed_002_build_rs_never_emits_unconditional_nonexistent_rerun_paths() {
    assert!(
        !RASH_BUILD_RS.contains("for rel in [\"../.git/HEAD\", \"../.git/refs/heads\"]"),
        "rash/build.rs must resolve .git (dir or worktree file) instead of hardcoding \
         ../.git/HEAD and ../.git/refs/heads"
    );
    assert!(
        !RASH_BUILD_RS.contains("println!(\"cargo:rerun-if-changed={}\", binding_path.display());\n\n    if !binding_path.exists()"),
        "rash/build.rs must not emit cargo:rerun-if-changed for binding_path before checking existence"
    );
}

#[test]
fn test_speed_003_binding_rerun_paths_only_returns_existing() {
    let tmp = TempDirGuard::new("binding");
    let missing_all = tmp.path().join("no-such-dir/contracts/bashrs/binding.yaml");
    assert!(
        rerun_paths::binding_rerun_paths(&missing_all).is_empty(),
        "missing parent and file must yield no rerun paths"
    );

    let parent = tmp.path().join("contracts/bashrs");
    fs::create_dir_all(&parent).expect("create parent");
    let missing_file = parent.join("binding.yaml");
    assert_eq!(
        rerun_paths::binding_rerun_paths(&missing_file),
        vec![parent.clone()],
        "existing parent with missing binding.yaml should watch parent dir"
    );

    fs::write(&missing_file, "version: 1\nbindings: []\n").expect("write binding.yaml");
    assert_eq!(
        rerun_paths::binding_rerun_paths(&missing_file),
        vec![missing_file],
        "existing binding.yaml should watch the file itself"
    );
}

#[test]
fn test_speed_004_git_rerun_paths_standard_repo_and_worktree() {
    // 1. No .git at all
    let empty = TempDirGuard::new("no-git");
    assert!(rerun_paths::git_rerun_paths(empty.path()).is_empty());

    // 2. Standard .git directory
    let std_repo = TempDirGuard::new("std-git");
    let dot_git = std_repo.path().join(".git");
    let refs_heads = dot_git.join("refs/heads");
    fs::create_dir_all(&refs_heads).expect("create refs/heads");
    fs::write(dot_git.join("HEAD"), "ref: refs/heads/main\n").expect("write HEAD");
    fs::write(refs_heads.join("main"), "0123456789abcdef\n").expect("write main ref");

    let std_paths = rerun_paths::git_rerun_paths(std_repo.path());
    assert!(!std_paths.is_empty());
    assert!(std_paths.iter().all(|p| p.exists()));
    assert!(std_paths.contains(&dot_git.join("HEAD")));
    assert!(std_paths.contains(&refs_heads.join("main")));

    // 3. Git worktree (.git file pointing to worktree gitdir + commondir)
    let wt_parent = TempDirGuard::new("worktree");
    let common = wt_parent.path().join("main/.git");
    let wt_gitdir = common.join("worktrees/feat");
    let wt_repo = wt_parent.path().join("wt-feat");
    fs::create_dir_all(common.join("refs/heads")).expect("create common refs/heads");
    fs::create_dir_all(&wt_gitdir).expect("create worktree gitdir");
    fs::create_dir_all(&wt_repo).expect("create worktree dir");
    fs::write(wt_gitdir.join("HEAD"), "ref: refs/heads/feat\n").expect("write wt HEAD");
    fs::write(wt_gitdir.join("commondir"), "../..\n").expect("write commondir");
    fs::write(common.join("refs/heads/feat"), "fedcba9876543210\n").expect("write feat ref");
    fs::write(
        wt_repo.join(".git"),
        format!("gitdir: {}\n", wt_gitdir.display()),
    )
    .expect("write .git file");

    let wt_paths = rerun_paths::git_rerun_paths(&wt_repo);
    assert!(!wt_paths.is_empty());
    assert!(wt_paths.iter().all(|p| p.exists()));
    assert!(wt_paths.contains(&wt_repo.join(".git")));
    assert!(wt_paths.contains(&wt_gitdir.join("HEAD")));
}

/// Build a main repository plus one worktree on branch `feat`; returns (common git dir, worktree
/// git dir, worktree root).
fn fake_worktree(root: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let common = root.join("main/.git");
    let gitdir = common.join("worktrees/feat");
    let checkout = root.join("wt-feat");
    fs::create_dir_all(common.join("refs/heads")).expect("create common refs/heads");
    fs::create_dir_all(&gitdir).expect("create worktree gitdir");
    fs::create_dir_all(&checkout).expect("create worktree dir");
    fs::write(gitdir.join("HEAD"), "ref: refs/heads/feat\n").expect("write HEAD");
    fs::write(gitdir.join("commondir"), "../..\n").expect("write commondir");
    fs::write(common.join("refs/heads/feat"), "fedcba9876543210\n").expect("write feat ref");
    fs::write(common.join("packed-refs"), "# pack-refs\n").expect("write packed-refs");
    fs::write(
        checkout.join(".git"),
        format!("gitdir: {}\n", gitdir.display()),
    )
    .expect("write .git file");
    (common, gitdir, checkout)
}

#[test]
fn test_speed_005_reflog_replaces_refs_shared_by_other_worktrees() {
    let tmp = TempDirGuard::new("reflog");
    let (common, gitdir, checkout) = fake_worktree(tmp.path());
    fs::create_dir_all(gitdir.join("logs")).expect("create logs");
    fs::write(gitdir.join("logs/HEAD"), "0 1 commit\n").expect("write reflog");

    let paths = rerun_paths::git_rerun_paths(&checkout);
    // `.git/worktrees/feat/../..` and `.git` name one directory, so compare resolved paths.
    let watched: Vec<PathBuf> = paths
        .iter()
        .map(|p| p.canonicalize().expect("watched path exists"))
        .collect();
    let real = |p: PathBuf| p.canonicalize().expect("fixture path exists");

    assert!(watched.contains(&real(gitdir.join("HEAD"))));
    assert!(watched.contains(&real(gitdir.join("logs/HEAD"))));
    assert!(watched.contains(&real(common.join("refs/heads/feat"))));
    // A commit on a sibling branch writes one of these two; neither may be watched, directly or
    // through a parent directory (cargo walks a watched directory recursively).
    fs::write(common.join("refs/heads/other"), "0123\n").expect("write sibling ref");
    for shared in ["refs/heads/other", "packed-refs"] {
        let shared = real(common.join(shared));
        assert!(
            !watched.iter().any(|w| shared.starts_with(w)),
            "{} is watched, so another branch's commit rebuilds this checkout",
            shared.display()
        );
    }
}

#[test]
fn test_speed_006_without_reflog_shared_refs_are_still_watched() {
    let tmp = TempDirGuard::new("no-reflog");
    let (common, _gitdir, checkout) = fake_worktree(tmp.path());

    let watched: Vec<PathBuf> = rerun_paths::git_rerun_paths(&checkout)
        .iter()
        .map(|p| p.canonicalize().expect("watched path exists"))
        .collect();
    for shared in ["refs/heads", "packed-refs"] {
        let shared = common
            .join(shared)
            .canonicalize()
            .expect("fixture path exists");
        assert!(
            watched.contains(&shared),
            "{} not watched",
            shared.display()
        );
    }
}

/// Recording the commit makes cargo rebuild `bashrs` after every commit and checkout. Only a
/// development build that nobody asked for a commit may leave it out.
#[test]
fn test_speed_008_only_development_builds_leave_out_the_commit() {
    // `bashrs --version` must not show a text that can be taken for a commit.
    assert!(!rerun_paths::DEV_COMMIT.starts_with(|c: char| c.is_ascii_hexdigit()));
    assert!(!rerun_paths::records_commit("debug", false));
    assert!(rerun_paths::records_commit("debug", true));
    for profile in ["release", ""] {
        assert!(rerun_paths::records_commit(profile, false), "{profile:?}");
        assert!(rerun_paths::records_commit(profile, true), "{profile:?}");
    }
}

/// What the build script prints for `vars`, in a checkout whose git answers `git`.
/// `None` for `git` in a build that must not ask git at all.
fn commit_lines(vars: &[(&str, &str)], git: Option<Option<&str>>) -> Result<Vec<String>, String> {
    let tmp = TempDirGuard::new("commit-lines");
    let (_common, _gitdir, checkout) = fake_worktree(tmp.path());
    let env = |name: &str| {
        let found = vars.iter().find(|(key, _)| *key == name);
        found.map(|(_, value)| (*value).to_string())
    };
    rerun_paths::commit_lines(env, &checkout, || {
        git.expect("this build must not ask git")
            .map(ToString::to_string)
    })
}

/// The values given to `BASHRS_GIT_COMMIT`; cargo uses the last one, so there must be only one.
fn recorded(lines: &[String]) -> Vec<&str> {
    lines
        .iter()
        .filter_map(|line| line.strip_prefix("cargo:rustc-env=BASHRS_GIT_COMMIT="))
        .collect()
}

fn watches_git(lines: &[String]) -> bool {
    lines
        .iter()
        .any(|line| line.starts_with("cargo:rerun-if-changed="))
}

const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

#[test]
fn test_speed_009_development_build_prints_no_commit_and_watches_no_git_file() {
    let lines = commit_lines(&[("PROFILE", "debug")], None).expect("a development build");
    assert_eq!(recorded(&lines), [rerun_paths::DEV_COMMIT]);
    assert!(!watches_git(&lines), "{lines:?}");
    // Setting either variable later must run the script again.
    for name in ["GIT_COMMIT", "BASHRS_REQUIRE_COMMIT"] {
        let line = format!("cargo:rerun-if-env-changed={name}");
        assert!(lines.contains(&line), "{lines:?}");
    }
}

#[test]
fn test_speed_010_other_builds_print_the_commit_and_watch_git() {
    let required = ("BASHRS_REQUIRE_COMMIT", "1");
    for vars in [
        vec![("PROFILE", "release")],
        vec![],
        vec![("PROFILE", "debug"), required],
    ] {
        let lines = commit_lines(&vars, Some(Some(SHA))).expect("git has a commit");
        assert_eq!(recorded(&lines), [SHA], "{vars:?}");
        assert!(watches_git(&lines), "{vars:?}: {lines:?}");
    }
    // `GIT_COMMIT` wins, and git is not asked.
    for profile in ["debug", "release"] {
        let vars = [("PROFILE", profile), ("GIT_COMMIT", "abcdef1\n")];
        let lines = commit_lines(&vars, None).expect("the commit is given");
        assert_eq!(recorded(&lines), ["abcdef1"], "{profile}");
    }
    // Without a usable commit the value says so, and a build that requires one fails.
    for git in [None, Some("abc"), Some("not a commit")] {
        let release = ("PROFILE", "release");
        let lines = commit_lines(&[release], Some(git)).expect("a commit is not required");
        assert_eq!(recorded(&lines), ["unknown"], "{git:?}");
        assert!(commit_lines(&[release, required], Some(git)).is_err());
    }
}

#[test]
fn test_speed_011_build_script_prints_those_lines_and_no_other_commit() {
    for (text, count) in [
        ("let env = |name: &str| std::env::var(name).ok();", 1),
        ("rerun_paths::commit_lines(env, repo_root, from_git)", 1),
        (
            "Ok(lines) => lines.iter().for_each(|line| println!(\"{line}\"))",
            1,
        ),
        ("\n    emit_git_commit();\n", 1),
        ("BASHRS_GIT_COMMIT", 0),
    ] {
        assert_eq!(RASH_BUILD_RS.matches(text).count(), count, "{text:?}");
    }
}

/// A compiled build script can be reused by another worktree (a copied target directory), so the
/// directory it checks must come from the running build, not from the build that compiled it.
#[test]
fn test_speed_007_build_rs_reads_its_worktree_at_run_time() {
    assert!(
        !RASH_BUILD_RS.contains("env!(\"CARGO_MANIFEST_DIR\")"),
        "rash/build.rs must read CARGO_MANIFEST_DIR with std::env, not env!"
    );
    assert!(RASH_BUILD_RS.contains("std::env::var_os(\"CARGO_MANIFEST_DIR\")"));
}
