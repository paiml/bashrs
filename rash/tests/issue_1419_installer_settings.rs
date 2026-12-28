//! #1419: `installer.toml` says what a run does.
//!
//! Contract: `.pmat-work/1419/contract.json`.
#![allow(clippy::unwrap_used)]

use std::time::{Duration, Instant};
use tempfile::TempDir;

struct Run {
    code: Option<i32>,
    text: String,
}

fn installer(folder: &TempDir, command: &[&str], toml: &str) -> Run {
    let toml = format!("[installer]\nname = \"demo\"\nversion = \"1.0.0\"\n{toml}");
    std::fs::write(folder.path().join("installer.toml"), toml).unwrap();
    let mut bashrs = assert_cmd::cargo_bin_cmd!("bashrs");
    bashrs
        .current_dir(folder.path())
        .arg("installer")
        .args(command);
    let output = bashrs.env("OUTER", "outer").output().unwrap();
    let text = [output.stdout, output.stderr].concat();
    Run {
        code: output.status.code(),
        text: String::from_utf8(text).unwrap(),
    }
}

fn run(folder: &TempDir, toml: &str) -> Run {
    installer(folder, &["run", "."], toml)
}

fn step(id: &str, script: &str, more: &str) -> String {
    let head = format!("[[step]]\nid = \"{id}\"\nname = \"{id}\"\naction = \"script\"\n{more}\n");
    format!("{head}[step.script]\ncontent = '''\n{script}\n'''\n")
}

fn read(folder: &TempDir, name: &str) -> String {
    std::fs::read_to_string(folder.path().join(name)).unwrap_or_default()
}

#[test]
fn test_1419_a_timeout_stops_the_step_and_its_programs() {
    let folder = TempDir::new().unwrap();
    let start = Instant::now();
    let script = "(sleep 4; touch late) & sleep 30";
    let run = run(
        &folder,
        &step("a", script, "timing = { timeout = \"500ms\" }"),
    );
    assert_eq!(run.code, Some(1), "{}", run.text);
    assert!(run.text.contains("stopped after 500ms"), "{}", run.text);
    assert!(
        start.elapsed() < Duration::from_secs(4),
        "{:?}",
        start.elapsed()
    );
    std::thread::sleep(Duration::from_secs(5).saturating_sub(start.elapsed()));
    assert!(!folder.path().join("late").exists());
}

/// A program in the background that still holds one of the two outputs is part of the step.
#[test]
fn test_1419_a_timeout_stops_what_the_step_left_behind() {
    for closed in ["2>/dev/null", ">/dev/null"] {
        let folder = TempDir::new().unwrap();
        let start = Instant::now();
        let script = format!("sleep 20 {closed} &");
        let run = run(
            &folder,
            &step("a", &script, "timing = { timeout = \"500ms\" }"),
        );
        assert!(run.text.contains("stopped after 500ms"), "{}", run.text);
        assert!(start.elapsed() < Duration::from_secs(15), "{closed}");
    }
}

#[test]
fn test_1419_a_step_within_its_timeout_keeps_its_output() {
    let folder = TempDir::new().unwrap();
    let script = "i=0; while [ $i -lt 20000 ]; do echo 0123456789; i=$((i+1)); done > /dev/stdout";
    let run = run(
        &folder,
        &step("a", script, "timing = { timeout = \"60s\" }"),
    );
    assert_eq!(run.code, Some(0), "{}", run.text);
    assert!(run.text.contains("Output: 0123456789"), "{}", run.text);
}

