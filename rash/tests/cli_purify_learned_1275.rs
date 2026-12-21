//! GH-1275: `bashrs purify --learned`, opt-in and verified rewrites only.
//!
//! Contract: `contracts/selfplay-learned-v1.yaml`. The decision and the gates are tested in
//! `bashrs-oracle` (`selfplay_learned_tests.rs`) against an in-memory runner, including a candidate
//! that is accepted. These tests drive the real binary on what needs no container.
//!
//! Not covered here: an accepted rewrite through the real container. The sandbox `Runner` is sealed
//! and has no second run yet (GH-1309), so the idempotency gate is false in production and no
//! candidate can be accepted through the CLI; no test may start a container. No test sets a
//! digest-pinned `SELFPLAY_IMAGE`, so none can reach one whatever the host has installed.
//!
//! Run with `cargo test -p bashrs --features oracle --test cli_purify_learned_1275`. The one test
//! of a build without the feature runs with `cargo test -p bashrs --test cli_purify_learned_1275`.
#![allow(non_snake_case, clippy::unwrap_used, clippy::expect_used)]

use bashrs::bash_parser::codegen::generate_purified_bash;
use bashrs::bash_parser::parser::BashParser;
use bashrs::bash_transpiler::purification::{PurificationOptions, Purifier};
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

#[allow(deprecated)]
fn bashrs_cmd() -> assert_cmd::Command {
    assert_cmd::cargo_bin_cmd!("bashrs")
}

/// Twenty-four varied scripts: comments, blank-line runs, trailing blanks, loops, functions,
/// heredocs, `$RANDOM`, pipes, `case`, quoting, the shapes a rewrite pass would touch.
const SCRIPTS: [&str; 24] = [
    "#!/bin/bash\necho hello\n",
    "#!/bin/bash\n# a comment\n\n\n\necho one   \n\n\necho two\n",
    "#!/bin/bash\nmkdir /tmp/build\nrm /tmp/build/old\nSESSION=$RANDOM\necho \"$SESSION\"\n",
    "#!/bin/sh\nfor f in a b c; do\n  echo \"$f\"\ndone\n",
    "#!/bin/bash\nif [ -f /etc/hosts ]; then\n  echo yes\nelse\n  echo no\nfi\n",
    "#!/bin/bash\nwhile read line; do\n  echo \"$line\"\ndone < /etc/hostname\n",
    "#!/bin/bash\nfoo() {\n  echo \"in foo $1\"\n}\nfoo bar\n",
    "#!/bin/bash\ncat /etc/hostname | wc -c\n",
    "#!/bin/bash\ncase \"$1\" in\n  a) echo A ;;\n  b) echo B ;;\n  *) echo other ;;\nesac\n",
    "#!/bin/bash\nX=1\nY=$((X + 2))\necho \"$Y\"\n",
    "#!/bin/bash\nln -s /tmp/a /tmp/b\ncp /tmp/a /tmp/c\n",
    "#!/bin/bash\n\n\n\n# only comments and blanks\n\n\n",
    "#!/bin/bash\necho $HOME\necho ${PATH}\n",
    "#!/bin/bash\nT=$(date +%s)\necho \"$T\"\n",
    "#!/bin/bash\nset -e\ncd /tmp\nls -la\n",
    "#!/bin/bash\nexport FOO=bar\nenv | sort\n",
    "#!/bin/bash\ntrap 'echo bye' EXIT\necho running\n",
    "#!/bin/bash\n# header\n# header 2\n\necho a\n# mid\necho b   \n",
    "#!/bin/bash\nwhile [ \"$i\" -lt 3 ]; do\n  i=$((i + 1))\ndone\n",
    "#!/bin/bash\necho one; echo two; echo three\n",
    "#!/bin/bash\ntest -d /tmp && echo dir || echo nodir\n",
    "#!/bin/bash\nprintf '%s\\n' \"a b\" 'c d'\n",
    "#!/bin/bash\nread -r name\necho \"hi $name\"\n",
    "#!/bin/bash\nfind /tmp -name '*.log' -type f\n",
];

