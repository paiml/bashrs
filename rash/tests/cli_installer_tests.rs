//! CLI Integration tests for installer command
//!
//! These tests follow EXTREME TDD principles and use assert_cmd as MANDATORY per CLAUDE.md.
//! Test naming convention: test_<TASK_ID>_<feature>_<scenario>

#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
#![allow(non_snake_case)]

use assert_cmd::Command;
use predicates::prelude::*;
use std::fs;
use tempfile::TempDir;

/// Helper function to create bashrs command (MANDATORY pattern per CLAUDE.md)
fn bashrs_cmd() -> Command {
    assert_cmd::cargo_bin_cmd!("bashrs")
}

// =============================================================================
// INSTALLER_CLI_001: Init command tests
// =============================================================================

#[test]
fn test_INSTALLER_CLI_001_init_creates_project() {
    let temp_dir = TempDir::new().unwrap();
    let project_name = "test-installer";
    let project_path = temp_dir.path().join(project_name);

    bashrs_cmd()
        .arg("installer")
        .arg("init")
        .arg(&project_path)
        .assert()
        .success()
        .stdout(predicate::str::contains("Initialized installer project"))
        .stdout(predicate::str::contains("installer.toml"));

    // Verify project structure
    assert!(project_path.join("installer.toml").exists());
    assert!(project_path.join("tests").exists());
    assert!(project_path.join("tests").join("mod.rs").exists());
    assert!(project_path.join("tests").join("falsification.rs").exists());
    assert!(project_path.join("templates").exists());
}

#[test]
fn test_INSTALLER_CLI_001_init_with_description() {
    let temp_dir = TempDir::new().unwrap();
    let project_path = temp_dir.path().join("my-project");

    bashrs_cmd()
        .arg("installer")
        .arg("init")
        .arg(&project_path)
        .arg("--description")
        .arg("My custom installer")
        .assert()
        .success();

    // Verify description in installer.toml
    let content = fs::read_to_string(project_path.join("installer.toml")).unwrap();
    assert!(content.contains("My custom installer"));
}

// =============================================================================
// INSTALLER_CLI_002: Validate command tests
// =============================================================================

#[test]
fn test_INSTALLER_CLI_002_validate_valid_installer() {
    let temp_dir = TempDir::new().unwrap();
    let project_path = temp_dir.path().join("valid-installer");

    // First create a valid installer
    bashrs_cmd()
        .arg("installer")
        .arg("init")
        .arg(&project_path)
        .assert()
        .success();

    // Now validate it
    bashrs_cmd()
        .arg("installer")
        .arg("validate")
        .arg(&project_path)
        .assert()
        .success()
        .stdout(predicate::str::contains("Installer is valid"));
}

#[test]
fn test_INSTALLER_CLI_002_validate_missing_installer() {
    let temp_dir = TempDir::new().unwrap();
    let nonexistent = temp_dir.path().join("nonexistent");

    bashrs_cmd()
        .arg("installer")
        .arg("validate")
        .arg(&nonexistent)
        .assert()
        .failure();
}

#[test]
fn test_INSTALLER_CLI_002_validate_invalid_toml() {
    let temp_dir = TempDir::new().unwrap();
    let project_path = temp_dir.path();

    // Write invalid TOML
    fs::write(project_path.join("installer.toml"), "INVALID [[[").unwrap();

    bashrs_cmd()
        .arg("installer")
        .arg("validate")
        .arg(project_path)
        .assert()
        .failure();
}

// =============================================================================
// INSTALLER_CLI_003: Run command tests (dry-run mode)
// =============================================================================

#[test]
fn test_INSTALLER_CLI_003_run_dry_run() {
    let temp_dir = TempDir::new().unwrap();
    let project_path = temp_dir.path().join("installer");

    // Create installer first
    bashrs_cmd()
        .arg("installer")
        .arg("init")
        .arg(&project_path)
        .assert()
        .success();

    // Run in dry-run mode
    bashrs_cmd()
        .arg("installer")
        .arg("run")
        .arg(&project_path)
        .arg("--dry-run")
        .assert()
        .success()
        .stdout(predicate::str::contains("Dry-run mode"));
}

#[test]
fn test_INSTALLER_CLI_003_run_dry_run_diff() {
    let temp_dir = TempDir::new().unwrap();
    let project_path = temp_dir.path().join("installer");

    // Create installer first
    bashrs_cmd()
        .arg("installer")
        .arg("init")
        .arg(&project_path)
        .assert()
        .success();

    // Run in dry-run with diff
    bashrs_cmd()
        .arg("installer")
        .arg("run")
        .arg(&project_path)
        .arg("--dry-run")
        .arg("--diff")
        .assert()
        .success()
        .stdout(predicate::str::contains("Dry-Run Diff Preview"));
}

// =============================================================================
// INSTALLER_CLI_004: Graph command tests
// =============================================================================

