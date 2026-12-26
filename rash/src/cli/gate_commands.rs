use crate::cli::args::ReportFormat;
use crate::gate_allowlist::{check_contract, parse_allowlist};
use crate::models::{Error, Result};
use std::path::Path;

/// The allowlist every `gate build` checks against, relative to the current
/// directory (#1080). Always read: no flag, variable or default skips it.
pub(crate) const ALLOWLIST: &str = "contracts/gates/allowlist.yaml";

/// `bashrs gate build <contract> -o <script>` (#1076): validate the contract,
/// check every step against the allowlist (#1080), generate the script, and
/// write it atomically with mode 0755. Nothing is written, and nothing is left
/// behind, when the contract or the allowlist refuses.
pub(crate) fn handle_gate_build(contract: &Path, output: &Path) -> Result<()> {
    let text = std::fs::read_to_string(contract)?;
    let stem = contract
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    let refuse = |e: crate::gate_contract::ContractError| Error::CommandFailed {
        message: format!("error: {}: {e}", contract.display()),
    };
    let parsed = crate::gate_contract::parse(&text).map_err(refuse)?;
    parsed.validate(stem).map_err(refuse)?;

    let allow_path = Path::new(ALLOWLIST);
    let allow_err = |e: &dyn std::fmt::Display| Error::CommandFailed {
        message: format!("error: {}: {e}", allow_path.display()),
    };
    let list = std::fs::read_to_string(allow_path)
        .map_err(|e| allow_err(&e))
        .and_then(|t| parse_allowlist(&t).map_err(|e| allow_err(&e)))?;
    check_contract(&parsed, &list).map_err(|e| Error::CommandFailed {
        message: format!("error: {}: {e}", contract.display()),
    })?;

    let script = crate::gate_build::generate(&parsed).map_err(refuse)?;
    write_executable_atomically(output, script.as_bytes())?;
    Ok(())
}