/// What `purify` printed before this change, computed from the library with the same steps and
/// options, so it does not pass through the command under test.
fn expected_default(script: &str) -> String {
    let mut parser = BashParser::new(script).expect("the script lexes");
    let ast = parser.parse().expect("the script parses");
    let mut purifier = Purifier::new(PurificationOptions::default());
    let purified = purifier.purify(&ast).expect("the script purifies");
    format!("{}\n", generate_purified_bash(&purified))
}

fn write(dir: &TempDir, name: &str, body: &str) -> PathBuf {
    let path = dir.path().join(name);
    fs::write(&path, body).unwrap();
    path
}

fn stdout_of(args: &[&str], path: &Path) -> (String, String, Option<i32>) {
    let out = bashrs_cmd()
        .arg("purify")
        .arg(path)
        .args(args)
        .env_remove("SELFPLAY_IMAGE")
        .output()
        .unwrap();
    (
        String::from_utf8_lossy(&out.stdout).to_string(),
        String::from_utf8_lossy(&out.stderr).to_string(),
        out.status.code(),
    )
}

#[test]
fn test_SPL_201_flag_off_is_byte_identical_to_the_rules_only_output_over_24_scripts() {
    let dir = TempDir::new().unwrap();
    assert!(SCRIPTS.len() >= 20);
    for (n, script) in SCRIPTS.iter().enumerate() {
        let path = write(&dir, &format!("s{n}.sh"), script);
        let (stdout, stderr, code) = stdout_of(&[], &path);
        assert_eq!(code, Some(0), "script {n}: {stderr}");
        assert_eq!(stdout, expected_default(script), "script {n}: {script:?}");
        assert!(
            !stderr.contains("--learned"),
            "script {n}: the default run says nothing about --learned: {stderr}"
        );
    }
}

#[test]
fn test_SPL_202_flag_off_output_is_pinned_by_a_golden() {
    let dir = TempDir::new().unwrap();
    let path = write(&dir, "g.sh", "#!/bin/bash\nmkdir /tmp/build\necho hi\n");
    let (stdout, _, code) = stdout_of(&[], &path);
    assert_eq!(code, Some(0));
    assert_eq!(stdout, "#!/bin/sh\n\nmkdir -p /tmp/build\necho hi\n\n");
}

#[test]
fn test_SPL_203_policy_alone_changes_nothing_without_the_flag() {
    let dir = TempDir::new().unwrap();
    let path = write(&dir, "p.sh", SCRIPTS[2]);
    let (default, _, _) = stdout_of(&[], &path);
    let (with_policy, stderr, code) = stdout_of(&["--policy", "/nonexistent/policy.bin"], &path);
    assert_eq!(code, Some(0));
    assert_eq!(with_policy, default);
    assert!(!stderr.contains("--learned"), "{stderr}");
}

#[cfg(feature = "oracle")]
mod with_oracle {
    use super::*;
    use bashrs_oracle::selfplay_policy::{BanditPolicy, POLICY_FORMAT_VERSION};
    use bashrs_oracle::selfplay_sandbox::{select_runtime, SystemLookup};

    #[test]
    fn test_SPL_204_learned_without_an_image_gives_rules_only_output_the_reason_and_the_same_exit()
    {
        let dir = TempDir::new().unwrap();
        for (n, script) in SCRIPTS.iter().enumerate() {
            let path = write(&dir, &format!("l{n}.sh"), script);
            let (off_out, _, off_code) = stdout_of(&[], &path);
            let (out, err, code) = stdout_of(&["--learned"], &path);
            assert_eq!(out, off_out, "script {n}");
            assert_eq!(out, expected_default(script), "script {n}");
            assert_eq!(code, off_code, "script {n}: {err}");
            assert!(
                err.contains("SELFPLAY_IMAGE is not set"),
                "script {n}: {err}"
            );
            assert!(err.contains("rules-only output"), "script {n}: {err}");
            assert_eq!(err.lines().count(), 1, "one reason line: {err}");
        }
    }

