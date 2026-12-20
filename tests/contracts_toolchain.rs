//! CE-1 (#1232): one exact version for aprender-contracts, its macros and `pv`.
//!
//! Contract: `.pmat-work/1232/contract.json`. `contracts/TOOLCHAIN` names the
//! version; every aprender-family dependency is pinned exactly to it, and the
//! lockfile holds one copy of the contracts crates.
//!
//! Run with: `cargo test --test contracts_toolchain`
#![allow(non_snake_case, clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;
use std::path::Path;

const MANIFESTS: [&str; 4] = [
    "Cargo.toml",
    "rash/Cargo.toml",
    "bashrs-oracle/Cargo.toml",
    "bashrs-wasm/Cargo.toml",
];
const LOCKED_ONCE: [&str; 2] = ["aprender-contracts", "aprender-contracts-macros"];
const FACADE: &str = "provable-contracts";

/// TOOLCHAIN-001: the single `version = X.Y.Z` line, or an error.
fn toolchain_version(text: &str) -> Result<String, String> {
    let versions: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect();
    let [line] = versions.as_slice() else {
        return Err(format!(
            "TOOLCHAIN must hold one line, found {}",
            versions.len()
        ));
    };
    let v = line
        .strip_prefix("version")
        .map(|r| r.trim_start().trim_start_matches('=').trim())
        .ok_or_else(|| format!("TOOLCHAIN line is not `version = X.Y.Z`: {line}"))?;
    let parts: Vec<&str> = v.split('.').collect();
    let numeric = parts
        .iter()
        .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    if parts.len() == 3 && numeric {
        Ok(v.to_string())
    } else {
        Err(format!("TOOLCHAIN version is not X.Y.Z: {v}"))
    }
}

/// The text between the first pair of double quotes after `key`.
fn quoted_after<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let rest = &line[line.find(key)? + key.len()..];
    let rest = &rest[rest.find('"')? + 1..];
    Some(&rest[..rest.find('"')?])
}

/// The crates.io package a dependency line names, and its version requirement.
fn dependency(line: &str) -> Option<(String, String)> {
    let line = line.split('#').next().unwrap_or("").trim();
    let (key, value) = line.split_once('=')?;
    let key = key.trim();
    if key.is_empty()
        || key.contains(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
    {
        return None;
    }
    let value = value.trim();
    let package = quoted_after(value, "package").unwrap_or(key).to_string();
    let requirement = if value.starts_with('"') {
        quoted_after(line, "=")?
    } else {
        quoted_after(value, "version")?
    };
    Some((package, requirement.to_string()))
}

/// TOOLCHAIN-002 and TOOLCHAIN-004 for one manifest.
fn manifest_problems(name: &str, text: &str, version: &str) -> Vec<String> {
    let want = format!("={version}");
    let mut out = Vec::new();
    for line in text.lines() {
        let Some((package, requirement)) = dependency(line) else {
            continue;
        };
        if package == FACADE {
            out.push(format!(
                "{name}: the `{FACADE}` facade is still a dependency"
            ));
        } else if package.starts_with("aprender-") && requirement != want {
            out.push(format!(
                "{name}: `{package}` is `{requirement}`, want `{want}`"
            ));
        }
    }
    out
}

/// Every locked version of `package`.
fn locked_versions(lock: &str, package: &str) -> BTreeSet<String> {
    let name_line = format!("name = \"{package}\"");
    let mut lines = lock.lines();
    let mut out = BTreeSet::new();
    while let Some(line) = lines.next() {
        if line.trim() == name_line {
            if let Some(v) = lines.next().and_then(|l| quoted_after(l, "version")) {
                out.insert(v.to_string());
            }
        }
    }
    out
}

/// TOOLCHAIN-003 and TOOLCHAIN-004 for the lockfile.
fn lock_problems(lock: &str, version: &str) -> Vec<String> {
    let mut out = Vec::new();
    for package in LOCKED_ONCE {
        let found = locked_versions(lock, package);
        if found.len() != 1 || !found.contains(version) {
            out.push(format!(
                "Cargo.lock: `{package}` locked at {found:?}, want only {version}"
            ));
        }
    }
    if !locked_versions(lock, FACADE).is_empty() {
        out.push(format!("Cargo.lock: the `{FACADE}` facade is still locked"));
    }
    out
}

fn read(root: &Path, rel: &str) -> String {
    std::fs::read_to_string(root.join(rel)).unwrap_or_else(|e| panic!("read {rel}: {e}"))
}

#[test]
fn test_CE_001_toolchain_repo_is_pinned_to_one_version() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let version = toolchain_version(&read(root, "contracts/TOOLCHAIN")).unwrap();
    let mut problems = Vec::new();
    for manifest in MANIFESTS {
        problems.extend(manifest_problems(manifest, &read(root, manifest), &version));
    }
    problems.extend(lock_problems(&read(root, "Cargo.lock"), &version));
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn test_CE_001_toolchain_repo_pins_the_contract_crates() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let manifest = read(root, "Cargo.toml");
    let named: BTreeSet<String> = manifest
        .lines()
        .filter_map(dependency)
        .map(|d| d.0)
        .collect();
    for package in LOCKED_ONCE {
        assert!(
            named.contains(package),
            "Cargo.toml does not depend on {package}"
        );
    }
}