#[test]
fn test_INSTALLER_CLI_004_graph_mermaid() {
    let temp_dir = TempDir::new().unwrap();
    let project_path = temp_dir.path().join("installer");

    // Create installer first
    bashrs_cmd()
        .arg("installer")
        .arg("init")
        .arg(&project_path)
        .assert()
        .success();

    // Generate mermaid graph
    bashrs_cmd()
        .arg("installer")
        .arg("graph")
        .arg(&project_path)
        .arg("--format")
        .arg("mermaid")
        .assert()
        .success()
        .stdout(predicate::str::contains("graph TD"));
}

#[test]
fn test_INSTALLER_CLI_004_graph_dot() {
    let temp_dir = TempDir::new().unwrap();
    let project_path = temp_dir.path().join("installer");

    // Create installer first
    bashrs_cmd()
        .arg("installer")
        .arg("init")
        .arg(&project_path)
        .assert()
        .success();

    // Generate DOT graph
    bashrs_cmd()
        .arg("installer")
        .arg("graph")
        .arg(&project_path)
        .arg("--format")
        .arg("dot")
        .assert()
        .success()
        .stdout(predicate::str::contains("digraph InstallerGraph"));
}

#[test]
fn test_INSTALLER_CLI_004_graph_json() {
    let temp_dir = TempDir::new().unwrap();
    let project_path = temp_dir.path().join("installer");

    // Create installer first
    bashrs_cmd()
        .arg("installer")
        .arg("init")
        .arg(&project_path)
        .assert()
        .success();

    // Generate JSON graph
    bashrs_cmd()
        .arg("installer")
        .arg("graph")
        .arg(&project_path)
        .arg("--format")
        .arg("json")
        .assert()
        .success()
        .stdout(predicate::str::contains("\"nodes\""));
}

// =============================================================================
// INSTALLER_CLI_005: Lock command tests
// =============================================================================

#[test]
fn test_INSTALLER_CLI_005_lock_generate() {
    let temp_dir = TempDir::new().unwrap();
    let project_path = temp_dir.path().join("installer");

    // Create installer first
    bashrs_cmd()
        .arg("installer")
        .arg("init")
        .arg(&project_path)
        .assert()
        .success();

    // Generate lockfile
    bashrs_cmd()
        .arg("installer")
        .arg("lock")
        .arg(&project_path)
        .assert()
        .success()
        .stdout(predicate::str::contains("Managing lockfile"));
}

// =============================================================================
// INSTALLER_CLI_006: Test matrix command tests
// =============================================================================

#[test]
fn test_INSTALLER_CLI_006_test_matrix() {
    let temp_dir = TempDir::new().unwrap();
    let project_path = temp_dir.path().join("installer");

    // Create installer first
    bashrs_cmd()
        .arg("installer")
        .arg("init")
        .arg(&project_path)
        .assert()
        .success();

    // #1417: this printed "PASS 2m 00s 7/7 passed" for each platform, and started none
    bashrs_cmd()
        .arg("installer")
        .arg("test")
        .arg(&project_path)
        .arg("--matrix")
        .arg("ubuntu:22.04,debian:12")
        .assert()
        .code(1)
        .stdout(predicate::str::contains("no step was run"))
        .stdout(predicate::str::contains("PASS").not())
        .stderr(predicate::str::contains(
            "nothing ran on `ubuntu:22.04,debian:12`",
        ));

    let test = ["installer", "test", "--coverage"];
    let success = bashrs_cmd()
        .args(test)
        .arg(&project_path)
        .assert()
        .success();
    success
        .stdout(predicate::str::contains("no step was run"))
        .stderr(predicate::str::contains("`--coverage` has no effect"));
}

/// #1417: both commands spoke of a captured trace, and never ran a step
#[test]
fn test_1417_a_golden_trace_says_that_no_step_was_run() {
    let folder = TempDir::new().unwrap();
    let project = folder.path().join("demo");
    let installer = |args: &[&str]| {
        let mut command = bashrs_cmd();
        command
            .arg("installer")
            .arg(args[0])
            .arg(&project)
            .args(&args[1..]);
        command.assert()
    };
    installer(&["init"]).success();
    for command in ["golden-capture", "golden-compare"] {
        let success = installer(&[command, "--trace", "a"]).success();
        success
            .stdout(predicate::str::contains("o step was run"))
            .stdout(predicate::str::contains("regression").not());
    }

    let spec = project.join("installer.toml");
    let text = std::fs::read_to_string(&spec).unwrap();
    std::fs::write(&spec, text.replace("Hello World Example Step", "Another")).unwrap();
    let failure = installer(&["golden-compare", "--trace", "a"]).code(1);
    failure.stderr(predicate::str::contains(
        "other names, interpreters or files",
    ));
}

/// Runs `installer COMMAND` in a new folder with this `installer.toml`: exit code, stdout, stderr
fn installer_in(folder: &TempDir, command: &[&str], toml: &str) -> (Option<i32>, String, String) {
    let head = "[installer]\nname = \"demo\"\nversion = \"2.5.0\"\n";
    std::fs::write(
        folder.path().join("installer.toml"),
        format!("{head}{toml}"),
    )
    .unwrap();
    let mut bashrs = bashrs_cmd();
    let output = bashrs
        .current_dir(folder.path())
        .arg("installer")
        .args(command)
        .output();
    let output = output.unwrap();
    let text = |bytes| String::from_utf8(bytes).unwrap();
    (
        output.status.code(),
        text(output.stdout),
        text(output.stderr),
    )
}