#[test]
fn test_1419_a_failed_step_runs_again() {
    let folder = TempDir::new().unwrap();
    let script = "echo x >> n; [ \"$(wc -l < n)\" -ge 3 ]";
    let retry =
        |count: u32| format!("timing = {{ retry = {{ count = {count}, delay = \"100ms\" }} }}");
    let start = Instant::now();
    let good = run(&folder, &step("a", script, &retry(5)));
    assert_eq!(good.code, Some(0), "{}", good.text);
    assert_eq!(read(&folder, "n"), "x\nx\nx\n");
    assert!(good.text.contains("ran 3 times"), "{}", good.text);
    assert!(start.elapsed() >= Duration::from_millis(200));

    let start = Instant::now();
    let wait = "timing = { retry = { count = 1, delay = \"30s\" } }";
    let first = run(&folder, &step("a", ":", wait));
    assert_eq!(first.code, Some(0), "{}", first.text);
    assert!(!first.text.contains(" times"), "{}", first.text);
    assert!(start.elapsed() < Duration::from_secs(20));

    std::fs::remove_file(folder.path().join("n")).unwrap();
    let bad = run(&folder, &step("a", script, &retry(1)));
    assert_eq!(bad.code, Some(1), "{}", bad.text);
    assert_eq!(read(&folder, "n"), "x\nx\n");
}

#[test]
fn test_1419_what_happens_after_a_failure() {
    let folder = TempDir::new().unwrap();
    let after = |action: &str| {
        let more = format!("on_failure = {{ action = \"{action}\", message = \"ask Ops\" }}");
        let toml = step("a", "exit 3", &more)
            + &step("b", "echo b >> ran", "")
            + &step("c", "echo c >> ran", "depends_on = [\"a\"]");
        run(&folder, &toml)
    };
    for action in ["stop", "abort"] {
        let run = after(action);
        assert_eq!(run.code, Some(1), "{}", run.text);
        assert!(run.text.contains("ask Ops"), "{}", run.text);
        assert_eq!(read(&folder, "ran"), "", "{action}");
    }
    let run = after("continue");
    assert_eq!(read(&folder, "ran"), "b\n");
    assert_eq!(run.code, Some(1), "{}", run.text);
    assert!(
        run.text.contains("needs step `a`, which failed"),
        "{}",
        run.text
    );

    let toml = step("a", "exit 3", "on_failure = { action = \"continue\" }") + &step("b", ":", "");
    let run = self::run(&folder, &toml);
    assert_eq!(run.code, Some(0), "{}", run.text);
    assert!(run.text.contains("except for `a`"), "{}", run.text);
    assert!(!run.text.contains("completed successfully"), "{}", run.text);
}

#[test]
fn test_1419_a_checkpoint_puts_things_back() {
    let folder = TempDir::new().unwrap();
    let state = "checkpoint = { enabled = true, state_files = [\"old\", \"new\", \"none\"], rollback = \"echo r >> log\" }";
    let toml = |end: &str, more: &str| {
        step(
            "a",
            &format!("echo 2 > old; echo 2 > new; {end}"),
            &format!("{state}\n{more}"),
        )
    };
    let old = folder.path().join("old");
    let kept = "on_failure = { action = \"stop\", preserve_state = true }";
    for (end, more, files, log) in [
        ("exit 1", "", ["1\n", ""], "r\n"),
        ("exit 1", kept, ["2\n", "2\n"], ""),
        ("exit 0", "", ["2\n", "2\n"], ""),
    ] {
        std::fs::write(&old, "1\n").unwrap();
        let _ = std::fs::remove_file(folder.path().join("new"));
        let _ = std::fs::remove_file(folder.path().join("log"));
        let run = run(&folder, &toml(end, more));
        assert_eq!(run.code, Some(i32::from(end == "exit 1")), "{}", run.text);
        assert_eq!(
            [read(&folder, "old"), read(&folder, "new")],
            files,
            "{end} {more}"
        );
        assert!(!run.text.contains("could not"), "{}", run.text);
        assert_eq!(read(&folder, "log"), log, "{end} {more}");
    }
    let off = toml("exit 1", "").replace("enabled = true", "enabled = false");
    std::fs::write(&old, "1\n").unwrap();
    assert_eq!(run(&folder, &off).code, Some(1));
    assert_eq!(
        (read(&folder, "old"), read(&folder, "log")),
        ("2\n".into(), String::new())
    );
}