/// Write `bytes` to a sibling temp file, mark it executable, rename over `path`.
/// The temp file is removed on every error path.
pub(super) fn write_executable_atomically(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let tmp = path.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
    let result = (|| {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o755)
            .open(&tmp)?;
        f.write_all(bytes)?;
        f.set_permissions(std::fs::Permissions::from_mode(0o755))?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// Execute quality gates based on configuration (v6.42.0)
pub(crate) fn handle_gate_command(tier: u8, report: ReportFormat) -> Result<()> {
    use crate::gates::GateConfig;

    // GH-181: Warn when --report format is not yet implemented
    if !matches!(report, ReportFormat::Human) {
        eprintln!(
            "Warning: --report {:?} is not yet implemented for gate command. Using human format.",
            report
        );
    }

    // Load gate configuration
    let config = GateConfig::load()?;

    handle_gate_command_with(tier, &config)
}

const GATES: [&str; 7] = [
    "clippy",
    "tests",
    "coverage",
    "complexity",
    "security",
    "satd",
    "mutation",
];

/// What a gate found. A gate that measured nothing says so; it does not count as passed (#1423).
#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Pass,
    Fail,
    NotChecked(String),
}

const SWITCHED_OFF: &str = "switched off in .pmat-gates.toml";

fn not_checked(reason: &str) -> Outcome {
    Outcome::NotChecked(reason.to_string())
}

/// Runs a program and takes its exit status as the result.
fn run_program(program: &str, args: &[&str]) -> Outcome {
    match std::process::Command::new(program).args(args).status() {
        Ok(status) if status.success() => Outcome::Pass,
        Ok(_) => Outcome::Fail,
        Err(e) => Outcome::NotChecked(format!("{program} cannot be started: {e}")),
    }
}

/// The gate list that `bashrs gate --tier N` runs: tier 1, 2 and 3 each have their own list, any other
/// tier has none.
fn gates_for_tier(tier: u8, tiers: &crate::gates::Tiers) -> Option<&Vec<String>> {
    match tier {
        1 => Some(&tiers.tier1_gates),
        2 => Some(&tiers.tier2_gates),
        3 => Some(&tiers.tier3_gates),
        _ => None,
    }
}

/// PMAT-257: body of `handle_gate_command`, split so a test can pass a
/// caller-supplied `GateConfig` instead of loading `.pmat-gates.toml` from
/// the repository (which `GateConfig::load()` searches for from `cwd`).
pub(crate) fn handle_gate_command_with(tier: u8, config: &crate::gates::GateConfig) -> Result<()> {
    // Determine which gates to run based on tier
    let Some(gates_to_run) = gates_for_tier(tier, &config.tiers) else {
        return Err(Error::Validation(format!(
            "Invalid tier: {}. Must be 1, 2, or 3.",
            tier
        )));
    };

    let unknown: Vec<&str> = gates_to_run
        .iter()
        .map(String::as_str)
        .filter(|gate| !GATES.contains(gate))
        .collect();
    if !unknown.is_empty() {
        return Err(Error::Validation(format!(
            "tier {tier} names a gate that does not exist: {}. The gates are {}",
            unknown.join(", "),
            GATES.join(", ")
        )));
    }

    // GH-181: Status headers go to stderr to avoid contaminating structured output
    eprintln!("Executing Tier {} Quality Gates...", tier);
    eprintln!("Gates enabled: {}", gates_to_run.join(", "));
    eprintln!("----------------------------------------");

    let mut failures = Vec::new();
    let mut not_checked = Vec::new();

    for gate in gates_to_run {
        eprint!("Checking {}... ", gate);
        // Flush stderr to show progress
        use std::io::Write;
        let _ = std::io::stderr().flush();

        let outcome = match gate.as_str() {
            "clippy" => run_clippy_gate(config),
            "tests" => run_tests_gate(config),
            "coverage" => run_coverage_gate(config),
            "complexity" => run_complexity_gate(config),
            "security" => run_security_gate(config),
            "satd" => run_satd_gate(config),
            _ => run_mutation_gate(config),
        };

        match outcome {
            Outcome::Pass => eprintln!("✅ PASS"),
            Outcome::Fail => {
                eprintln!("❌ FAIL");
                failures.push(gate.clone());
            }
            Outcome::NotChecked(reason) => {
                eprintln!("⚠️  NOT CHECKED: {reason}");
                not_checked.push(gate.clone());
            }
        }
    }

    eprintln!("----------------------------------------");

    if !not_checked.is_empty() {
        eprintln!("⚠️  Not checked: {}", not_checked.join(", "));
    }
    if failures.is_empty() {
        if not_checked.len() < gates_to_run.len() || gates_to_run.is_empty() {
            eprintln!("✅ Tier {} Gates Passed!", tier);
        } else {
            eprintln!("⚠️  Tier {tier}: no gate was checked");
        }
        Ok(())
    } else {
        eprintln!("❌ Tier {} Gates Failed: {}", tier, failures.join(", "));
        // Exit with error code
        std::process::exit(1);
    }
}

fn run_clippy_gate(config: &crate::gates::GateConfig) -> Outcome {
    if config.gates.clippy_strict {
        run_program("cargo", &["clippy", "--", "-D", "warnings"])
    } else {
        run_program("cargo", &["clippy"])
    }
}

fn run_tests_gate(config: &crate::gates::GateConfig) -> Outcome {
    // GH-181: Use test_timeout from config to bound test execution
    let timeout_secs = config.gates.test_timeout;

    let mut child = match std::process::Command::new("cargo").arg("test").spawn() {
        Ok(c) => c,
        Err(e) => return Outcome::NotChecked(format!("cargo cannot be started: {e}")),
    };

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(timeout_secs);
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Outcome::Pass,
            Ok(Some(_)) => return Outcome::Fail,
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    eprintln!("(tests exceeded {}s timeout) ", timeout_secs);
                    return Outcome::Fail;
                }
                std::thread::sleep(std::time::Duration::from_millis(250));
            }
            Err(_) => return Outcome::Fail,
        }
    }
}

