//! Resolves existing filesystem paths for `rash/build.rs` `cargo:rerun-if-changed` directives.
//!
//! Cargo treats any `cargo:rerun-if-changed=<path>` pointing to a non-existent path as
//! permanently dirty, forcing a full build-script re-run and crate recompilation on every
//! warm no-op build. Every path returned by these helpers exists at resolution time.

use std::fs;
use std::path::{Path, PathBuf};

/// What `bashrs --version` shows instead of a commit in a development build.
pub(crate) const DEV_COMMIT: &str = "not recorded in development builds";

/// Whether this build records the commit it was made from (#1360).
///
/// `profile` is cargo's `PROFILE`: `debug` for every profile that inherits from `dev`, `release`
/// for the others. `asked` is true when `GIT_COMMIT` or `BASHRS_REQUIRE_COMMIT=1` is set.
pub(crate) fn records_commit(profile: &str, asked: bool) -> bool {
    asked || profile != "debug"
}

/// Returns existing paths to watch for `binding.yaml`: the file itself when present,
/// otherwise its parent directory when present, otherwise empty.
pub(crate) fn binding_rerun_paths(binding_path: &Path) -> Vec<PathBuf> {
    if binding_path.exists() {
        return vec![binding_path.to_path_buf()];
    }
    if let Some(parent) = binding_path.parent() {
        if parent.exists() {
            return vec![parent.to_path_buf()];
        }
    }
    Vec::new()
}

/// Resolves the git directory for `repo_root` (supporting both a `.git/` directory and
/// a git worktree `.git` file containing `gitdir: ...`) and returns existing paths to
/// watch so `BASHRS_GIT_COMMIT` updates on commits/checkouts without dirtying warm builds.
pub(crate) fn git_rerun_paths(repo_root: &Path) -> Vec<PathBuf> {
    let dot_git = repo_root.join(".git");
    if dot_git.is_dir() {
        return collect_existing_git_paths(&dot_git, &dot_git);
    }
    if !dot_git.is_file() {
        return Vec::new();
    }
    let mut paths = vec![dot_git.clone()];
    if let Some(git_dir) = resolve_worktree_gitdir(repo_root, &dot_git) {
        let common_dir = resolve_commondir(&git_dir).unwrap_or_else(|| git_dir.clone());
        paths.extend(collect_existing_git_paths(&git_dir, &common_dir));
    }
    paths
}

fn resolve_worktree_gitdir(repo_root: &Path, dot_git: &Path) -> Option<PathBuf> {
    let content = fs::read_to_string(dot_git).ok()?;
    let raw = content
        .lines()
        .find_map(|line| line.trim().strip_prefix("gitdir:"))?
        .trim();
    if raw.is_empty() {
        return None;
    }
    let candidate = Path::new(raw);
    let resolved = if candidate.is_absolute() {
        candidate.to_path_buf()
    } else {
        repo_root.join(candidate)
    };
    resolved.exists().then_some(resolved)
}

fn resolve_commondir(git_dir: &Path) -> Option<PathBuf> {
    let raw = fs::read_to_string(git_dir.join("commondir")).ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let candidate = Path::new(trimmed);
    let resolved = if candidate.is_absolute() {
        candidate.to_path_buf()
    } else {
        git_dir.join(candidate)
    };
    resolved.exists().then_some(resolved)
}

fn collect_existing_git_paths(git_dir: &Path, common_dir: &Path) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    let head = git_dir.join("HEAD");
    if head.exists() {
        if let Ok(content) = fs::read_to_string(&head) {
            if let Some(ref_rel) = content.trim().strip_prefix("ref:") {
                let ref_path = common_dir.join(ref_rel.trim());
                if ref_path.exists() {
                    paths.push(ref_path);
                }
            }
        }
        paths.push(head);
    }
    // Every commit, checkout, reset and rebase in this checkout appends to its own HEAD reflog.
    // `refs/heads` and `packed-refs` are shared by all worktrees of the repository, so watching
    // them rebuilds this checkout whenever any other branch moves; use them only without a reflog.
    // Not seen: a packed-only branch ref moved from another worktree (`git update-ref`), which
    // leaves the previous commit in the version string until the next rebuild.
    let head_log = git_dir.join("logs").join("HEAD");
    if head_log.exists() {
        paths.push(head_log);
        return paths;
    }
    let refs_heads = common_dir.join("refs").join("heads");
    if refs_heads.exists() {
        paths.push(refs_heads);
    }
    let packed_refs = common_dir.join("packed-refs");
    if packed_refs.exists() {
        paths.push(packed_refs);
    }
    paths
}