#[test]
fn test_1419_variables_reach_the_scripts_and_the_conditions() {
    let folder = TempDir::new().unwrap();
    let head =
        "[installer.environment]\nA = \"1\"\nB = { from_env = \"OUTER\", required = true }\n\
                C = { default = \"c\", validate = \"[a-z]\" }\n";
    let more = "environment = { C = \"own\", D = { from_env = \"A\" } }\n\
                postconditions = { command_succeeds = \"[ $C = own ]\", env_matches = { C = \"o.n\" } }";
    let toml = format!(
        "{head}{}{}",
        step("a", "echo $A $B $C $D > a", more),
        step("b", "echo $C > b", "")
    );
    let run = run(&folder, &toml);
    assert_eq!(run.code, Some(0), "{}", run.text);
    assert!(!run.text.contains("no effect"), "{}", run.text);
    assert_eq!(read(&folder, "a"), "1 outer own 1\n");
    assert_eq!(read(&folder, "b"), "c\n");
}

#[test]
fn test_1419_a_run_that_cannot_work_changes_nothing() {
    let folder = TempDir::new().unwrap();
    let first = step("a", "touch ran", "");
    for (head, more, wanted) in [
        (
            "[installer.requirements]\nos = [\"plan9\"]\n",
            "",
            "is for `plan9`",
        ),
        (
            "[installer.requirements]\narch = [\"pdp11\"]\n",
            "",
            "is for `pdp11`",
        ),
        (
            "[installer.environment]\nA = { required = true }\n",
            "",
            "`A` is required",
        ),
        (
            "",
            "environment = { A = { required = true } }",
            "`A` is required",
        ),
        (
            "",
            "environment = { A = { default = \"1\", validate = \"x\" } }",
            "does not match `x`",
        ),
    ] {
        let toml = format!("{head}{first}{}", step("b", ":", more));
        let run = run(&folder, &toml);
        assert_eq!(run.code, Some(1), "{toml}: {}", run.text);
        assert!(run.text.contains(wanted), "{toml}: {}", run.text);
        let checked = installer(&folder, &["validate", "."], &toml);
        assert_eq!(checked.code, Some(0), "{toml}: {}", checked.text);
    }
    for more in [
        "timing = { timeout = \"soon\" }",
        "uses_artifacts = { artifacts = [\"x\"] }",
    ] {
        for command in ["run", "validate", "test"] {
            let toml = format!("{first}{}", step("b", ":", more));
            let run = installer(&folder, &[command, "."], &toml);
            assert_eq!(run.code, Some(1), "{command} {more}: {}", run.text);
        }
    }
    assert!(!folder.path().join("ran").exists());
}

#[test]
fn test_1419_conditions_are_checked() {
    let folder = TempDir::new().unwrap();
    let user = std::process::Command::new("id")
        .arg("-un")
        .output()
        .unwrap();
    let user = String::from_utf8(user.stdout).unwrap().trim().to_string();
    let group = std::process::Command::new("id")
        .arg("-gn")
        .output()
        .unwrap();
    let group = String::from_utf8(group.stdout).unwrap().trim().to_string();
    let in_group = |group: &str| {
        format!(
            "postconditions = {{ user_in_group = {{ user = \"{user}\", group = \"{group}\" }} }}"
        )
    };
    let verify = |cmd: &str, expect: &str| {
        format!("verification = {{ commands = [{{ cmd = \"{cmd}\", expect = \"{expect}\" }}] }}")
    };
    for (more, passes) in [
        (
            "postconditions = { file_mode = \"f:640\" }".to_string(),
            true,
        ),
        (
            "postconditions = { file_mode = \"f:644\" }".to_string(),
            false,
        ),
        (
            "postconditions = { file_mode = \"none:644\" }".to_string(),
            false,
        ),
        (
            "preconditions = { file_exists = \"installer.toml\" }".to_string(),
            true,
        ),
        (
            "preconditions = { file_exists = \"none\" }".to_string(),
            false,
        ),
        (
            "preconditions = { file_exists = \"installer.toml\", command_succeeds = \"false\" }"
                .to_string(),
            false,
        ),
        (in_group(&group), true),
        (in_group("no-such-group"), false),
        (
            "preconditions = { env_matches = { OUTER = \"out.*\" } }".to_string(),
            true,
        ),
        (
            "preconditions = { env_matches = { OUTER = \"out\" } }".to_string(),
            false,
        ),
        (
            "postconditions = { env_matches = { NOT_SET = \".+\" } }".to_string(),
            false,
        ),
        (verify("echo v1.2", "1.2"), true),
        (verify("echo v1.2", "1.3"), false),
        (verify("echo v1.2; exit 1", "1.2"), false),
    ] {
        let run = run(&folder, &step("a", "touch f; chmod 640 f", &more));
        assert_eq!(run.code, Some(i32::from(!passes)), "{more}: {}", run.text);
    }
}