fn run_coverage_gate(config: &crate::gates::GateConfig) -> Outcome {
    if !config.gates.check_coverage {
        return not_checked(SWITCHED_OFF);
    }
    let version = std::process::Command::new("cargo")
        .args(["llvm-cov", "--version"])
        .output();
    if !version.is_ok_and(|output| output.status.success()) {
        return not_checked("cargo-llvm-cov is not installed");
    }
    let minimum = config.gates.min_coverage.to_string();
    run_program("cargo", &["llvm-cov", "--fail-under-lines", &minimum])
}

fn run_complexity_gate(config: &crate::gates::GateConfig) -> Outcome {
    if !config.gates.check_complexity {
        return not_checked(SWITCHED_OFF);
    }
    // GH-181: Use max_complexity from config instead of always returning true
    let maximum = config.gates.max_complexity.to_string();
    run_program(
        "pmat",
        &[
            "analyze",
            "complexity",
            "--fail-on-violation",
            "--max-cyclomatic",
            &maximum,
        ],
    )
}

/// What `cargo deny check` did, as three outcomes rather than two
/// (PMAT-266). The old code had `Ok(status)` and `Err(_)`, and `Err` is
/// returned only when the `cargo` BINARY cannot be spawned. A runner with
/// cargo but without cargo-deny takes the `Ok` arm with exit 101 and
/// `error: no such command: `deny``, which read as "the security gate found
/// violations" -- a gate failure reported for a check that never ran. The
/// nightly full gate added in v7.4.0 hit exactly that (run 34689967236).
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum DenyOutcome {
    /// cargo-deny is not installed (or cargo itself is missing): nothing was
    /// measured, and the caller says so rather than passing or failing silently.
    Absent,
    /// cargo deny ran and reported no violations.
    Clean,
    /// cargo deny ran and reported violations.
    Violations,
}

