//! Build script for bashrs crate.
//!
//! This build script configures cargo to recognize the `kani` cfg for verification.
//! It checks `contracts/binding.yaml` (`build_support/binding_check.rs`) and reads it with `build_support/binding_yaml.rs`,
//! a strict reader of that one shape, so no YAML crate is a build-dependency.

#[path = "build_support/binding_check.rs"]
mod binding_check;
#[allow(dead_code)]
#[path = "build_support/binding_yaml.rs"]
mod binding_yaml;
#[path = "build_support/rerun_paths.rs"]
mod rerun_paths;

use std::path::PathBuf;

fn main() {
    // Allow kani cfg for verification
    println!("cargo::rustc-check-cfg=cfg(kani)");
    println!("cargo::rustc-check-cfg=cfg(repo_checkout)");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=build_support/binding_yaml.rs");
    println!("cargo:rerun-if-changed=build_support/binding_check.rs");
    println!("cargo:rerun-if-changed=build_support/rerun_paths.rs");

    emit_git_commit();
    enforce_bindings();
}

/// The crate directory of the build that is running this script.
///
/// Read at run time: `env!` would fix it when the script is compiled, and worktrees that share or
/// copy a target directory reuse the compiled script, which would then check the first one's files.
fn manifest_dir() -> PathBuf {
    std::env::var_os("CARGO_MANIFEST_DIR")
        .map(PathBuf::from)
        .expect("cargo sets CARGO_MANIFEST_DIR for build scripts")
}

/// CE-3 (#1234): in a repository checkout every contract equation must be
/// bound in `contracts/binding.yaml` to code that exists, or the build fails.
/// A crates.io package has no `contracts/` beside the crate and skips this.
fn enforce_bindings() {
    let manifest = manifest_dir();
    let Some(repo_root) = manifest.parent() else {
        return;
    };
    let contracts = repo_root.join("contracts");
    if contracts.is_dir() {
        println!("cargo:rerun-if-changed={}", contracts.display());
    }
    for path in rerun_paths::binding_rerun_paths(&contracts.join("binding.yaml")) {
        println!("cargo:rerun-if-changed={}", path.display());
    }
    match binding_check::check_repo(repo_root) {
        binding_check::Verdict::NotARepository => {}
        binding_check::Verdict::Bound { watched, env, .. } => {
            // GH-1399: the tests of `tests/` that `src/lib.rs` loads are not in the package.
            println!("cargo:rustc-cfg=repo_checkout");
            for path in watched {
                println!("cargo:rerun-if-changed={}", path.display());
            }
            // MACRO-002 (#1235): the registry the `#[contract]` macro reads.
            println!("cargo:rustc-env=CONTRACT_BINDING_SOURCE=binding.yaml");
            for (key, status) in env {
                println!("cargo:rustc-env={key}={status}");
            }
        }
        binding_check::Verdict::Problems(problems) => {
            for p in &problems {
                println!("cargo:warning=[contract] {p}");
            }
            panic!(
                "[contract] contracts/binding.yaml: {} problem(s):\n  {}",
                problems.len(),
                problems.join("\n  ")
            );
        }
    }
}
/// Print what `rerun_paths::commit_lines` decides about the build commit.
fn emit_git_commit() {
    let manifest = manifest_dir();
    let from_git = || {
        std::process::Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(&manifest)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .and_then(|o| String::from_utf8(o.stdout).ok())
    };
    let env = |name: &str| std::env::var(name).ok();
    let repo_root = manifest.parent().unwrap_or(&manifest);
    match rerun_paths::commit_lines(env, repo_root, from_git) {
        Ok(lines) => lines.iter().for_each(|line| println!("{line}")),
        Err(problem) => panic!("{problem}"),
    }
}
