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

    // Single file must fail (exit 2) and name latin.sh on stderr
    let single = run_bashrs(&["lint", "s/latin.sh"], dir.path());
    let single_stderr = String::from_utf8_lossy(&single.stderr);
    assert_eq!(
        single.status.code(),
        Some(2),
        "single non-UTF-8 file must exit 2; stderr:\n{single_stderr}"
    );
    assert!(
        single_stderr.contains("latin.sh"),
        "single non-UTF-8 file stderr must name latin.sh; got:\n{single_stderr}"
    );

    // Single-script directory containing only latin.sh must also exit 2 and name latin.sh
    let only_bad = dir.path().join("only_bad");
    fs::create_dir(&only_bad).unwrap();
    fs::write(
        only_bad.join("latin.sh"),
        b"#!/bin/bash\n# caf\xe9\nrm -rf $1\n",
    )
    .unwrap();
    let only_bad_out = run_bashrs(&["lint", "only_bad"], dir.path());
    let only_bad_stderr = String::from_utf8_lossy(&only_bad_out.stderr);
    assert_eq!(
        only_bad_out.status.code(),
        Some(2),
        "single-script DIR with non-UTF-8 script must exit 2; stderr:\n{only_bad_stderr}"
    );
    assert!(
        only_bad_stderr.contains("latin.sh"),
        "single-script DIR stderr must name latin.sh; got:\n{only_bad_stderr}"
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

#[cfg(unix)]
#[test]
fn test_1393_lint_dir_reports_broken_sh_symlink() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    let s = dir.path().join("s");
    fs::create_dir(&s).unwrap();

    fs::write(s.join("ok.sh"), "#!/bin/sh\necho \"$1\"\n").unwrap();
    symlink("/nonexistent/target.sh", s.join("broken.sh")).unwrap();

    let out = run_bashrs(&["lint", "s"], dir.path());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(
        out.status.code(),
        Some(2),
        "lint DIR with broken .sh symlink must exit 2; stderr:\n{stderr}"
    );
    assert!(
        stderr.contains("broken.sh"),
        "lint DIR stderr must name broken.sh; got:\n{stderr}"
    );
}

#[test]
fn test_1407_lint_dot_and_subdir_relative_patterns_and_rule_paths() {
    let dir = tempfile::tempdir().unwrap();
    let vendor = dir.path().join("vendor");
    fs::create_dir(&vendor).unwrap();

    fs::write(dir.path().join("ok.sh"), "#!/bin/sh\necho \"$1\"\n").unwrap();
    fs::write(dir.path().join("skip_me.sh"), "#!/bin/sh\necho $1\n").unwrap();
    fs::write(vendor.join("bad.sh"), "#!/bin/sh\necho $1\n").unwrap();
    fs::write(vendor.join("important.sh"), "#!/bin/sh\necho $1\n").unwrap();
    fs::write(
        dir.path().join(".bashrsignore"),
        "vendor/*.sh\n!vendor/important.sh\nskip_me.sh\n",
    )
    .unwrap();

    // Negation (!vendor/important.sh) must still flag dirty vendor/important.sh under `lint .`
    let neg_out = run_bashrs(&["lint", "."], dir.path());
    assert!(
        !neg_out.status.success(),
        "expected `lint .` to still flag negated vendor/important.sh"
    );

    // Once vendor/important.sh is clean, `lint .`, single, and multi must all skip vendor/bad.sh and skip_me.sh
    fs::write(vendor.join("important.sh"), "#!/bin/sh\necho \"$1\"\n").unwrap();
    for args in [
        vec!["lint", "."],
        vec!["lint", "vendor/bad.sh"],
        vec!["lint", "ok.sh", "vendor/bad.sh"],
    ] {
        let out = run_bashrs(&args, dir.path());
        assert!(
            out.status.success(),
            "expected {:?} to pass with root .bashrsignore; stdout:\n{}\nstderr:\n{}",
            args,
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr),
        );
    }

    // Subdirectory .bashrsignore with plain relative file pattern and RULE:path[:line] (no `**/`)
    let sub = tempfile::tempdir().unwrap();
    let d = sub.path().join("d");
    fs::create_dir(&d).unwrap();
    fs::write(d.join("a.sh"), "#!/bin/sh\necho \"$1\"\n").unwrap();
    fs::write(d.join("skip_me.sh"), "#!/bin/sh\necho $1\n").unwrap();
    fs::write(d.join("w.sh"), "#!/bin/sh\necho $1\n").unwrap();
    fs::write(d.join("line_only.sh"), "#!/bin/sh\necho $1\n").unwrap();
    fs::write(
        d.join(".bashrsignore"),
        "skip_me.sh\nSC2086:w.sh\nSC2086:line_only.sh:2\n",
    )
    .unwrap();

    let abs_d = d.to_str().unwrap();
    for args in [
        vec!["lint", "d/w.sh"],
        vec!["lint", "d/a.sh", "d/w.sh", "d/skip_me.sh", "d/line_only.sh"],
        vec!["lint", "d"],
        vec!["lint", abs_d],
    ] {
        let out = run_bashrs(&args, sub.path());
        assert!(
            out.status.success(),
            "expected {:?} to honor subdir relative .bashrsignore; stdout:\n{}\nstderr:\n{}",
            args,
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr),
        );
    }

    // Unignored SC2086 on line 3 of line_only.sh must still fail
    fs::write(d.join("line_only.sh"), "#!/bin/sh\necho $1\necho $2\n").unwrap();
    let line3 = run_bashrs(&["lint", "d"], sub.path());
    assert!(
        !line3.status.success(),
        "expected unignored line 3 in d/line_only.sh to fail"
    );
}

#[test]
fn test_1407_json_and_sarif_output_not_corrupted_by_skipped_files() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path().join("d");
    fs::create_dir(&d).unwrap();

    fs::write(d.join("bad.sh"), "#!/bin/sh\necho $1\n").unwrap();
    fs::write(d.join("skip_me.sh"), "#!/bin/sh\necho $1\n").unwrap();
    fs::write(d.join(".bashrsignore"), "skip_me.sh\n").unwrap();

    for fmt in ["json", "sarif"] {
        let out = run_bashrs(&["lint", "--format", fmt, "d"], dir.path());
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            !stdout.contains("Skipped:"),
            "--format {fmt} stdout must not contain Skipped: notice; got:\n{stdout}"
        );
        let parsed: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
            panic!("--format {fmt} stdout must be valid JSON ({e}); got:\n{stdout}")
        });
        assert!(parsed.is_object(), "--format {fmt} must output JSON object");
    }

    let single = run_bashrs(&["lint", "--format", "json", "d/skip_me.sh"], dir.path());
    assert!(single.status.success());
    let single_stdout = String::from_utf8_lossy(&single.stdout);
    assert!(
        !single_stdout.contains("Skipped:"),
        "single-file --format json stdout must not contain Skipped:; got:\n{single_stdout}"
    );
}