/// Run `cargo deny check` and classify the result.
///
/// `probe` runs `cargo deny --version`, whose only job is to tell an absent
/// subcommand from a failing check: it exits 0 when cargo-deny is installed
/// and non-zero (or fails to spawn) when it is not. Separate from the check
/// itself so the absence is decided before any policy result is read.
pub(crate) fn cargo_deny_outcome(cargo: &str) -> DenyOutcome {
    let probe = std::process::Command::new(cargo)
        .args(["deny", "--version"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    // The probe succeeded a moment ago, so a spawn failure of the check is not "not installed";
    // it is unmeasured, and unmeasured is not a pass (see `classify_deny`).
    classify_deny(matches!(probe, Ok(s) if s.success()), || {
        std::process::Command::new(cargo)
            .args(["deny", "check"])
            .status()
            .ok()
            .map(|s| s.success())
    })
}

/// Decide what `cargo deny check` did from the two things that were observed.
///
/// `probe_installed` is whether `cargo deny --version` succeeded. `check` runs the policy check and
/// reports `Some(success)` when it was spawned and `None` when it could not be; it is called only
/// when the probe succeeded, so a missing tool is decided before any policy result is read.
/// A check that could not be spawned is a violation, never a pass: unmeasured is not clean.
fn classify_deny(probe_installed: bool, check: impl FnOnce() -> Option<bool>) -> DenyOutcome {
    if !probe_installed {
        return DenyOutcome::Absent;
    }
    match check() {
        Some(true) => DenyOutcome::Clean,
        Some(false) | None => DenyOutcome::Violations,
    }
}

fn run_security_gate(config: &crate::gates::GateConfig) -> Outcome {
    run_security_gate_with(config, "cargo")
}

/// Test seam: `cargo` names the binary used for `cargo deny check`.
fn run_security_gate_with(config: &crate::gates::GateConfig, cargo: &str) -> Outcome {
    // GH-181: Respect security gate config (enabled flag, max_unsafe_blocks)
    if let Some(ref security) = config.gates.security {
        if !security.enabled {
            return not_checked(SWITCHED_OFF);
        }
    }

    match cargo_deny_outcome(cargo) {
        DenyOutcome::Clean => Outcome::Pass,
        DenyOutcome::Violations => Outcome::Fail,
        DenyOutcome::Absent => not_checked("cargo-deny is not installed"),
    }
}

fn run_satd_gate(config: &crate::gates::GateConfig) -> Outcome {
    match &config.gates.satd {
        Some(satd) if satd.enabled => {
            not_checked("bashrs cannot count these comments yet; `pmat analyze satd` can")
        }
        _ => not_checked(SWITCHED_OFF),
    }
}

fn run_mutation_gate(config: &crate::gates::GateConfig) -> Outcome {
    match &config.gates.mutation {
        Some(mutation) if mutation.enabled => {
            let minimum = mutation.min_score.to_string();
            run_program("cargo", &["mutants", "--score", &minimum])
        }
        _ => not_checked(SWITCHED_OFF),
    }
}

// PMAT-257: coverage for `bashrs gate`. `handle_gate_command` always shells
// out to `GateConfig::load()`, which walks up from `cwd` looking for
// `.pmat-gates.toml` -- not injectable and dependent on the repository's own
// config. It was split into `handle_gate_command_with(tier, &config)`, which
// takes a caller-built `GateConfig` directly.
//
// `run_clippy_gate` and `run_tests_gate` always spawn a real `cargo clippy`
// / `cargo test` subprocess (no "disabled" branch to short-circuit them), so
// they are intentionally NOT exercised here -- doing so would shell out to
// cargo from within a unit test. Likewise the "enabled" branches of
// `run_coverage_gate`, `run_complexity_gate`, `run_security_gate`, and
// `run_mutation_gate` spawn `cargo llvm-cov` / `pmat` / `cargo deny` /
// `cargo mutants` respectively and are left uncovered; only their
// config-disabled early-return branches are exercised. `run_satd_gate` never
// spawns a subprocess in any branch, so all of its branches are covered.
#[cfg(test)]
mod pmat257_cov_tests {
    use super::*;
    use crate::gates::{GateConfig, Gates, MutationGate, SatdGate, SecurityGate, Tiers};

    fn disabled_gates() -> Gates {
        Gates {
            run_clippy: false,
            clippy_strict: false,
            run_tests: false,
            test_timeout: 1,
            check_coverage: false,
            min_coverage: 80.0,
            check_complexity: false,
            max_complexity: 10,
            satd: None,
            mutation: None,
            // Disabled, not absent: an absent security config runs the real
            // `cargo deny check`, which no unit test may spawn.
            security: Some(SecurityGate {
                enabled: false,
                max_unsafe_blocks: 0,
            }),
        }
    }

    fn config_with_tiers(tiers: Tiers) -> GateConfig {
        GateConfig {
            metadata: None,
            gates: disabled_gates(),
            tiers,
        }
    }

    #[test]
    fn test_PMAT257_cov_handle_gate_command_with_invalid_tier_is_an_error() {
        let config = config_with_tiers(Tiers::default());
        let err = handle_gate_command_with(0, &config).unwrap_err();
        assert!(format!("{err:?}").contains("Invalid tier"));

        let err = handle_gate_command_with(4, &config).unwrap_err();
        assert!(format!("{err:?}").contains("Invalid tier"));
    }

    #[test]
    fn test_PMAT257_cov_handle_gate_command_with_empty_tier_passes() {
        let config = config_with_tiers(Tiers::default());
        assert!(handle_gate_command_with(1, &config).is_ok());
        assert!(handle_gate_command_with(2, &config).is_ok());
        assert!(handle_gate_command_with(3, &config).is_ok());
    }

    #[test]
    fn test_1423_a_tier_with_an_unknown_gate_is_refused() {
        let tiers = Tiers {
            tier1_gates: vec!["frobnicate".to_string()],
            ..Default::default()
        };
        let config = config_with_tiers(tiers);
        let error = handle_gate_command_with(1, &config).unwrap_err();
        assert!(error.to_string().contains("frobnicate"), "{error}");
    }

    #[test]
    fn test_1423_a_program_that_cannot_be_started_checks_nothing() {
        assert!(matches!(
            run_program("no-such-program-1423", &[]),
            Outcome::NotChecked(_)
        ));
        assert_eq!(run_program("true", &[]), Outcome::Pass);
        assert_eq!(run_program("false", &[]), Outcome::Fail);
    }

    #[test]
    fn test_PMAT257_cov_handle_gate_command_with_disabled_gates_all_pass() {
        // Every branch is explicitly disabled (security needs an explicit
        // `enabled: false`; `None` would spawn the real `cargo deny`), so
        // none of them spawns a subprocess.
        let tiers = Tiers {
            tier1_gates: vec![
                "coverage".to_string(),
                "complexity".to_string(),
                "security".to_string(),
                "satd".to_string(),
                "mutation".to_string(),
            ],
            ..Default::default()
        };
        let mut config = config_with_tiers(tiers);
        config.gates.security = Some(SecurityGate {
            enabled: false,
            max_unsafe_blocks: 0,
        });
        assert!(handle_gate_command_with(1, &config).is_ok());
    }

    #[test]
    fn test_PMAT257_cov_run_coverage_gate_disabled_short_circuits() {
        let config = config_with_tiers(Tiers::default());
        assert!(matches!(run_coverage_gate(&config), Outcome::NotChecked(_)));
    }

    #[test]
    fn test_PMAT257_cov_run_complexity_gate_disabled_short_circuits() {
        let config = config_with_tiers(Tiers::default());
        assert!(matches!(
            run_complexity_gate(&config),
            Outcome::NotChecked(_)
        ));
    }

    /// PMAT-266: a `cargo` on PATH whose `deny` subcommand does not exist
    /// is ABSENT, not a violation. Writes a stub `cargo` into a TempDir and
    /// names it directly, so the test never depends on what this machine has
    /// installed (the defect only showed on a runner without cargo-deny).
    fn stub_cargo(dir: &std::path::Path, body: &str) -> std::path::PathBuf {
        let path = dir.join("cargo");
        crate::testing::exec_stub::write_exec_stub(&path, body);
        path
    }

    #[test]
    fn test_PMAT266_cargo_deny_absent_is_not_a_violation() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        // A cargo that exists but has no `deny` subcommand, byte for byte
        // what a runner without cargo-deny prints (exit 101).
        let cargo = stub_cargo(
            dir.path(),
            "#!/bin/sh\ncase \"$1\" in deny) echo 'error: no such command: `deny`' >&2; exit 101 ;; esac\nexit 0\n",
        );
        assert_eq!(
            cargo_deny_outcome(&cargo.to_string_lossy()),
            DenyOutcome::Absent,
            "a missing subcommand must read as absent, never as violations"
        );
    }

    #[test]
    fn test_PMAT266_cargo_deny_clean_and_violations_are_told_apart() {
        let clean_dir = tempfile::TempDir::new().expect("tempdir");
        let clean = stub_cargo(
            clean_dir.path(),
            "#!/bin/sh\ncase \"$2\" in --version) echo 'cargo-deny 0.19.0'; exit 0 ;; esac\nexit 0\n",
        );
        assert_eq!(
            cargo_deny_outcome(&clean.to_string_lossy()),
            DenyOutcome::Clean
        );

        let bad_dir = tempfile::TempDir::new().expect("tempdir");
        // Installed (the --version probe succeeds) and the check fails: a
        // real advisory. This must NOT be softened into a skip.
        let bad = stub_cargo(
            bad_dir.path(),
            "#!/bin/sh\ncase \"$2\" in --version) echo 'cargo-deny 0.19.0'; exit 0 ;; esac\necho 'error[vulnerability]: RUSTSEC-0000-0000' >&2\nexit 1\n",
        );
        assert_eq!(
            cargo_deny_outcome(&bad.to_string_lossy()),
            DenyOutcome::Violations,
            "a check that ran and failed must fail the gate"
        );
    }

    #[test]
    fn test_PMAT266_cargo_that_cannot_be_spawned_is_absent() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let missing = dir.path().join("no-such-cargo");
        assert_eq!(
            cargo_deny_outcome(&missing.to_string_lossy()),
            DenyOutcome::Absent
        );
    }

    #[test]
    fn test_PMAT257_cov_run_security_gate_none_and_disabled() {
        let version_ok = "case \"$2\" in --version) exit 0 ;; esac\n";

        // `None` + a cargo-deny that passes -> true.
        let dir = tempfile::TempDir::new().expect("tempdir");
        let cargo = stub_cargo(dir.path(), &format!("#!/bin/sh\n{version_ok}exit 0\n"));
        let mut config = config_with_tiers(Tiers::default());
        config.gates.security = None;
        assert_eq!(
            run_security_gate_with(&config, &cargo.to_string_lossy()),
            Outcome::Pass
        );

        // `None` + a cargo-deny that reports violations -> false.
        let dir = tempfile::TempDir::new().expect("tempdir");
        let cargo = stub_cargo(dir.path(), &format!("#!/bin/sh\n{version_ok}exit 1\n"));
        assert_eq!(
            run_security_gate_with(&config, &cargo.to_string_lossy()),
            Outcome::Fail
        );

        // `None` + no cargo at all -> not checked.
        let dir = tempfile::TempDir::new().expect("tempdir");
        let missing = dir.path().join("no-such-cargo");
        assert!(matches!(
            run_security_gate_with(&config, &missing.to_string_lossy()),
            Outcome::NotChecked(_)
        ));

        // `Some(disabled)` -> true without spawning: the stub leaves a marker
        // if it is ever invoked.
        let dir = tempfile::TempDir::new().expect("tempdir");
        let marker = dir.path().join("spawned");
        let cargo = stub_cargo(
            dir.path(),
            &format!("#!/bin/sh\ntouch '{}'\nexit 1\n", marker.display()),
        );
        let mut config = config_with_tiers(Tiers::default());
        config.gates.security = Some(SecurityGate {
            enabled: false,
            max_unsafe_blocks: 0,
        });
        assert_eq!(
            run_security_gate_with(&config, &cargo.to_string_lossy()),
            not_checked(SWITCHED_OFF)
        );
        assert!(!marker.exists(), "disabled gate must not spawn cargo");
    }
    #[test]
    fn test_PMAT257_cov_run_satd_gate_all_branches() {
        let mut config = config_with_tiers(Tiers::default());
        // No satd config at all.
        assert!(matches!(run_satd_gate(&config), Outcome::NotChecked(_)));

        // Present but disabled.
        config.gates.satd = Some(SatdGate {
            enabled: false,
            max_count: 5,
            patterns: vec![],
        });
        assert!(matches!(run_satd_gate(&config), Outcome::NotChecked(_)));

        // Enabled with no patterns.
        config.gates.satd = Some(SatdGate {
            enabled: true,
            max_count: 5,
            patterns: vec![],
        });
        assert!(matches!(run_satd_gate(&config), Outcome::NotChecked(_)));

        // Enabled with patterns: the count is not implemented (#1423).
        config.gates.satd = Some(SatdGate {
            enabled: true,
            max_count: 5,
            patterns: vec!["TODO".to_string()],
        });
        assert!(matches!(run_satd_gate(&config), Outcome::NotChecked(_)));
    }

    #[test]
    fn test_PMAT257_cov_run_mutation_gate_none_and_disabled() {
        let mut config = config_with_tiers(Tiers::default());
        assert!(matches!(run_mutation_gate(&config), Outcome::NotChecked(_)));

        config.gates.mutation = Some(MutationGate {
            enabled: false,
            min_score: 90.0,
        });
        assert!(matches!(run_mutation_gate(&config), Outcome::NotChecked(_)));
    }
}

