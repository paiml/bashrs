//! CE-1 (#1232): one exact version for aprender-contracts, its macros and `pv`.
//!
//! Contract: `.pmat-work/1232/contract.json`. `contracts/TOOLCHAIN` names the
//! version; every aprender-family dependency is pinned exactly to it, and the
//! lockfile holds one copy of the contracts crates.
//!
//! Dependency requirements come from `cargo metadata --no-deps`, so every way
//! of writing a dependency (inline, `[dependencies.x]` table, workspace
//! inheritance, target tables, renames) is read by cargo, not by this file.
//!
//! Run with: `cargo test --test contracts_toolchain`
#![allow(non_snake_case, clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;
use std::path::Path;

const LOCKED_ONCE: [&str; 2] = ["aprender-contracts", "aprender-contracts-macros"];
const FACADE: &str = "provable-contracts";
const FAMILY: &str = "aprender-";
const CRATES_IO: &str = "registry+https://github.com/rust-lang/crates.io-index";

/// One spelling of a crate name: crates.io treats `-` and `_` as the same
/// character and ignores letter case, so `Aprender_Core` is `aprender-core`.
fn canon(name: &str) -> String {
    name.to_ascii_lowercase().replace('_', "-")
}

/// The aprender crates: `aprender` itself and every `aprender-*` crate, in
/// any spelling.
fn in_family(name: &str) -> bool {
    let name = canon(name);
    name == "aprender" || name.starts_with(FAMILY)
}

/// The old facade crate, in any spelling.
fn is_facade(name: &str) -> bool {
    canon(name) == FACADE
}

/// TOOLCHAIN-001: the single `version = X.Y.Z` line, or an error.
fn toolchain_version(text: &str) -> Result<String, String> {
    // Same grammar as TOOLCHAIN_LINE in the Makefile: no trimming, spaces only
    // around `=`, and nothing but `#` comment lines and empty lines beside it.
    // Printable ASCII and newlines only: a NUL, tab, CR or non-ASCII byte is
    // refused, as the Makefile's `tr` check refuses it.
    if let Some(c) = text
        .chars()
        .find(|&c| c != '\n' && !(' '..='~').contains(&c))
    {
        return Err(format!(
            "TOOLCHAIN holds a byte outside printable ASCII: {c:?}"
        ));
    }
    let versions: Vec<&str> = text
        .split('\n')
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
        .and_then(|r| r.trim_start_matches(' ').strip_prefix('='))
        .map(|r| r.trim_start_matches(' '))
        .ok_or_else(|| format!("TOOLCHAIN line is not `version = X.Y.Z`: {line:?}"))?;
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

/// TOOLCHAIN-002 and TOOLCHAIN-004 over `cargo metadata --no-deps` output.
///
/// Every `aprender` / `aprender-*` dependency must have crates.io as its
/// `source` and read `=V`. A path, git or other-registry one is reported, so
/// an in-repo sibling named `aprender-*` would turn this red on purpose.
fn metadata_problems(metadata: &serde_json::Value, version: &str) -> Vec<String> {
    let want = format!("={version}");
    let mut out = Vec::new();
    let Some(packages) = metadata["packages"].as_array() else {
        return vec!["cargo metadata has no `packages` array".to_string()];
    };
    if packages.is_empty() {
        out.push("cargo metadata lists no workspace package".to_string());
    }
    for package in packages {
        let owner = package["name"].as_str().unwrap_or("?");
        if is_facade(owner) {
            out.push(format!(
                "{owner}: a workspace package is the `{FACADE}` facade"
            ));
        }
        let Some(deps) = package["dependencies"].as_array() else {
            out.push(format!("{owner}: no `dependencies` array"));
            continue;
        };
        out.extend(deps.iter().filter_map(|dep| dep_problem(owner, dep, &want)));
    }
    out
}

/// The one problem, if any, of a single dependency entry of package `owner`.
fn dep_problem(owner: &str, dep: &serde_json::Value, want: &str) -> Option<String> {
    let name = dep["name"].as_str().unwrap_or("");
    let req = dep["req"].as_str().unwrap_or("");
    let alias = dep["rename"].as_str().unwrap_or("");
    if is_facade(name) || is_facade(alias) {
        return Some(format!(
            "{owner}: the `{FACADE}` facade is still a dependency"
        ));
    }
    if !in_family(name) {
        return None;
    }
    if dep["source"].as_str() != Some(CRATES_IO) {
        return Some(format!(
            "{owner}: `{name}` does not come from crates.io (source {})",
            dep["source"]
        ));
    }
    (req != want).then(|| format!("{owner}: `{name}` is `{req}`, want `{want}`"))
}

/// Names of every dependency any workspace package declares.
fn declared(metadata: &serde_json::Value) -> BTreeSet<String> {
    let packages = metadata["packages"].as_array().cloned().unwrap_or_default();
    packages
        .iter()
        .flat_map(|p| p["dependencies"].as_array().cloned().unwrap_or_default())
        .filter_map(|d| d["name"].as_str().map(str::to_string))
        .collect()
}

/// The first double-quoted value on a `key = "value"` line, if `line` is one.
fn lock_value<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let rest = line
        .trim()
        .strip_prefix(key)?
        .trim_start()
        .strip_prefix('=')?;
    let rest = rest.trim_start().strip_prefix('"')?;
    Some(&rest[..rest.find('"')?])
}

