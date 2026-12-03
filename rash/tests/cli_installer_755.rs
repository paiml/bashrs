// Regression test for paiml/bashrs#755: `installer graph --format dot|mermaid` appended the
// execution plan to stdout, so the graph was not parseable on its own. The plan belongs on stderr.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use tempfile::TempDir;

fn graph_output(format: &str) -> std::process::Output {
    let temp_dir = TempDir::new().unwrap();
    let project_path = temp_dir.path().join("installer");
    assert_cmd::cargo_bin_cmd!("bashrs")
        .args(["installer", "init"])
        .arg(&project_path)
        .assert()
        .success();
    assert_cmd::cargo_bin_cmd!("bashrs")
        .args(["installer", "graph"])
        .arg(&project_path)
        .args(["--format", format])
        .output()
        .unwrap()
}

#[test]
fn test_755_installer_graph_dot_stdout_is_only_dot() {
    let out = graph_output("dot");
    assert!(out.status.success());
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(
        stdout.trim_end().ends_with('}'),
        "stdout must end with the graph, got:\n{stdout}"
    );
    assert!(
        !stdout.contains("Execution Plan"),
        "execution plan leaked to stdout:\n{stdout}"
    );
}

#[test]
fn test_755_installer_graph_mermaid_stdout_has_no_plan() {
    let out = graph_output("mermaid");
    assert!(out.status.success());
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(
        !stdout.contains("Execution Plan"),
        "execution plan leaked to stdout:\n{stdout}"
    );
}