/// paiml/bashrs#1093: a script emitted by `gate build` goes red once the
/// contract's own falsifier patch is in place. It runs the steps of
/// `handle_gate_build` on explicit inputs. The process working directory is
/// never changed; only child processes get a `current_dir`.
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod gate_build_falsifier_tests {
    use crate::gate_allowlist::{check_contract, parse_allowlist};
    use crate::gate_build::generate;
    use crate::gate_contract::parse;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    use std::process::Command;

    /// The gate measures the byte size of NOTES.md and passes while it is at most 8 bytes.
    const CONTRACT: &str = r#"schema: gate-contract/v1
id: g
asks: Is NOTES.md at most 8 bytes?
params: []
measure:
  - {id: s, bin: m, args: ["NOTES.md"], timeout_s: 5}
extract:
  - {id: v, from: s, source: stdout, as: integer}
predicate: {id: p, left: v, op: le, right: 8}
unmeasured:
  - when: step-nonzero-exit
falsifier:
  target: NOTES.md
  patch: |
    --- a/NOTES.md
    +++ b/NOTES.md
    @@ -1 +1 @@
    -ok
    +ok ok ok ok ok ok ok
"#;

    /// The allowlist `gate build` reads from contracts/gates/allowlist.yaml (#1080).
    const ALLOWLIST: &str = "schema: gate-allowlist/v1\nbins:\n  m: {flags: []}\n";

    /// Run the script with an empty environment, a fake `m` first on PATH and a
    /// private TMPDIR, so nothing from the host reaches the measurement.
    fn run_script(script: &Path, cwd: &Path, bin: &Path, tmp: &Path) -> (String, i32) {
        let path = format!("{}:/usr/bin:/bin", bin.display());
        let out = Command::new("bash")
            .arg(script)
            .current_dir(cwd)
            .env_clear()
            .env("PATH", path)
            .env("TMPDIR", tmp)
            .output()
            .expect("bash runs the script");
        (
            String::from_utf8_lossy(&out.stdout).into_owned(),
            out.status.code().expect("script exits normally"),
        )
    }

    /// Applies the contract's falsifier patch to `target` without patch(1), which
    /// the CI image lacks. The patch must be one hunk. Its context and removed
    /// lines (the old block) must occur exactly once in the file, or the patch is
    /// refused; they are replaced by its context and added lines (the new block).
    fn apply_falsifier(target: &Path, diff: &str) -> Result<(), String> {
        let text = std::fs::read_to_string(target).map_err(|e| format!("read target: {e}"))?;
        let (mut old, mut new, mut hunks) = (String::new(), String::new(), 0);
        for line in diff.lines() {
            if line.starts_with("@@") {
                hunks += 1;
            } else if hunks == 0 || line.starts_with('\\') {
                continue; // file headers, and "\ No newline at end of file"
            } else if let Some(body) = line.strip_prefix('+') {
                new.push_str(&format!("{body}\n"));
            } else if let Some(body) = line.strip_prefix('-') {
                old.push_str(&format!("{body}\n"));
            } else {
                let body = line.strip_prefix(' ').unwrap_or(line);
                old.push_str(&format!("{body}\n"));
                new.push_str(&format!("{body}\n"));
            }
        }
        let matches = text.matches(&old).count();
        if hunks != 1 || old.is_empty() || matches != 1 {
            return Err(format!(
                "patch does not apply: {hunks} hunks, {matches} matches"
            ));
        }
        std::fs::write(target, text.replacen(&old, &new, 1))
            .map_err(|e| format!("write target: {e}"))
    }

    #[test]
    fn script_goes_red_once_the_falsifier_patch_is_in_place() {
        let d = tempfile::TempDir::new().expect("tempdir");
        let bin = d.path().join("bin");
        std::fs::create_dir(&bin).expect("bin dir");
        let m = bin.join("m");
        std::fs::write(&m, "#!/bin/sh\nwc -c <\"$1\" | tr -d ' '\n").expect("fake m");
        std::fs::set_permissions(m, std::fs::Permissions::from_mode(0o755)).expect("m mode");

        let work = d.path().join("work");
        std::fs::create_dir(&work).expect("work dir");
        std::fs::write(work.join("NOTES.md"), "ok\n").expect("NOTES.md");

        // The checks `gate build` makes, in the same order, on explicit inputs.
        let parsed = parse(CONTRACT).expect("contract parses");
        parsed.validate("g").expect("contract validates");
        let allow = parse_allowlist(ALLOWLIST).expect("allowlist parses");
        check_contract(&parsed, &allow).expect("allowlist admits every step");
        let script_text = generate(&parsed).expect("script generates");
        let script = d.path().join("g.sh");
        std::fs::write(&script, script_text).expect("script written");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
            .expect("script mode");

        // Before the falsifier: three bytes, within the limit.
        let (out, code) = run_script(&script, &work, &bin, d.path());
        assert_eq!(
            (out.as_str(), code),
            ("GATE g PASS predicate=p left=3 op=le right=8\n", 0)
        );

        // Put the contract's own falsifier patch in place. Applied in Rust, not
        // with patch(1), because the CI image has no patch program.
        let falsifier = &parsed.falsifier;
        assert_eq!(falsifier.target, "NOTES.md");
        apply_falsifier(&work.join("NOTES.md"), &falsifier.patch).expect("falsifier patch applies");
        assert_eq!(
            std::fs::read_to_string(work.join("NOTES.md")).expect("NOTES.md read"),
            "ok ok ok ok ok ok ok\n"
        );

        // With the patch in place the same script is red: a FAIL verdict, exit 1.
        let (out, code) = run_script(&script, &work, &bin, d.path());
        assert_eq!(
            (out.as_str(), code),
            ("GATE g FAIL predicate=p left=21 op=le right=8\n", 1)
        );
    }
}