/// The lines of each `[[package]]` table. A block ends at the next table header of any
/// kind, so `[[patch.unused]]` and `[metadata]` are never read as part of a package.
fn package_blocks(lock: &str) -> Vec<Vec<&str>> {
    let mut blocks: Vec<Vec<&str>> = Vec::new();
    let mut in_package = false;
    for line in lock.lines() {
        if line.starts_with('[') {
            in_package = line.trim_end() == "[[package]]";
            if in_package {
                blocks.push(Vec::new());
            }
        } else if in_package {
            if let Some(block) = blocks.last_mut() {
                block.push(line);
            }
        }
    }
    blocks
}

/// The version of every locked `package` block, one entry per block. A `[[package]]` block is read whole, so
/// the order of its lines does not matter.
fn locked_versions(lock: &str, package: &str) -> Vec<String> {
    let mut out = Vec::new();
    for block in package_blocks(lock) {
        let named = block
            .iter()
            .any(|l| lock_value(l, "name").map(canon) == Some(canon(package)));
        if !named {
            continue;
        }
        match block.iter().find_map(|l| lock_value(l, "version")) {
            Some(v) => out.push(v.to_string()),
            None => out.push("<no version line>".to_string()),
        };
    }
    out
}

/// TOOLCHAIN-003 and TOOLCHAIN-004 for the lockfile.
fn lock_problems(lock: &str, version: &str) -> Vec<String> {
    let mut out = Vec::new();
    for package in LOCKED_ONCE {
        let found = locked_versions(lock, package);
        if found != [version] {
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

/// `cargo metadata --no-deps` for this workspace: declarations only, no network.
fn workspace_metadata() -> serde_json::Value {
    let out = assert_cmd::Command::new(env!("CARGO"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args([
            "metadata",
            "--no-deps",
            "--format-version",
            "1",
            "--offline",
        ])
        .assert()
        .success();
    serde_json::from_slice(&out.get_output().stdout).expect("cargo metadata prints JSON")
}

fn planted(deps: &str) -> serde_json::Value {
    let text = format!(r#"{{"packages":[{{"name":"p","dependencies":[{deps}]}}]}}"#);
    serde_json::from_str(&text).expect("planted metadata is JSON")
}

const REGISTRY: &str = r#""source":"registry+https://github.com/rust-lang/crates.io-index""#;

#[test]
fn test_CE_001_toolchain_repo_is_pinned_to_one_version() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let version = toolchain_version(&read(root, "contracts/TOOLCHAIN")).unwrap();
    let mut problems = metadata_problems(&workspace_metadata(), &version);
    problems.extend(lock_problems(&read(root, "Cargo.lock"), &version));
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn test_CE_001_toolchain_repo_pins_the_contract_crates() {
    let metadata = workspace_metadata();
    let named = declared(&metadata);
    for package in LOCKED_ONCE {
        assert!(
            named.contains(package),
            "no workspace package depends on {package}"
        );
    }
    let members = metadata["packages"].as_array().map_or(0, Vec::len);
    assert!(
        members >= 4,
        "cargo metadata lists {members} workspace packages"
    );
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
    let dep = |name: &str, req: &str| format!(r#"{{"name":"{name}","req":"{req}",{REGISTRY}}}"#);
    let exact = planted(&dep("aprender-contracts", "=0.82.0"));
    assert!(metadata_problems(&exact, v).is_empty());
    for req in [
        "^0.82.0",
        "0.82.0",
        "=0.81.0",
        "*",
        ">=0.82.0",
        "=0.82.0, <1",
    ] {
        let loose = planted(&dep("aprender-contracts-macros", req));
        assert_eq!(metadata_problems(&loose, v).len(), 1, "req {req}");
    }
    let renamed = planted(&format!(
        r#"{{"name":"aprender-core","rename":"aprender","req":"^0.82",{REGISTRY}}}"#
    ));
    assert_eq!(metadata_problems(&renamed, v).len(), 1);
    let unrelated = planted(&dep("serde", "^1"));
    assert!(metadata_problems(&unrelated, v).is_empty());
    let both = planted(&format!(
        "{},{}",
        dep("aprender-core", "^0.75"),
        dep("aprender-train", "^0.76")
    ));
    assert_eq!(metadata_problems(&both, v).len(), 2);
}

#[test]
fn test_CE_001_toolchain_planted_path_family_dependency_is_reported() {
    let v = "0.82.0";
    let path =
        planted(r#"{"name":"aprender-contracts","req":"=0.82.0","source":null,"path":"/x"}"#);
    assert_eq!(metadata_problems(&path, v).len(), 1);
    let no_source = planted(r#"{"name":"aprender-contracts","req":"=0.82.0"}"#);
    assert_eq!(metadata_problems(&no_source, v).len(), 1);
}

#[test]
fn test_CE_001_toolchain_planted_malformed_metadata_is_reported() {
    let v = "0.82.0";
    assert_eq!(metadata_problems(&serde_json::json!({}), v).len(), 1);
    assert_eq!(
        metadata_problems(&serde_json::json!({"packages": []}), v).len(),
        1
    );
    let no_deps = serde_json::json!({"packages": [{"name": "p"}]});
    assert_eq!(metadata_problems(&no_deps, v).len(), 1);
}

#[test]
fn test_CE_001_toolchain_planted_facade_is_reported() {
    let facade = planted(&format!(
        r#"{{"name":"provable-contracts","req":"^0.4",{REGISTRY}}}"#
    ));
    assert_eq!(metadata_problems(&facade, "0.82.0").len(), 1);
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

#[test]
fn test_CE_001_toolchain_lock_block_line_order_does_not_matter() {
    let facade =
        "[[package]]\nname = \"provable-contracts\"\nsource = \"registry\"\nversion = \"0.4.0\"\n";
    assert_eq!(
        locked_versions(facade, "provable-contracts"),
        vec!["0.4.0".to_string()]
    );
    let reordered = "[[package]]\nversion = \"0.75.3\"\nname = \"aprender-contracts\"\n";
    assert_eq!(
        locked_versions(reordered, "aprender-contracts"),
        vec!["0.75.3".to_string()]
    );
    let dependent = "[[package]]\nname = \"other\"\nversion = \"1.0.0\"\ndependencies = [\n \"aprender-contracts\",\n]\n";
    assert!(locked_versions(dependent, "aprender-contracts").is_empty());
    let unversioned = "[[package]]\nname = \"aprender-contracts\"\n";
    assert_eq!(locked_versions(unversioned, "aprender-contracts").len(), 1);
    assert_eq!(lock_value("name = \"a\"", "name"), Some("a"));
    assert_eq!(lock_value("names = \"a\"", "name"), None);
    assert_eq!(lock_value(" \"name = x\",", "name"), None);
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

// Review round 1 on PR #1242 (lane 2 notes 5, 7, 8, 9).

#[test]
fn test_CE_001_toolchain_duplicate_locked_package_is_reported() {
    let twice = "[[package]]\nname = \"aprender-contracts\"\nversion = \"0.82.0\"\n\n\
                 [[package]]\nname = \"aprender-contracts\"\nversion = \"0.82.0\"\nsource = \"git+x\"\n\n\
                 [[package]]\nname = \"aprender-contracts-macros\"\nversion = \"0.82.0\"\n";
    assert_eq!(lock_problems(twice, "0.82.0").len(), 1);
}

#[test]
fn test_CE_001_toolchain_bare_aprender_crate_is_in_the_family() {
    let bare = planted(&format!(
        r#"{{"name":"aprender","req":"^0.75",{REGISTRY}}}"#
    ));
    assert_eq!(metadata_problems(&bare, "0.82.0").len(), 1);
    let other = planted(&format!(r#"{{"name":"aprenderx","req":"^1",{REGISTRY}}}"#));
    assert!(metadata_problems(&other, "0.82.0").is_empty());
}

#[test]
fn test_CE_001_toolchain_file_syntax_rejects_other_shapes() {
    assert!(toolchain_version("version 0.82.0\n").is_err());
    assert!(toolchain_version("version == 0.82.0\n").is_err());
    assert!(toolchain_version("versions = 0.82.0\n").is_err());
    assert_eq!(toolchain_version("version=0.82.0\n").unwrap(), "0.82.0");
    assert_eq!(toolchain_version("version  =  0.82.0\n").unwrap(), "0.82.0");
}

#[test]
fn test_CE_001_toolchain_make_names_a_missing_pv() {
    let dir = tempfile::tempdir().unwrap();
    let out = make_toolchain_check(&dir.path().join("absent-pv")).failure();
    let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
    assert!(
        stderr.contains("absent-pv") && stderr.contains("not installed"),
        "{stderr}"
    );
}

// Review round 2 on PR #1242 (lanes at 6d15130).

#[test]
fn test_CE_001_toolchain_planted_git_or_other_registry_family_dependency_is_reported() {
    let v = "0.82.0";
    for source in [
        "git+https://github.com/paiml/aprender",
        "git+https://github.com/paiml/aprender?tag=v0.82.0#0123abc",
        "registry+https://example.com/index",
        "sparse+https://example.com/index/",
        "",
    ] {
        let git = planted(&format!(
            r#"{{"name":"aprender-contracts","req":"=0.82.0","source":"{source}"}}"#
        ));
        assert_eq!(metadata_problems(&git, v).len(), 1, "source {source:?}");
    }
    let number = planted(r#"{"name":"aprender-contracts","req":"=0.82.0","source":7}"#);
    assert_eq!(metadata_problems(&number, v).len(), 1);
    let unrelated = planted(r#"{"name":"serde","req":"^1","source":"git+https://x/y"}"#);
    assert!(metadata_problems(&unrelated, v).is_empty());
}

/// Run the Makefile reader over `text` with a pv that prints `pv_version`.
fn make_reads(text: &str, pv_version: &str) -> bool {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("TOOLCHAIN");
    std::fs::write(&file, text).unwrap();
    assert_cmd::Command::new("make")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .arg("--no-print-directory")
        .arg("contracts-toolchain")
        .arg(format!("PV={}", fake_pv(dir.path(), pv_version).display()))
        .arg(format!("TOOLCHAIN_FILE={}", file.display()))
        .ok()
        .is_ok()
}

#[test]
fn test_CE_001_toolchain_makefile_and_test_readers_agree_on_planted_files() {
    let accepted = [
        "version = 0.82.0\n",
        "version=0.82.0\n",
        "version  =  0.82.0\n",
        "# note\n\nversion = 0.82.0\n",
        "version = 0.82.0",
        "version = 10.0.123\n",
    ];
    for text in accepted {
        let v = toolchain_version(text).unwrap_or_else(|e| panic!("{text:?}: {e}"));
        assert!(make_reads(text, &v), "make refuses {text:?}");
        assert!(!make_reads(text, "0.0.1"), "make ignores pv for {text:?}");
    }
    let refused = [
        "",
        "# only a comment\n",
        "version = 0.82.0\n  version = 0.83.0\n",
        "version = 0.82.0\nversion = 0.83.0\n",
        "version = 0.82.0\nversion = 0.82.0\n",
        "version = 0.82.0\nother = 1\n",
        "  version = 0.82.0\n",
        "version\t= 0.82.0\n",
        "version = 0.82.0 \n",
        "version = 0.82.0\r\n",
        "version = 0.82\n",
        "version = 0.82.0.1\n",
        "version = v0.82.0\n",
        "version = 0.82.0-rc1\n",
        "version == 0.82.0\n",
        "version 0.82.0\n",
        "versions = 0.82.0\n",
        " # indented comment\nversion = 0.82.0\n",
        "version = 0.82.0\n \n",
        "version = 0.82.0\n\0",
        "version = 0.82.0\n\0\n",
        "# x\n\0\nversion = 0.82.0\n",
        "version = 0.82.0\n\n\0",
        "version = 0.82.0\0\n",
        "\0version = 0.82.0\n",
        "version = 0.82.0\n\x01\n",
        "version = 0.82.0\n\x0c\n",
        "\u{feff}version = 0.82.0\n",
        "version = 0.82.0\n\u{a0}\n",
    ];
    for text in refused {
        assert!(toolchain_version(text).is_err(), "test accepts {text:?}");
        for pv in ["0.82.0", "0.83.0", "0.82", ""] {
            assert!(
                !make_reads(text, pv),
                "make accepts {text:?} with pv {pv:?}"
            );
        }
    }
}

// Review round 3 on PR #1242 (lane 2 at cd2189f).

#[test]
fn test_CE_001_toolchain_planted_facade_alias_and_underscore_name_are_reported() {
    let v = "0.82.0";
    let alias = planted(&format!(
        r#"{{"name":"aprender-contracts","req":"=0.82.0","rename":"provable-contracts",{REGISTRY}}}"#
    ));
    assert_eq!(metadata_problems(&alias, v).len(), 1);
    let alias_underscore = planted(&format!(
        r#"{{"name":"aprender-contracts","req":"=0.82.0","rename":"provable_contracts",{REGISTRY}}}"#
    ));
    assert_eq!(metadata_problems(&alias_underscore, v).len(), 1);
    let underscore = planted(&format!(
        r#"{{"name":"aprender_core","req":"^0.75",{REGISTRY}}}"#
    ));
    assert_eq!(metadata_problems(&underscore, v).len(), 1);
    let facade_underscore = planted(&format!(
        r#"{{"name":"provable_contracts","req":"^0.4",{REGISTRY}}}"#
    ));
    assert_eq!(metadata_problems(&facade_underscore, v).len(), 1);
    let plain_rename = planted(&format!(
        r#"{{"name":"aprender-train","req":"=0.82.0","rename":"entrenar",{REGISTRY}}}"#
    ));
    assert!(metadata_problems(&plain_rename, v).is_empty());
    let null_rename = planted(&format!(
        r#"{{"name":"aprender-core","req":"=0.82.0","rename":null,{REGISTRY}}}"#
    ));
    assert!(metadata_problems(&null_rename, v).is_empty());
}

#[test]
fn test_CE_001_toolchain_make_refuses_a_pv_whose_version_command_fails() {
    use std::os::unix::fs::PermissionsExt;
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let version = toolchain_version(&read(root, "contracts/TOOLCHAIN")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let pv = dir.path().join("pv");
    let body = format!(
        "#!/bin/sh\necho 'pv {version} (test) (aprender provable-contracts verifier)'\nexit 1\n"
    );
    std::fs::write(&pv, body).unwrap();
    std::fs::set_permissions(&pv, std::fs::Permissions::from_mode(0o755)).unwrap();
    make_toolchain_check(&pv).failure();
}

// Review round 4 on PR #1242 (lane 2 at 9fd61cb): one spelling of a crate
// name. `-`/`_` and letter case do not make a different crate.

#[test]
fn test_CE_001_toolchain_planted_case_variant_names_are_reported() {
    let v = "0.82.0";
    for (name, req) in [
        ("Aprender-Contracts", "^0.82"),
        ("APRENDER_CORE", "^0.82"),
        ("Aprender", "*"),
        ("Provable-Contracts", "=0.82.0"),
        ("PROVABLE_CONTRACTS", "=0.82.0"),
    ] {
        let m = planted(&format!(r#"{{"name":"{name}","req":"{req}",{REGISTRY}}}"#));
        assert_eq!(metadata_problems(&m, v).len(), 1, "{name}");
    }
    let alias = planted(&format!(
        r#"{{"name":"serde","req":"^1","rename":"Provable_Contracts",{REGISTRY}}}"#
    ));
    assert_eq!(metadata_problems(&alias, v).len(), 1);
}

#[test]
fn test_CE_001_toolchain_lock_reads_one_spelling_of_a_name() {
    let block = |name: &str, version: &str| {
        format!("[[package]]\nname = \"{name}\"\nversion = \"{version}\"\n\n")
    };
    let good =
        block("aprender-contracts", "0.82.0") + &block("aprender-contracts-macros", "0.82.0");
    assert!(lock_problems(&good, "0.82.0").is_empty());
    for facade in [
        "provable_contracts",
        "Provable-Contracts",
        "PROVABLE_CONTRACTS",
    ] {
        let lock = good.clone() + &block(facade, "0.4.0");
        assert_eq!(lock_problems(&lock, "0.82.0").len(), 1, "{facade}");
    }
    for second in [
        "aprender_contracts",
        "Aprender-Contracts",
        "APRENDER_CONTRACTS",
    ] {
        let lock = good.clone() + &block(second, "0.75.3");
        assert_eq!(lock_problems(&lock, "0.82.0").len(), 1, "{second}");
        let same = good.clone() + &block(second, "0.82.0");
        assert_eq!(lock_problems(&same, "0.82.0").len(), 1, "{second} twice");
    }
    let macros = good.clone() + &block("aprender_contracts_macros", "0.75.3");
    assert_eq!(lock_problems(&macros, "0.82.0").len(), 1);
    let only_underscore =
        block("aprender_contracts", "0.82.0") + &block("Aprender-Contracts-Macros", "0.82.0");
    assert!(lock_problems(&only_underscore, "0.82.0").is_empty());
}

// Review round 5 on PR #1242 (lane 2 at 584ef0d).

#[test]
fn test_CE_001_toolchain_lock_reads_only_package_tables() {
    let macros = "[[package]]\nname = \"aprender-contracts-macros\"\nversion = \"0.82.0\"\n\n";
    // cargo writes an unused `[patch]` entry as a trailing `[[patch.unused]]` table.
    let unused = "[[patch.unused]]\nname = \"aprender-contracts\"\nversion = \"0.75.3\"\n";
    let problems = lock_problems(&format!("{macros}{unused}"), "0.82.0");
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("`aprender-contracts` locked at []"));

    let core = "[[package]]\nname = \"aprender-contracts\"\nversion = \"0.82.0\"\n\n";
    assert!(lock_problems(&format!("{core}{macros}{unused}"), "0.82.0").is_empty());
    let metadata = "[metadata]\nname = \"provable-contracts\"\nversion = \"0.4.0\"\n";
    assert!(lock_problems(&format!("{core}{macros}{metadata}"), "0.82.0").is_empty());
    // A table between two package blocks ends the first and hides nothing in the second.
    let facade = "[[package]]\nname = \"provable-contracts\"\nversion = \"0.4.0\"\n";
    let lock = format!("{core}{macros}{unused}\n{facade}");
    assert_eq!(lock_problems(&lock, "0.82.0").len(), 1);
}

#[test]
fn test_CE_001_toolchain_planted_facade_workspace_package_is_reported() {
    for name in [
        "provable-contracts",
        "provable_contracts",
        "Provable-Contracts",
    ] {
        let text = format!(r#"{{"packages":[{{"name":"{name}","dependencies":[]}}]}}"#);
        let metadata: serde_json::Value = serde_json::from_str(&text).unwrap();
        let problems = metadata_problems(&metadata, "0.82.0");
        assert_eq!(problems.len(), 1, "{name}: {problems:?}");
        assert!(problems[0].contains("workspace package"), "{problems:?}");
    }
    assert!(metadata_problems(&planted(""), "0.82.0").is_empty());
}
