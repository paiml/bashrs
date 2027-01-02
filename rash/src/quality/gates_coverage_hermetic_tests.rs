//! #1508: the coverage gate's tests never start the real `cargo llvm-cov`.
//! A stub `cargo` stands in, so no recursive test/coverage run is spawned.

use super::*;

fn stub_cargo(dir: &std::path::Path, body: &str) -> String {
    let path = dir.join("cargo");
    crate::testing::exec_stub::write_exec_stub(&path, body);
    path.to_string_lossy().into_owned()
}

fn gate() -> QualityGate {
    QualityGate::with_defaults()
}

#[test]
fn test_coverage_gate_stub_passes_and_passes_min_threshold() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let log = dir.path().join("args.log");
    let cargo = stub_cargo(
        dir.path(),
        &format!("#!/bin/sh\necho \"$*\" >> '{}'\nexit 0\n", log.display()),
    );
    let (passed, msg, metrics, violations) = gate().run_coverage_gate_with(&cargo);
    assert!(passed, "expected pass, got: {msg}");
    assert!(msg.contains("passed"), "unexpected message: {msg}");
    assert_eq!(metrics.get("target"), Some(&85.0));
    assert!(violations.is_empty());
    let recorded = std::fs::read_to_string(&log).expect("read stub log");
    let lines: Vec<&str> = recorded.lines().collect();
    assert_eq!(
        lines,
        vec!["llvm-cov --version", "llvm-cov --fail-under-lines 85"]
    );
}

#[test]
fn test_coverage_gate_stub_below_threshold_fails() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let cargo = stub_cargo(
        dir.path(),
        "#!/bin/sh\nif [ \"$2\" = \"--version\" ]; then exit 0; fi\nexit 1\n",
    );
    let (passed, msg, metrics, violations) = gate().run_coverage_gate_with(&cargo);
    assert!(!passed);
    assert!(msg.contains("failed"), "unexpected message: {msg}");
    assert_eq!(metrics.get("target"), Some(&85.0));
    assert_eq!(violations.len(), 1);
    assert_eq!(violations[0].severity, ViolationSeverity::Error);
}

#[test]
fn test_coverage_gate_probe_missing_subcommand_fails_closed() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let marker = dir.path().join("ran-check");
    let cargo = stub_cargo(
        dir.path(),
        &format!(
            "#!/bin/sh\nif [ \"$2\" = \"--version\" ]; then exit 101; fi\ntouch '{}'\nexit 0\n",
            marker.display()
        ),
    );
    let (passed, msg, _, violations) = gate().run_coverage_gate_with(&cargo);
    assert!(!passed, "unmeasured coverage gate must not pass");
    assert!(msg.contains("not installed"), "unexpected message: {msg}");
    assert!(!violations.is_empty());
    assert!(
        !marker.exists(),
        "must not invoke --fail-under-lines when --version probe failed"
    );
}

#[test]
fn test_coverage_gate_missing_cargo_fails_closed() {
    let (passed, msg, _, violations) =
        gate().run_coverage_gate_with("/nonexistent/no-such-cargo-1508");
    assert!(!passed, "missing cargo binary must not pass coverage gate");
    assert!(msg.contains("not installed"), "unexpected message: {msg}");
    assert!(!violations.is_empty());
}

#[test]
fn test_coverage_gate_default_path_never_spawns_real_cargo_and_fails_closed() {
    assert_eq!(coverage_cargo(), "/nonexistent/hermetic-cargo-1508");
    let result = gate().run_gate("coverage");
    assert!(!result.passed);
    assert!(
        result.message.contains("not installed"),
        "{}",
        result.message
    );
    assert!(!result.violations.is_empty());
}

#[test]
fn test_coverage_gate_disabled_does_not_spawn() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let marker = dir.path().join("ran");
    let cargo = stub_cargo(
        dir.path(),
        &format!("#!/bin/sh\ntouch '{}'\nexit 1\n", marker.display()),
    );
    let mut config = GateConfig::default();
    config.gates.check_coverage = false;
    let (passed, msg, _, violations) = QualityGate::new(config).run_coverage_gate_with(&cargo);
    assert!(passed && msg.contains("disabled"));
    assert!(violations.is_empty());
    assert!(!marker.exists());
}