#[cfg(kani)]
mod kani_proofs {
    use super::*;

    /// gates-quality-v1 "Tier 1 gates are a subset of tier 2 gates" is NOT what this proves (that is a
    /// property of the configured lists, not of the code). It proves the dispatch `bashrs gate --tier N`
    /// uses: for every `u8`, tiers 1, 2 and 3 select exactly their own list (`tier1_gates`, `tier2_gates`,
    /// `tier3_gates`, the same objects, not another tier's) and every other tier selects none, so an invalid
    /// tier can never run a gate list.
    #[kani::proof]
    fn verify_each_tier_selects_exactly_its_own_gate_list() {
        let tiers = crate::gates::Tiers::default();
        let tier: u8 = kani::any();
        match gates_for_tier(tier, &tiers) {
            Some(list) => {
                assert!(tier == 1 || tier == 2 || tier == 3);
                if tier == 1 {
                    assert!(std::ptr::eq(list, &tiers.tier1_gates));
                } else if tier == 2 {
                    assert!(std::ptr::eq(list, &tiers.tier2_gates));
                } else {
                    assert!(std::ptr::eq(list, &tiers.tier3_gates));
                }
            }
            None => assert!(tier == 0 || tier > 3),
        }
    }
}

#[cfg(kani)]
mod kani_deny_proofs {
    use super::*;
    use std::cell::Cell;

    /// dogfood-selflint-v1 (PMAT-266): a tool that is not installed is ABSENT and the check is never
    /// read; a tool that ran is judged on its result; a check that could not be spawned is a violation,
    /// never clean. Proved over every combination of probe result and check result.
    #[kani::proof]
    fn verify_absent_tool_is_not_a_verdict_and_unmeasured_is_not_clean() {
        let probe: bool = kani::any();
        let check_result: Option<bool> = kani::any();
        let called = Cell::new(false);
        let outcome = classify_deny(probe, || {
            called.set(true);
            check_result
        });
        if !probe {
            assert!(outcome == DenyOutcome::Absent);
            assert!(!called.get());
        } else {
            assert!(called.get());
            assert!(outcome != DenyOutcome::Absent);
            assert!((outcome == DenyOutcome::Clean) == (check_result == Some(true)));
        }
    }
}
