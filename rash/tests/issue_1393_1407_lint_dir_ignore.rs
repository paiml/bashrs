#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

fn run_bashrs(args: &[&str], cwd: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_bashrs"))
        .args(args)
        .current_dir(cwd)
        .output()
        .expect("failed to execute bashrs binary")
}

#[test]
fn test_1393_lint_dir_reports_non_utf8_script_and_fails() {
    let dir = tempfile::tempdir().unwrap();
    let s = dir.path().join("s");
    fs::create_dir(&s).unwrap();

    // Non-UTF-8 (Latin-1) shell script with an unquoted rm -rf $1
    fs::write(s.join("latin.sh"), b"#!/bin/bash\n# caf\xe9\nrm -rf $1\n").unwrap();
    fs::write(s.join("ok.sh"), "#!/bin/bash\necho \"$1\"\n").unwrap();

    // Single file must fail and name latin.sh
    let single = run_bashrs(&["lint", "s/latin.sh"], dir.path());
    assert!(
        !single.status.success(),
        "single non-UTF-8 file must fail: status={:?}",
        single.status
    );

    // Directory run must fail (exit 2) and name latin.sh on stderr
    let dir_out = run_bashrs(&["lint", "s"], dir.path());
    let dir_stderr = String::from_utf8_lossy(&dir_out.stderr);
    assert_eq!(
        dir_out.status.code(),
        Some(2),
        "lint DIR with non-UTF-8 script must exit 2; stderr:\n{dir_stderr}"
    );
    assert!(
        dir_stderr.contains("latin.sh"),
        "lint DIR stderr must name latin.sh; got:\n{dir_stderr}"
    );

    // Multi-file explicit list must also fail (exit 2) and name latin.sh
    let multi = run_bashrs(&["lint", "s/latin.sh", "s/ok.sh"], dir.path());
    let multi_stderr = String::from_utf8_lossy(&multi.stderr);
    assert_eq!(
        multi.status.code(),
        Some(2),
        "lint multi-file with non-UTF-8 script must exit 2; stderr:\n{multi_stderr}"
    );
    assert!(
        multi_stderr.contains("latin.sh"),
        "lint multi-file stderr must name latin.sh; got:\n{multi_stderr}"
    );

    // --fail-on info must still fail with exit 2 on read errors
    let fail_info = run_bashrs(&["lint", "--fail-on", "info", "s"], dir.path());
    assert_eq!(
        fail_info.status.code(),
        Some(2),
        "lint --fail-on info DIR with non-UTF-8 script must exit 2"
    );
}

#[test]
fn test_1393_lint_dir_reports_extensionless_non_utf8_shebang_and_ignores_binary() {
    let dir = tempfile::tempdir().unwrap();
    let s = dir.path().join("s");
    fs::create_dir(&s).unwrap();

    // Non-shell binary file alongside a clean script: must be skipped cleanly
    fs::write(s.join("data.bin"), b"\x00\x01\xff\xfe binary payload").unwrap();
    fs::write(s.join("ok.sh"), "#!/bin/sh\necho \"$1\"\n").unwrap();

    let clean = run_bashrs(&["lint", "s"], dir.path());
    assert!(
        clean.status.success(),
        "non-shell binary file should be ignored; stderr: {}",
        String::from_utf8_lossy(&clean.stderr)
    );

    // Extensionless non-UTF-8 script with a bash shebang must be caught and fail
    fs::write(s.join("myscript"), b"#!/bin/bash\n# caf\xe9\necho hi\n").unwrap();
    let with_shebang = run_bashrs(&["lint", "s"], dir.path());
    let stderr = String::from_utf8_lossy(&with_shebang.stderr);
    assert_eq!(
        with_shebang.status.code(),
        Some(2),
        "extensionless non-UTF-8 shebang script must exit 2; stderr:\n{stderr}"
    );
    assert!(
        stderr.contains("myscript"),
        "stderr must name myscript; got:\n{stderr}"
    );
}

