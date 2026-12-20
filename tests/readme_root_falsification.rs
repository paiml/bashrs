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