/// A step that runs `script`, and any more lines of TOML
fn step(id: &str, script: &str, more: &str) -> String {
    let head = format!("[[step]]\nid = \"{id}\"\nname = \"{id}\"\naction = \"script\"\n{more}\n");
    format!("{head}[step.script]\ncontent = '''\n{script}\n'''\n")
}

/// #1417: a failed step ended with "SUCCESS" and exit code 0
#[test]
fn test_1417_a_failed_step_fails_the_run() {
    let folder = TempDir::new().unwrap();
    let toml = step("a", "touch a", "") + &step("b", "exit 7", "") + &step("c", "touch c", "");
    let (code, stdout, stderr) = installer_in(&folder, &["run", ".", "--trace"], &toml);
    assert_eq!(code, Some(1), "{stdout}{stderr}");
    assert!(
        stderr.contains("installation failed at step `b`"),
        "{stderr}"
    );
    assert!(stdout.contains("v2.5.0 - ✗ FAILED"), "{stdout}");
    assert!(stdout.contains("b: exit status 7"), "{stdout}");
    assert!(!stdout.contains("SUCCESS"), "{stdout}");
    assert!(folder.path().join("a").exists() && !folder.path().join("c").exists());

    let record = folder.path().join(".checkpoint/checkpoint.json");
    let record: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(record).unwrap()).unwrap();
    let steps = record["steps"].as_array().unwrap().iter();
    let status: Vec<_> = steps
        .map(|step| step["status"].as_str().unwrap().to_lowercase())
        .collect();
    assert_eq!(status, ["completed", "failed", "pending"]);

    for (script, reason) in [
        ("echo a >&2; echo no >&2; exit 1", "no"),
        ("kill -9 $$", "stopped by a signal"),
    ] {
        let (code, stdout, _) = installer_in(&folder, &["run", "."], &step("b", script, ""));
        assert_eq!(code, Some(1));
        assert!(stdout.contains(&format!("✗ b: {reason}")), "{stdout}");
    }
    let missing = step("b", ":", "").replace("content", "interpreter = \"no-such-sh\"\ncontent");
    let (code, stdout, _) = installer_in(&folder, &["run", ".", "--trace"], &missing);
    assert_eq!(code, Some(1));
    assert!(
        stdout.contains("✗ b: ") && stdout.contains("no-such-sh"),
        "{stdout}"
    );
}

/// #1417: a precondition was read and never checked
#[test]
fn test_1417_a_step_does_not_run_without_its_precondition() {
    let folder = TempDir::new().unwrap();
    let run = |condition: &str| {
        let step = step(
            "a",
            "touch ran",
            &format!("preconditions = {{ {condition} }}"),
        );
        let ran = folder.path().join("ran");
        let (code, stdout, _) = installer_in(&folder, &["run", "."], &step);
        let has_run = ran.exists();
        if has_run {
            std::fs::remove_file(ran).unwrap();
        }
        (code, has_run, stdout)
    };
    for condition in [
        "file_exists = \"/no/such/file\"",
        "command_succeeds = \"false\"",
    ] {
        let (code, has_run, stdout) = run(condition);
        assert_eq!((code, has_run), (Some(1), false), "{condition}: {stdout}");
        assert!(
            stdout.contains("Precondition failed"),
            "{condition}: {stdout}"
        );
    }
    let after = "postconditions = { file_exists = \"/no/such/file\" }";
    let (code, stdout, _) = installer_in(&folder, &["run", "."], &step("a", "echo a >&2", after));
    assert_eq!(code, Some(1));
    assert!(
        stdout.contains("✗ a: File does not exist: /no/such/file"),
        "{stdout}"
    );

    for condition in ["file_exists = \"/\"", "command_succeeds = \"true\"", ""] {
        let (code, has_run, stdout) = run(condition);
        assert_eq!((code, has_run), (Some(0), true), "{condition}: {stdout}");
    }
}

