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
/// Embed the build commit as `BASHRS_GIT_COMMIT` (issue #393).
///
/// Order: `GIT_COMMIT` env, then `git rev-parse HEAD`. With neither, the value
/// is `unknown`, unless `BASHRS_REQUIRE_COMMIT=1` (release builds), which fails.
/// A development build does not ask git, so a commit or checkout does not rebuild it (#1360).
fn emit_git_commit() {
    println!("cargo:rerun-if-env-changed=GIT_COMMIT");
    println!("cargo:rerun-if-env-changed=BASHRS_REQUIRE_COMMIT");
    let from_env = std::env::var("GIT_COMMIT").ok();
    let required = std::env::var("BASHRS_REQUIRE_COMMIT").as_deref() == Ok("1");
    let profile = std::env::var("PROFILE").unwrap_or_default();
    if !rerun_paths::records_commit(&profile, from_env.is_some() || required) {
        println!(
            "cargo:rustc-env=BASHRS_GIT_COMMIT={}",
            rerun_paths::DEV_COMMIT
        );
        return;
    }
    let manifest = manifest_dir();
    if let Some(repo_root) = manifest.parent() {
        for path in rerun_paths::git_rerun_paths(repo_root) {
            println!("cargo:rerun-if-changed={}", path.display());
        }
    }
    let from_git = || {
        std::process::Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(&manifest)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .and_then(|o| String::from_utf8(o.stdout).ok())
    };
    let sha = from_env
        .or_else(from_git)
        .map(|s| s.trim().to_string())
        .filter(|s| s.len() >= 7 && s.chars().all(|c| c.is_ascii_hexdigit()));
    match sha {
        Some(s) => println!("cargo:rustc-env=BASHRS_GIT_COMMIT={s}"),
        None if required => {
            panic!("BASHRS_REQUIRE_COMMIT=1 but no git commit found (set GIT_COMMIT)")
        }
        None => println!("cargo:rustc-env=BASHRS_GIT_COMMIT=unknown"),
    }
}
