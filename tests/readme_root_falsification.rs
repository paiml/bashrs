//! FALSIFY-RDM-001 and FALSIFY-RDM-002 of `contracts/readme-root.yaml`, in process.
//!
//! `tests/readme-shape-falsifier.sh` plants the same defects against the installed
//! `pv-readme` binary; `ci / test` cannot run it (no such binary there). These tests
//! call the same check, `aprender_contracts_cli::readme_cmd::violations`, on text held
//! in memory: no file is written, nothing depends on the working directory.
#![allow(non_snake_case, clippy::unwrap_used, clippy::expect_used)]

use aprender_contracts_cli::readme_cmd::{plant_fires, readme_shapes, violations};
use std::path::PathBuf;

fn contracts() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("contracts")
}

fn readme() -> String {
    std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("README.md")).unwrap()
}

fn faults(text: &str) -> Vec<String> {
    let shapes = readme_shapes(&contracts()).expect("the readme:Readme shapes");
    assert!(
        plant_fires(&shapes),
        "a bare readme:Readme must violate the shapes"
    );
    violations(text, "README.md", &contracts(), &shapes)
}

#[test]
fn falsify_RDM_001_an_unrun_bash_claim_is_refused_and_a_text_fence_is_not() {
    let real = readme();
    assert_eq!(
        faults(&real),
        Vec::<String>::new(),
        "the committed README must conform first"
    );

    let cmd = "bashrs-readme-falsifier-never-run --planted";
    let claim = format!("{real}\n```bash\n{cmd}\n```\n");
    let found = faults(&claim);
    let want = format!("readme:verifiedCommand unresolved: {cmd}");
    assert!(found.iter().any(|f| f.contains(&want)), "{found:?}");

    let illustration = format!("{real}\n```text\n{cmd}\n```\n");
    assert_eq!(
        faults(&illustration),
        Vec::<String>::new(),
        "a text fence is not a claim"
    );
}

#[test]
fn falsify_RDM_002_a_readme_without_its_frontmatter_is_refused() {
    let real = readme();
    assert_eq!(
        faults(&real),
        Vec::<String>::new(),
        "the committed README must conform first"
    );

    let no_kind: String = real
        .lines()
        .filter(|line| !line.starts_with("kind:"))
        .map(|line| format!("{line}\n"))
        .collect();
    assert_ne!(no_kind, real, "the plant must change the README");
    assert!(
        !faults(&no_kind).is_empty(),
        "a README without kind: must be refused"
    );

    let body = real
        .splitn(3, "---\n")
        .nth(2)
        .expect("a README with frontmatter");
    assert_ne!(body, real);
    assert!(
        !faults(body).is_empty(),
        "a README without frontmatter must be refused"
    );
}

/// The README and the install page said 1.82 while a dependency needed 1.91 (#1412).
#[test]
fn test_1412_the_stated_rust_version_is_the_declared_one() {
    let read = |path: &str| {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(path);
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    };
    let manifest: toml::Value = toml::from_str(&read("Cargo.toml")).unwrap();
    let version = manifest["workspace"]["package"]["rust-version"].as_str();
    let version = version.expect("a rust-version");
    for (path, text) in [
        ("README.md", format!("alt=\"Rust {version}+\"")),
        ("README.md", format!("badge/rust-{version}%2B-")),
        (
            "book/src/getting-started/installation.md",
            format!("- Rust {version}+ "),
        ),
    ] {
        assert!(read(path).contains(&text), "{path} does not say {text}");
    }
    // A crate is published with what it declares or inherits itself
    for path in ["rash/Cargo.toml", "bashrs-oracle/Cargo.toml"] {
        let crate_manifest: toml::Value = toml::from_str(&read(path)).unwrap();
        let declared = &crate_manifest["package"]["rust-version"];
        assert_eq!(declared["workspace"].as_bool(), Some(true), "{path}");
    }
}