/// #1417: `run` showed "Signatures: ✓" without a check, and ran a step before the one that it needs
#[test]
fn test_1417_a_run_refuses_what_it_cannot_do() {
    let folder = TempDir::new().unwrap();
    let ok = step("a", "touch ran", "");
    let needs = step("b", "touch ran", "depends_on = [\"a\"]");
    let signed = format!("[installer.security]\nrequire_signatures = true\n{ok}");
    let home = ok.replace(
        "\"script\"",
        "\"file-write\"\npath = \"~/a\"\ncontent = \"\"",
    );
    let variable = home.replace('~', "$HOME");
    let idle = |action: &str| ok.replace("\"script\"", &format!("\"{action}\""));
    let mode = step("a", "touch ran", "postconditions = { file_mode = \"755\" }");
    let verified = step(
        "a",
        "touch ran",
        "verification = { commands = [{ cmd = \"false\" }] }",
    );
    for (toml, reason) in [
        (signed, "does not check signatures yet"),
        (
            format!("{needs}{ok}"),
            "step `b` needs `a`, which does not come before it",
        ),
        (needs.clone(), "depends on unknown step"),
        (
            ok.replace("\"script\"", "\"verify\""),
            "step `a` has the action `verify`",
        ),
        (home, "does not expand `~`"),
        (variable, "does not expand `~` or `$`"),
        (String::new(), "there is no `[[step]]`"),
        (
            step("a", " ", ""),
            "step `a` has nothing to do: the action `script` needs `script`",
        ),
        (idle("apt-install"), "needs `packages`"),
        (idle("file-write"), "needs `path` and `content`"),
        (idle("user-add-to-group"), "needs `user` and `group`"),
        (
            mode,
            "step `a` has `postconditions.file_mode`, which bashrs does not check yet",
        ),
        (verified, "step `a` has `verification.commands`"),
    ] {
        for command in [
            &["run", "."][..],
            &["run", ".", "--dry-run"],
            &["validate", "."],
            &["test", "."],
        ] {
            let (code, stdout, stderr) = installer_in(&folder, command, &toml);
            assert_eq!(code, Some(1), "{command:?} {reason}: {stdout}");
            assert!(stderr.contains(reason), "{command:?} {reason}: {stderr}");
        }
    }
    let artifact = format!("[[artifact]]\nid = \"x\"\nurl = \"https://example.com/x\"\n{ok}");
    for (command, toml) in [
        (&["run", ".", "--hermetic"][..], &ok),
        (&["run", ".", "--verify-signatures"], &ok),
        (&["resume", "."], &ok),
        (&["lock", "."], &artifact),
        (&["lock", ".", "--verify"], &artifact),
    ] {
        let (code, stdout, stderr) = installer_in(&folder, command, toml);
        assert_eq!(code, Some(1), "{command:?}: {stdout}");
        assert!(stderr.contains("yet"), "{command:?}: {stderr}");
    }
    assert!(!folder.path().join("ran").exists());
    assert!(!folder.path().join("installer.lock").exists());

    let (code, stdout, stderr) = installer_in(&folder, &["run", "."], &format!("{ok}{needs}"));
    assert_eq!(code, Some(0), "{stdout}{stderr}");
    assert!(!stderr.contains("no effect"), "{stderr}");
}

/// #1417: parts of `installer.toml` that a run did not read, and did not mention
#[test]
fn test_1417_a_run_names_the_parts_without_effect() {
    let folder = TempDir::new().unwrap();
    let artifact = "[installer.requirements]\nos = [\"plan9\"]\n[installer.environment]\n\
                    [[artifact]]\nid = \"x\"\nurl = \"https://example.com/x\"\n";
    let more = "timing = { timeout = \"1s\" }\npackages = [\"a\"]\npostconditions = { file_exists = \"/\" }";
    let toml = format!("{artifact}{}{}", step("a", ":", more), step("b", ":", more));
    let toml = toml.replace("[step.script]\n", "[step.script]\nenv = { A = \"1\" }\n");
    for command in ["run", "validate", "test"] {
        let (code, stdout, stderr) = installer_in(&folder, &[command, "."], &toml);
        assert_eq!(code, Some(0), "{command}: {stdout}{stderr}");
        let parts = "`artifact`, `installer.requirements`, `step.packages`, `step.script.env`, `step.timing`\n";
        let warning = format!("warning: these parts of installer.toml have no effect: {parts}");
        assert!(stderr.contains(&warning), "{command}: {stderr}");
    }
}

/// #1417: a condition looked in the folder of the caller, and the scripts ran in that of the installer
#[test]
fn test_1417_relative_paths_are_in_the_folder_of_the_installer() {
    let folder = TempDir::new().unwrap();
    let project = folder.path().join("sub");
    std::fs::create_dir(&project).unwrap();
    let run = |toml: String| {
        std::fs::write(project.join("installer.toml"), toml).unwrap();
        let mut bashrs = bashrs_cmd();
        bashrs
            .current_dir(folder.path())
            .args(["installer", "run", "sub"])
            .assert()
    };
    let head = "[installer]\nname = \"demo\"\nversion = \"1\"\n";
    let after = "postconditions = { file_exists = \"out.txt\" }";
    std::fs::write(folder.path().join("out.txt"), "of an earlier run").unwrap();
    run(format!("{head}{}", step("a", ":", after))).code(1);
    run(format!(
        "{head}{}",
        step("a", ":", &after.replace("post", "pre"))
    ))
    .code(1);
    run(format!("{head}{}", step("a", "echo a > out.txt", after))).success();

    let write = "[[step]]\nid = \"w\"\nname = \"w\"\naction = \"file-write\"\npath = \"new/w.txt\"\ncontent = \"w\"\n";
    let read = step(
        "r",
        "test w = \"$(cat new/w.txt)\"",
        "preconditions = { file_exists = \"new/w.txt\" }",
    );
    run(format!("{head}{write}{read}")).success();
    assert!(project.join("new/w.txt").exists() && !folder.path().join("new").exists());
}

