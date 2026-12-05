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

const WORKSPACE_CARGO_TOML: &str = include_str!("../Cargo.toml");
const RASH_BUILD_RS: &str = include_str!("../rash/build.rs");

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
