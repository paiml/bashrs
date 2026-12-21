#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]

use super::discovery::*;
use std::path::Path;

// `is_workflow_yaml` accepts a YAML file in the `.github/workflows` directory, or a
// `docker-compose*` file. A YAML file under another `.github` directory is not a workflow.

#[test]
fn test_classify_yaml_under_github_outside_workflows_is_not_workflow() {
    assert!(classify(Path::new(".github/dependabot.yml")).is_none());
    assert!(classify(Path::new(".github/labeler.yaml")).is_none());
}

#[test]
fn test_classify_workflows_dir_accepts_both_yaml_extensions() {
    assert_eq!(
        classify(Path::new(".github/workflows/lint.yml")),
        Some(ArtifactKind::Workflow)
    );
    assert_eq!(
        classify(Path::new(".github/workflows/release.yaml")),
        Some(ArtifactKind::Workflow)
    );
}

#[test]
fn test_classify_workflows_dir_rejects_non_yaml_extensions() {
    // One step past the extension rule on each side.
    assert!(classify(Path::new(".github/workflows/ci.yml.bak")).is_none());
    assert!(classify(Path::new(".github/workflows/README.md")).is_none());
}

#[test]
fn test_classify_docker_compose_prefix_boundary() {
    assert_eq!(
        classify(Path::new("docker-compose.override.yml")),
        Some(ArtifactKind::Workflow)
    );
    // One character short of the `docker-compose` prefix, and a different name.
    assert!(classify(Path::new("docker-compos.yml")).is_none());
    assert!(classify(Path::new("compose.yml")).is_none());
}