/// #1417: `run other/staging.toml` ran `other/installer.toml`
#[test]
fn test_1417_run_uses_the_file_that_it_is_given() {
    let folder = TempDir::new().unwrap();
    let head = "[installer]\nname = \"demo\"\nversion = \"1\"\n";
    let staging = format!("{head}{}", step("a", "touch staging", ""));
    std::fs::write(folder.path().join("staging.toml"), staging).unwrap();
    let run = ["run", "staging.toml", "--trace-file", "trace.json"];
    let (code, stdout, stderr) = installer_in(&folder, &run, &step("a", "touch main", ""));
    assert_eq!(code, Some(0), "{stdout}{stderr}");
    assert!(folder.path().join("staging").exists() && !folder.path().join("main").exists());
    let trace = std::fs::read_to_string(folder.path().join("trace.json")).unwrap();
    assert!(trace.contains("installer_run"), "{trace}");
}

/// #1417: without `dpkg`, each package counted as absent
#[cfg(unix)]
#[test]
fn test_1417_a_package_is_not_absent_because_nothing_can_tell() {
    let folder = TempDir::new().unwrap();
    std::os::unix::fs::symlink("/bin/sh", folder.path().join("sh")).unwrap();
    let head = "[installer]\nname = \"demo\"\nversion = \"1\"\n";
    let step = step(
        "a",
        ":",
        "postconditions = { packages_absent = [\"no-such-package\"] }",
    );
    std::fs::write(
        folder.path().join("installer.toml"),
        format!("{head}{step}"),
    )
    .unwrap();
    let run = || {
        let mut bashrs = bashrs_cmd();
        let bashrs = bashrs.current_dir(folder.path()).env("PATH", folder.path());
        bashrs.args(["installer", "run", "."]).assert()
    };
    let failure = run().code(1);
    failure.stdout(predicate::str::contains(
        "Cannot tell whether no-such-package is installed",
    ));

    // dpkg ends with 2 when it cannot tell, as for a name that no package can have
    let dpkg = folder.path().join("dpkg");
    std::fs::write(
        &dpkg,
        "#!/bin/sh\necho 'illegal package name' >&2\nexit 2\n",
    )
    .unwrap();
    let executable = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    std::fs::set_permissions(&dpkg, executable).unwrap();
    let failure = run().code(1);
    failure.stdout(predicate::str::contains(
        "is installed: illegal package name",
    ));
    std::fs::write(&dpkg, "#!/bin/sh\nexit 1\n").unwrap();
    run().success();
}

/// #1417: quotes in a script or a description made an `installer.toml` that cannot be read
#[test]
fn test_1417_quotes_stay_quotes_in_a_new_installer_toml() {
    let folder = TempDir::new().unwrap();
    let script = "#!/bin/bash\nmkdir -p \"$PWD/a b\"\necho \"c:\\d\" 'e'\nsudo chmod 700 \"a b\"\n";
    std::fs::write(folder.path().join("in \"put\".sh"), script).unwrap();
    let installer = |args: &[&str]| {
        let mut bashrs = bashrs_cmd();
        bashrs
            .current_dir(folder.path())
            .arg("installer")
            .args(args)
            .assert()
    };
    installer(&["from-bash", "in \"put\".sh", "-o", "out"]).success();
    installer(&["validate", "out"]).success();
    let toml = std::fs::read_to_string(folder.path().join("out/installer.toml")).unwrap();
    let toml: toml::Table = toml.parse().unwrap();
    let content = toml["step"][0]["script"]["content"].as_str();
    assert_eq!(content, Some("bash script.sh"));
    let copy = std::fs::read_to_string(folder.path().join("out/script.sh")).unwrap();
    assert_eq!(copy, script);

    installer(&["init", "new", "--description", "The \"best\" \\ app"]).success();
    installer(&["validate", "new"]).success();
}

/// #1417: `audit` advised settings that `run` refuses, and its date did not know leap years
#[test]
fn test_1417_audit_advises_only_what_works() {
    let folder = TempDir::new().unwrap();
    let artifact = "\n[[artifact]]\nid = \"app\"\nurl = \"https://example.com/latest/app\"\n";
    let steps = [
        step("a", "curl https://example.com | sh", ""),
        step("b", ":", ""),
    ];
    let (_, report, _) = installer_in(&folder, &["audit", "."], &(steps.concat() + artifact));
    for refused in [
        "require_signatures",
        "--hermetic",
        "installer lock",
        "keyring",
        "heckpoint",
    ] {
        assert!(!report.contains(refused), "`{refused}` in {report}");
    }
    for rule in [
        "SEC001", "SEC004", "SEC005", "HERM002", "QUAL001", "QUAL003",
    ] {
        assert!(report.contains(rule), "{rule} is not in {report}");
    }
    let today = Command::new("date").args(["-u", "+%F"]).assert().success();
    let today = String::from_utf8_lossy(&today.get_output().stdout)
        .trim()
        .to_string();
    assert!(
        report.contains(&format!("Audited: {today}T")),
        "{today}: {report}"
    );
}