#[test]
fn test_1407_bashrsignore_rule_applies_to_single_multi_and_dir() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path().join("d");
    fs::create_dir(&d).unwrap();

    fs::write(d.join("a.sh"), "#!/bin/sh\necho $1\n").unwrap();
    fs::write(d.join("w.sh"), "#!/bin/sh\necho $1\n").unwrap();
    fs::write(d.join(".bashrsignore"), "SC2086\n").unwrap();

    // All three forms must honor SC2086 in d/.bashrsignore and exit 0
    for args in [
        vec!["lint", "d/w.sh"],
        vec!["lint", "d/a.sh", "d/w.sh"],
        vec!["lint", "d"],
    ] {
        let out = run_bashrs(&args, dir.path());
        assert!(
            out.status.success(),
            "expected {:?} to pass with .bashrsignore SC2086; stdout:\n{}\nstderr:\n{}",
            args,
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr),
        );
    }

    // With --no-ignore, all three forms must report SC2086 and fail
    for args in [
        vec!["lint", "--no-ignore", "d/w.sh"],
        vec!["lint", "--no-ignore", "d/a.sh", "d/w.sh"],
        vec!["lint", "--no-ignore", "d"],
    ] {
        let out = run_bashrs(&args, dir.path());
        let combined = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            !out.status.success(),
            "expected {:?} with --no-ignore to fail",
            args
        );
        assert!(
            combined.contains("SC2086"),
            "expected {:?} with --no-ignore to report SC2086; got:\n{combined}",
            args
        );
    }
}

#[test]
fn test_1407_bashrsignore_file_pattern_and_custom_ignore_file_apply_to_all_three_forms() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path().join("d");
    fs::create_dir(&d).unwrap();

    fs::write(d.join("clean.sh"), "#!/bin/sh\necho \"$1\"\n").unwrap();
    fs::write(d.join("skip_me.sh"), "#!/bin/sh\necho $1\n").unwrap();
    fs::write(d.join(".bashrsignore"), "**/skip_me.sh\n").unwrap();

    // Ignored file pattern must skip skip_me.sh across single, multi, and dir
    for args in [
        vec!["lint", "d/skip_me.sh"],
        vec!["lint", "d/clean.sh", "d/skip_me.sh"],
        vec!["lint", "d"],
    ] {
        let out = run_bashrs(&args, dir.path());
        assert!(
            out.status.success(),
            "expected {:?} to skip skip_me.sh via .bashrsignore; stdout:\n{}\nstderr:\n{}",
            args,
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr),
        );
    }

    // --no-ignore must lint skip_me.sh and report SC2086 in all three forms
    for args in [
        vec!["lint", "--no-ignore", "d/skip_me.sh"],
        vec!["lint", "--no-ignore", "d/clean.sh", "d/skip_me.sh"],
        vec!["lint", "--no-ignore", "d"],
    ] {
        let out = run_bashrs(&args, dir.path());
        assert!(
            !out.status.success(),
            "expected {:?} with --no-ignore to fail on skip_me.sh",
            args
        );
    }

    // Custom --ignore-file must also apply across single, multi, and dir
    fs::remove_file(d.join(".bashrsignore")).unwrap();
    let custom = dir.path().join("custom.ignore");
    fs::write(&custom, "SC2086\n").unwrap();
    let custom_str = custom.to_str().unwrap();

    for args in [
        vec!["lint", "--ignore-file", custom_str, "d/skip_me.sh"],
        vec![
            "lint",
            "--ignore-file",
            custom_str,
            "d/clean.sh",
            "d/skip_me.sh",
        ],
        vec!["lint", "--ignore-file", custom_str, "d"],
    ] {
        let out = run_bashrs(&args, dir.path());
        assert!(
            out.status.success(),
            "expected {:?} with --ignore-file to pass; stdout:\n{}\nstderr:\n{}",
            args,
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr),
        );
    }
}