#[test]
fn test_CE_001_toolchain_file_must_hold_one_version() {
    assert_eq!(
        toolchain_version("# note\nversion = 0.82.0\n").unwrap(),
        "0.82.0"
    );
    assert!(toolchain_version("").is_err());
    assert!(toolchain_version("version = 0.82.0\nversion = 0.83.0\n").is_err());
    assert!(toolchain_version("version = 0.82\n").is_err());
    assert!(toolchain_version("version = ^0.82.0\n").is_err());
    assert!(toolchain_version("pv = 0.82.0\n").is_err());
}

#[test]
fn test_CE_001_toolchain_planted_loose_pin_is_reported() {
    let v = "0.82.0";
    assert!(manifest_problems("m", "aprender-contracts = \"=0.82.0\"\n", v).is_empty());
    assert_eq!(
        manifest_problems("m", "aprender-contracts = \"0.82.0\"\n", v).len(),
        1
    );
    assert_eq!(
        manifest_problems("m", "aprender-contracts-macros = \"=0.81.0\"\n", v).len(),
        1
    );
    let renamed =
        "aprender = { package = \"aprender-core\", version = \"0.82\", optional = true }\n";
    assert_eq!(manifest_problems("m", renamed, v).len(), 1);
    let exact = "entrenar = { package = \"aprender-train\", version = \"=0.82.0\" }  # note\n";
    assert!(manifest_problems("m", exact, v).is_empty());
    assert!(
        manifest_problems("m", "serde = \"1\"\nml = [\"aprender\", \"entrenar\"]\n", v).is_empty()
    );
    assert!(manifest_problems("m", "# aprender-contracts = \"0.4\"\n", v).is_empty());
}

#[test]
fn test_CE_001_toolchain_planted_facade_is_reported() {
    assert_eq!(
        manifest_problems("m", "provable-contracts = \"0.4\"\n", "0.82.0").len(),
        1
    );
    let lock = "[[package]]\nname = \"aprender-contracts\"\nversion = \"0.82.0\"\n\n\
                [[package]]\nname = \"aprender-contracts-macros\"\nversion = \"0.82.0\"\n\n\
                [[package]]\nname = \"provable-contracts\"\nversion = \"0.4.0\"\n";
    assert_eq!(lock_problems(lock, "0.82.0").len(), 1);
}

#[test]
fn test_CE_001_toolchain_planted_second_locked_version_is_reported() {
    let one = "[[package]]\nname = \"aprender-contracts\"\nversion = \"0.82.0\"\n\n\
               [[package]]\nname = \"aprender-contracts-macros\"\nversion = \"0.82.0\"\n";
    assert!(lock_problems(one, "0.82.0").is_empty());
    assert_eq!(lock_problems(one, "0.83.0").len(), 2);
    let two = format!("{one}\n[[package]]\nname = \"aprender-contracts\"\nversion = \"0.75.3\"\n");
    assert_eq!(lock_problems(&two, "0.82.0").len(), 1);
    assert_eq!(lock_problems("", "0.82.0").len(), 2);
}

/// A stand-in `pv` that reports `version`, for TOOLCHAIN-005.
fn fake_pv(dir: &Path, version: &str) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join("pv");
    let body =
        format!("#!/bin/sh\necho 'pv {version} (test) (aprender provable-contracts verifier)'\n");
    std::fs::write(&path, body).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

fn make_toolchain_check(pv: &Path) -> assert_cmd::assert::Assert {
    assert_cmd::Command::new("make")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .arg("--no-print-directory")
        .arg("contracts-toolchain")
        .arg(format!("PV={}", pv.display()))
        .assert()
}

#[test]
fn test_CE_001_toolchain_make_accepts_the_pinned_pv() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let version = toolchain_version(&read(root, "contracts/TOOLCHAIN")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    make_toolchain_check(&fake_pv(dir.path(), &version)).success();
}

#[test]
fn test_CE_001_toolchain_make_refuses_another_pv() {
    let dir = tempfile::tempdir().unwrap();
    let out = make_toolchain_check(&fake_pv(dir.path(), "0.77.0")).failure();
    let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
    assert!(
        stderr.contains("0.77.0") && stderr.contains("contracts/TOOLCHAIN"),
        "{stderr}"
    );
}

#[test]
fn test_CE_001_toolchain_make_refuses_a_missing_pv() {
    let dir = tempfile::tempdir().unwrap();
    make_toolchain_check(&dir.path().join("absent-pv")).failure();
}