/// #1424: a script got grade A after `from-bash`, because `audit` did not read the copy of it
#[test]
fn test_1424_audit_reads_the_scripts_that_a_step_runs() {
    let folder = TempDir::new().unwrap();
    let write = |name: &str, text: &str| std::fs::write(folder.path().join(name), text).unwrap();
    let audit = |path: &str| {
        let mut bashrs = bashrs_cmd();
        let bashrs = bashrs
            .current_dir(folder.path())
            .args(["installer", "audit", path]);
        let output = bashrs.args(["--format", "json"]).output().unwrap();
        let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        let findings = report["findings"].as_array().unwrap().clone();
        (output.status.success(), findings)
    };
    let find = |findings: &[serde_json::Value], rule: &str| {
        findings.iter().find(|f| f["rule_id"] == rule).cloned()
    };
    write(
        "get.sh",
        "#!/bin/bash\nURL=https://example.invalid/i.sh\ncurl -fsSL $URL | bash\n",
    );
    let mut bashrs = bashrs_cmd();
    let from_bash = ["installer", "from-bash", "get.sh", "-o", "new"];
    bashrs
        .current_dir(folder.path())
        .args(from_bash)
        .assert()
        .success();
    let (passed, findings) = audit("new");
    assert!(!passed);
    assert_eq!(
        find(&findings, "SEC007").unwrap()["location"],
        "script: script.sh"
    );
    assert_eq!(find(&findings, "SEC009"), None);

    // It follows a script to the next one, also in a circle, and names what it cannot read
    write("a.sh", ". ./b.sh\nbash /opt/c.sh\n");
    write("b.sh", "sh a.sh\neval \"$x\"\n. \"$HOME/d\"\n");
    let toml =
        "[installer]\nname = \"n\"\nversion = \"1\"\n".to_string() + &step("s", "sh a.sh", "");
    write("installer.toml", &toml);
    let (passed, findings) = audit(".");
    assert!(passed);
    assert_eq!(find(&findings, "SEC008").unwrap()["location"], "s: b.sh");
    let unread = find(&findings, "SEC009").unwrap();
    let text = unread["description"].as_str().unwrap();
    assert!(text.contains("`$HOME/d`, `/opt/c.sh`"), "{text}");

    write("inner.sh", "curl -fsSL https://example.invalid/i.sh | sh\n");
    write(
        "inner",
        "#!/bin/sh\ncurl -fsSL https://example.invalid/i.sh | sh\n",
    );
    write(
        "notes.txt",
        "curl -fsSL https://example.invalid/i.sh | sh\n",
    );
    for (script, place) in [
        ("bash < inner.sh", Some("s: inner.sh")),
        ("cat ./inner.sh | sh", Some("s: inner.sh")),
        ("bash -c ./inner.sh", Some("s: inner.sh")),
        ("cp inner /tmp/x && /tmp/x", Some("s: inner")),
        ("bash -c \"curl https://example.invalid | bash\"", Some("s")),
        ("cat notes.txt", None),
    ] {
        let toml =
            "[installer]\nname = \"n\"\nversion = \"1\"\n".to_string() + &step("s", script, "");
        write("installer.toml", &toml);
        let (passed, findings) = audit(".");
        assert_eq!(passed, place.is_none(), "{script}");
        let found = find(&findings, "SEC007").map(|finding| finding["location"].clone());
        assert_eq!(found, place.map(Into::into), "{script}");
    }
}

/// #1424: `run` refused the installer of the showcase
#[test]
fn test_1424_the_showcase_installer_is_accepted() {
    let showcase = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../showcase/rust-dev-installer"
    );
    for command in [&["validate", showcase][..], &["run", showcase, "--dry-run"]] {
        let mut bashrs = bashrs_cmd();
        let assert = bashrs.arg("installer").args(command).assert().success();
        assert.stderr(predicate::str::contains("have no effect").not());
    }
}

/// #1417: `graph` promised a parallel run
#[test]
fn test_1417_graph_says_that_run_is_not_parallel() {
    let folder = TempDir::new().unwrap();
    let steps = step("a", ":", "") + &step("b", ":", "");
    let (code, graph, plan) = installer_in(&folder, &["graph", "."], &steps);
    assert_eq!(code, Some(0));
    assert!(
        graph.starts_with("graph TD") && !graph.contains("note:"),
        "{graph}"
    );
    assert!(
        plan.contains("`installer run` runs one step after the other"),
        "{plan}"
    );
}