    #[test]
    fn test_SPL_205_learned_with_an_unpinned_image_names_the_runtime_or_the_image() {
        // The runtime check comes first: without podman or docker the reason is the missing
        // runtime, otherwise the image reference that is not digest-pinned. Either way no
        // container starts: `alpine:latest` is refused before any command is built.
        let expected = if select_runtime(&SystemLookup).is_ok() {
            "invalid image reference"
        } else {
            "no container runtime"
        };
        let dir = TempDir::new().unwrap();
        let path = write(&dir, "u.sh", SCRIPTS[1]);
        let out = bashrs_cmd()
            .arg("purify")
            .arg(&path)
            .arg("--learned")
            .env("SELFPLAY_IMAGE", "alpine:latest")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0));
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            expected_default(SCRIPTS[1])
        );
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains(expected), "expected {expected:?} in: {err}");
        assert!(err.contains("unavailable"), "{err}");
    }

    #[test]
    fn test_SPL_206_an_unreadable_policy_file_gives_rules_only_output_and_a_reason() {
        let dir = TempDir::new().unwrap();
        let path = write(&dir, "r.sh", SCRIPTS[2]);
        let missing = dir.path().join("missing-policy.bin");
        let (out, err, code) =
            stdout_of(&["--learned", "--policy", missing.to_str().unwrap()], &path);
        assert_eq!(code, Some(0), "{err}");
        assert_eq!(out, expected_default(SCRIPTS[2]));
        assert!(err.contains("cannot read the policy file"), "{err}");
        assert_eq!(err.lines().count(), 1, "{err}");
        // a directory is unreadable as a file too
        let (out, err, code) = stdout_of(
            &["--learned", "--policy", dir.path().to_str().unwrap()],
            &path,
        );
        assert_eq!(code, Some(0), "{err}");
        assert_eq!(out, expected_default(SCRIPTS[2]));
        assert!(err.contains("cannot read the policy file"), "{err}");
    }

    #[test]
    fn test_SPL_207_a_wrong_version_or_truncated_policy_file_gives_rules_only_output() {
        let dir = TempDir::new().unwrap();
        let path = write(&dir, "v.sh", SCRIPTS[2]);
        let good = BanditPolicy::new(3).to_bytes();
        let mut wrong = good.clone();
        wrong[4..6].copy_from_slice(&(POLICY_FORMAT_VERSION + 1).to_le_bytes());
        let truncated = good[..good.len() - 1].to_vec();
        for (name, bytes, word) in [
            ("wrong.bin", wrong, "unsupported policy version"),
            ("short.bin", truncated, "truncated policy"),
            ("empty.bin", Vec::new(), "truncated policy"),
        ] {
            let file = dir.path().join(name);
            fs::write(&file, bytes).unwrap();
            let (out, err, code) =
                stdout_of(&["--learned", "--policy", file.to_str().unwrap()], &path);
            assert_eq!(code, Some(0), "{name}: {err}");
            assert_eq!(out, expected_default(SCRIPTS[2]), "{name}");
            assert!(
                err.contains("the policy file is not usable"),
                "{name}: {err}"
            );
            assert!(err.contains(word), "{name}: {err}");
        }
    }

    #[test]
    fn test_SPL_208_a_valid_policy_file_is_read_and_the_next_check_decides() {
        // With a good policy the image is the next check: unset, so the reason names it.
        let dir = TempDir::new().unwrap();
        let path = write(&dir, "ok.sh", SCRIPTS[2]);
        let file = dir.path().join("good.bin");
        fs::write(&file, BanditPolicy::new(3).to_bytes()).unwrap();
        let (out, err, code) = stdout_of(&["--learned", "--policy", file.to_str().unwrap()], &path);
        assert_eq!(code, Some(0), "{err}");
        assert_eq!(out, expected_default(SCRIPTS[2]));
        assert!(err.contains("SELFPLAY_IMAGE is not set"), "{err}");
    }

    #[test]
    fn test_SPL_209_learned_keeps_the_exit_code_of_a_script_that_does_not_parse() {
        let dir = TempDir::new().unwrap();
        let path = write(&dir, "bad.sh", "#!/bin/bash\nif then fi done (\n");
        let (off_out, _, off_code) = stdout_of(&[], &path);
        let (out, _, code) = stdout_of(&["--learned"], &path);
        assert_ne!(off_code, Some(0), "the script must not parse");
        assert_eq!(code, off_code);
        assert_eq!(out, off_out);
    }

    #[test]
    fn test_SPL_210_learned_to_an_output_file_writes_the_rules_only_output() {
        let dir = TempDir::new().unwrap();
        let path = write(&dir, "o.sh", SCRIPTS[17]);
        let target = dir.path().join("out.sh");
        let out = bashrs_cmd()
            .arg("purify")
            .arg(&path)
            .arg("--learned")
            .arg("-o")
            .arg(&target)
            .env_remove("SELFPLAY_IMAGE")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0));
        let written = fs::read_to_string(&target).unwrap();
        // the file holds the purified text without the trailing newline println! adds
        assert_eq!(format!("{written}\n"), expected_default(SCRIPTS[17]));
    }

    #[test]
    fn test_SPL_211_learned_recursive_gives_the_recursive_rules_only_output() {
        let dir = TempDir::new().unwrap();
        for (n, script) in SCRIPTS.iter().take(3).enumerate() {
            write(&dir, &format!("r{n}.sh"), script);
        }
        let run = |extra: &[&str]| {
            let out = bashrs_cmd()
                .arg("purify")
                .arg(dir.path())
                .arg("--recursive")
                .args(extra)
                .env_remove("SELFPLAY_IMAGE")
                .output()
                .unwrap();
            (
                out.status.code(),
                String::from_utf8_lossy(&out.stdout).to_string(),
                String::from_utf8_lossy(&out.stderr).to_string(),
            )
        };
        let (off_code, off_out, _) = run(&[]);
        let (code, out, err) = run(&["--learned"]);
        assert_eq!(code, off_code);
        assert_eq!(code, Some(0));
        // the files are walked in directory order, which differs per run only if the walk does
        let mut a: Vec<&str> = off_out.lines().collect();
        let mut b: Vec<&str> = out.lines().collect();
        a.sort_unstable();
        b.sort_unstable();
        assert_eq!(a, b);
        assert_eq!(err.matches("SELFPLAY_IMAGE is not set").count(), 3, "{err}");
    }

    #[test]
    fn test_SPL_212_help_lists_the_flags() {
        bashrs_cmd()
            .args(["purify", "--help"])
            .assert()
            .success()
            .stdout(predicates::str::contains("--learned"))
            .stdout(predicates::str::contains("--policy"));
    }
}

#[cfg(not(feature = "oracle"))]
#[test]
fn test_SPL_213_learned_without_the_oracle_feature_says_so_and_gives_rules_only_output() {
    let dir = TempDir::new().unwrap();
    for (n, script) in SCRIPTS.iter().take(6).enumerate() {
        let path = write(&dir, &format!("n{n}.sh"), script);
        let (out, err, code) = stdout_of(&["--learned"], &path);
        assert_eq!(code, Some(0), "script {n}: {err}");
        assert_eq!(out, expected_default(script), "script {n}");
        assert!(
            err.contains("unavailable in this build"),
            "script {n}: {err}"
        );
        assert!(err.contains("rules-only output"), "script {n}: {err}");
    }
}