#[test]
fn test_1419_an_artifact_is_checked_before_a_step_gets_it() {
    let folder = TempDir::new().unwrap();
    let file = folder.path().join("tool.sh");
    std::fs::write(&file, "echo tool\n").unwrap();
    let sums = std::process::Command::new("sha256sum")
        .arg("tool.sh")
        .current_dir(folder.path())
        .output();
    let sums = String::from_utf8(sums.unwrap().stdout).unwrap();
    std::fs::write(folder.path().join("SUMS"), &sums).unwrap();
    let hash = sums.split(' ').next().unwrap();
    let toml = |hash: &str| {
        let url = format!("file://{}", file.display());
        let artifact = format!("[[artifact]]\nid = \"my-tool\"\nurl = \"{url}\"\n{hash}\n");
        let uses = "uses_artifacts = { artifacts = [\"my-tool\"] }";
        artifact + &step("a", "sh \"$ARTIFACT_my_tool\" > out", uses)
    };
    let url = format!("sha256_url = \"file://{}/SUMS\"", folder.path().display());
    for right in [format!("sha256 = \"{hash}\""), url] {
        let run = run(&folder, &toml(&right));
        assert_eq!(run.code, Some(0), "{}", run.text);
        assert!(!run.text.contains("no effect"), "{}", run.text);
        assert_eq!(read(&folder, "out"), "tool\n");
        std::fs::remove_file(folder.path().join("out")).unwrap();
        std::fs::remove_dir_all(folder.path().join(".checkpoint")).unwrap();
    }
    let wrong = format!("sha256 = \"{}\"", "0".repeat(64));
    let signed = format!("sha256 = \"{hash}\"\nsignature = \"x\"");
    for (hash, wanted) in [
        (wrong.as_str(), "has the SHA-256"),
        ("", "needs a `sha256`"),
    ] {
        let run = run(&folder, &toml(hash));
        assert_eq!(run.code, Some(1), "{}", run.text);
        assert!(run.text.contains(wanted), "{}", run.text);
        assert!(!folder.path().join("out").exists());
    }
    let run = run(&folder, &toml(&signed));
    assert!(
        run.text.contains("no effect: `artifact.signature`"),
        "{}",
        run.text
    );
}

#[test]
fn test_1419_two_runs_do_not_hold_one_resource() {
    let folder = TempDir::new().unwrap();
    let name = folder
        .path()
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let script = "mkdir ../busy || exit 1; sleep 0.3; rmdir ../busy";
    let more = format!("constraints = {{ exclusive_resource = \"{name}\" }}");
    let codes: Vec<_> = std::thread::scope(|scope| {
        let start = |n: usize| {
            let own = folder.path().join(n.to_string());
            std::fs::create_dir(&own).unwrap();
            let toml = format!(
                "[installer]\nname = \"n\"\nversion = \"1\"\n{}",
                step("a", script, &more)
            );
            std::fs::write(own.join("installer.toml"), toml).unwrap();
            let mut bashrs = assert_cmd::cargo_bin_cmd!("bashrs");
            bashrs.args(["installer", "run"]).arg(own);
            scope.spawn(move || bashrs.output().unwrap().status.code())
        };
        let runs: Vec<_> = (0..4).map(start).collect();
        runs.into_iter().map(|run| run.join().unwrap()).collect()
    });
    assert_eq!(codes, [Some(0); 4]);
}