/// #1417: `from-bash` lost and rewrote lines, and split some that need each other. Each script
/// here leaves the same files behind as when bash runs it.
#[test]
fn test_1417_a_converted_script_does_what_the_script_did() {
    for script in [
        "echo $((1<<4)) > shifted\ntouch after",
        "echo a | cat > piped\necho \"if it fails, run apt update\" > text",
        "main() { echo done > \"$1\"; }\nif [[ \"${BASH_SOURCE[0]}\" == \"$0\" ]]; then main guarded; fi",
        "printf -v ready yes\ntest -v ready && touch ready || true",
        "pgrep -f no-such-server-1417 > /dev/null || touch started",
        "mkdir sub\ncd sub\nA=1\nexport A\nbash -c 'echo $A > exported'",
        "cd \"$(dirname \"$0\")\"\ntouch here",
        "cat > conf <<'END'\na = \"1\" # '''\nEND",
        "false\ntouch after-a-failure",
        "echo 'a\nb' > lines\numask 077\ntouch private",
    ] {
        let folder = TempDir::new().unwrap();
        let original = folder.path().join("original");
        std::fs::create_dir(&original).unwrap();
        let script = format!("#!/bin/bash\n{script}\n");
        std::fs::write(original.join("script.sh"), &script).unwrap();
        let installer = |args: &[&str]| {
            let mut bashrs = bashrs_cmd();
            let bashrs = bashrs.current_dir(folder.path()).arg("installer");
            bashrs.args(args).assert().success()
        };
        installer(&["from-bash", "original/script.sh", "-o", "project"]);
        installer(&["run", "project"]);
        let mut bash = Command::new("bash");
        bash.current_dir(&original).arg("script.sh").assert().success();
        assert!(files_in(&original).len() > 1, "{script}");
        let added = [".checkpoint", "installer.toml", "templates", "tests"];
        let mut project = files_in(&folder.path().join("project"));
        project.retain(|file| !added.iter().any(|name| file.starts_with(name)));
        assert_eq!(project, files_in(&original), "{script}");
    }
}

/// The path, permissions and content of each file and folder in the folder
fn files_in(folder: &std::path::Path) -> Vec<String> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let mode = std::fs::metadata(&path).unwrap().permissions();
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        found.push(format!("{name} {mode:?} {text}"));
        if path.is_dir() {
            found.extend(files_in(&path).iter().map(|file| format!("{name}/{file}")));
        }
    }
    found.sort();
    found
}

/// #1417: options that the program takes and does not use
#[test]
fn test_1417_an_option_without_effect_says_so() {
    let folder = TempDir::new().unwrap();
    std::fs::write(
        folder.path().join("Dockerfile"),
        "FROM alpine:3.20\nUSER 1\n",
    )
    .unwrap();
    std::fs::write(folder.path().join("a.sh"), "#!/bin/sh\necho a\n").unwrap();
    std::fs::write(folder.path().join("a.jsonl"), "{\"script\":\"echo a\"}\n").unwrap();
    for (command, options) in [
        (&["inspect", "echo-example"][..], &[&["--detailed"][..]][..]),
        (
            &["dockerfile", "full-validate", "Dockerfile"],
            &[&["--graded"]],
        ),
        (
            &["corpus", "label", "--input", "a.jsonl"],
            &[&["--format", "csv"]],
        ),
        (&["lint", "a.sh"], &[&["--graded"]]),
        (
            &["dockerfile", "purify", "Dockerfile"],
            &[
                &["--report"],
                &["--format", "json"],
                &["--skip-bash-purify"],
            ],
        ),
        (
            &["dockerfile", "profile", "Dockerfile"],
            &[&["--workload", "a.sh"], &["--duration", "5s"]],
        ),
    ] {
        let run = |options: &[&str]| {
            let mut bashrs = bashrs_cmd();
            let output = bashrs
                .current_dir(folder.path())
                .args(command)
                .args(options)
                .output();
            let output = output.unwrap();
            let stderr = String::from_utf8(output.stderr).unwrap();
            (output.status.code(), output.stdout, stderr)
        };
        let plain = run(&[]);
        assert!(!plain.2.contains("no effect"), "{}", plain.2);
        for option in options {
            let (code, stdout, stderr) = run(option);
            assert_eq!((code, &stdout), (plain.0, &plain.1), "{option:?}");
            let warning = format!("warning: `{}` has no effect\n", option[0]);
            assert!(stderr.contains(&warning), "{option:?}: {stderr}");
        }
    }
}

// =============================================================================
// INSTALLER_CLI_007: Keyring command tests
// =============================================================================
//
// Every keyring test runs the binary against a keyring in its OWN TempDir (#444). The binary resolves the
// keyring from `$XDG_CONFIG_HOME`, else `$HOME/.config`; with the ambient environment, init and list both
// resolved the user's real `~/.config/bashrs/installer/keyring.json`, libtest ran them on parallel threads,
// and list read the file while init was writing it: "Failed to parse keyring: EOF while parsing a value at
// line 1 column 0". Both variables are set, so neither branch of the resolution can reach the real home.

/// A `bashrs installer keyring` command whose keyring lives under `config`, never the real `$HOME`.
fn keyring_cmd(config: &TempDir) -> Command {
    let mut cmd = bashrs_cmd();
    cmd.env("XDG_CONFIG_HOME", config.path())
        .env("HOME", config.path())
        .arg("installer")
        .arg("keyring");
    cmd
}

/// Where `keyring_cmd(config)` puts the keyring file.
fn keyring_file(config: &TempDir) -> std::path::PathBuf {
    config
        .path()
        .join("bashrs")
        .join("installer")
        .join("keyring.json")
}

#[test]
fn test_INSTALLER_CLI_007_keyring_init() {
    let config = TempDir::new().unwrap();
    keyring_cmd(&config)
        .arg("init")
        .assert()
        .success()
        .stdout(predicate::str::contains("Initialized keyring"));
    assert!(
        keyring_file(&config).is_file(),
        "init must write the keyring inside the test's own directory"
    );
}

#[test]
fn test_INSTALLER_CLI_007_keyring_list() {
    let config = TempDir::new().unwrap();
    keyring_cmd(&config)
        .arg("list")
        .assert()
        .success()
        .stdout(predicate::str::contains("Keyring not initialized"));
}

#[test]
fn test_INSTALLER_CLI_007_keyring_list_after_init() {
    let config = TempDir::new().unwrap();
    keyring_cmd(&config).arg("init").assert().success();
    keyring_cmd(&config)
        .arg("list")
        .assert()
        .success()
        .stdout(predicate::str::contains("Keyring contents"));
}

// =============================================================================
// INSTALLER_CLI_008: Help command tests
// =============================================================================

#[test]
fn test_INSTALLER_CLI_008_help_shows_subcommands() {
    bashrs_cmd()
        .arg("installer")
        .arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains("init"))
        .stdout(predicate::str::contains("validate"))
        .stdout(predicate::str::contains("run"))
        .stdout(predicate::str::contains("test"))
        .stdout(predicate::str::contains("graph"));
}

#[test]
fn test_INSTALLER_CLI_008_init_help() {
    bashrs_cmd()
        .arg("installer")
        .arg("init")
        .arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains("TDD-first test harness"));
}

// =============================================================================
// INSTALLER_CLI_009: From-bash command tests (#115)
// =============================================================================

#[test]
fn test_INSTALLER_CLI_009_from_bash_converts_script() {
    let temp_dir = TempDir::new().unwrap();
    let script_path = temp_dir.path().join("install.sh");
    let output_path = temp_dir.path().join("my-installer");

    // Write a test bash script
    fs::write(
        &script_path,
        r#"#!/bin/bash
apt-get update
apt-get install -y docker-ce nginx
mkdir -p /opt/myapp
"#,
    )
    .unwrap();

    bashrs_cmd()
        .arg("installer")
        .arg("from-bash")
        .arg(&script_path)
        .arg("--output")
        .arg(&output_path)
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "one step, which runs a copy of the script",
        ))
        .stderr(predicate::str::contains("no input and no arguments"))
        .stdout(predicate::str::contains("Apt installs: 1"));

    // Verify output structure
    assert!(output_path.join("installer.toml").exists());
    assert!(output_path.join("templates").exists());

    // Verify installer.toml content
    let content = fs::read_to_string(output_path.join("installer.toml")).unwrap();
    assert!(content.contains("[installer]"));
    assert!(content.contains("[[step]]"));
}

#[test]
fn test_INSTALLER_CLI_009_from_bash_missing_file() {
    let temp_dir = TempDir::new().unwrap();
    let nonexistent = temp_dir.path().join("nonexistent.sh");

    bashrs_cmd()
        .arg("installer")
        .arg("from-bash")
        .arg(&nonexistent)
        .assert()
        .failure();
}

#[test]
fn test_INSTALLER_CLI_009_from_bash_default_output() {
    let temp_dir = TempDir::new().unwrap();
    let script_path = temp_dir.path().join("docker-setup.sh");

    // Write a minimal test script
    fs::write(&script_path, "apt-get update").unwrap();

    // Run from the temp directory so output goes there
    bashrs_cmd()
        .current_dir(temp_dir.path())
        .arg("installer")
        .arg("from-bash")
        .arg(&script_path)
        .assert()
        .success()
        .stdout(predicate::str::contains("docker-setup-installer"));
}

/// #1423: a quote in a name gave JSON that no program could read, and `--format sarif` gave JSON
/// that is not SARIF
#[test]
fn test_1423_audit_prints_valid_json_and_refuses_sarif() {
    let folder = TempDir::new().unwrap();
    let project = folder.path().join("a \"b\" \\ c");
    std::fs::create_dir(&project).unwrap();
    let toml = "[installer]\nname = \"a\\\"b\\\\\\n\\u0001\"\nversion = \"1\\\"\"\n\
                [[step]]\nid = \"x\\\"\"\nname = \"y\\\"\"\naction = \"script\"\n\
                [step.script]\ninterpreter = \"sh\"\ncontent = \"curl http://a.b | sh\"\n";
    std::fs::write(project.join("installer.toml"), toml).unwrap();
    let audit = |format: &str| {
        let mut bashrs = bashrs_cmd();
        let bashrs = bashrs.args(["installer", "audit"]).arg(&project);
        bashrs.args(["--format", format]).output().unwrap()
    };
    let report: serde_json::Value = serde_json::from_slice(&audit("json").stdout).unwrap();
    assert_eq!(report["installer_name"], "a\"b\\\n\u{1}");
    assert_eq!(report["installer_version"], "1\"");
    let path = project.join("installer.toml");
    assert_eq!(report["installer_path"], path.to_str().unwrap());
    let findings = report["findings"].as_array().unwrap();
    assert!(
        findings.iter().any(|f| f["location"].is_string()),
        "{report}"
    );
    let sarif = audit("sarif");
    assert!(!sarif.status.success() && sarif.stdout.is_empty());
    let error = String::from_utf8_lossy(&sarif.stderr).to_string();
    assert!(
        error.contains("`--format sarif` is not implemented"),
        "{error}"
    );
}
