//! #1411: a here-document in backquotes, with its end word right before the closing backquote.
//!
//! Contract: `.pmat-work/1411/contract.json`.
#![allow(clippy::unwrap_used, deprecated)]

use assert_cmd::Command;

fn output(shell: &str, script: &str) -> String {
    let run = std::process::Command::new(shell)
        .args(["-c", script])
        .output()
        .unwrap();
    assert!(
        run.status.success() && run.stderr.is_empty(),
        "{shell}: {script}\n{run:?}"
    );
    String::from_utf8(run.stdout).unwrap()
}

fn purified(script: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.sh");
    std::fs::write(&path, script).unwrap();
    let mut bashrs = Command::cargo_bin("bashrs").unwrap();
    let done = bashrs.arg("purify").arg(path).assert().success();
    String::from_utf8(done.get_output().stdout.clone()).unwrap()
}

#[test]
fn test_1411_the_end_word_has_its_own_line() {
    for body in [
        "x=`cat <<E\n$(echo a)\nE`\necho \"$x\"\n",
        "x=`cat <<E\nb\nE\n`\necho \"$x\"\n",
        "x=`cat <<'E'\n$b\nE`\necho \"$x\"\n",
        "x=`cat <<-E\n\tb\n\tE`\necho \"$x\"\n",
        "echo \"a `cat <<E\n\"b\"\nE` c\"\n",
        "echo `cat <<E\n1\nE` `cat <<E\n2\nE`\n",
        "x=`echo $((1 << 2))\necho b`\necho \"$x\"\n",
    ] {
        let script = format!("#!/bin/bash\n{body}");
        let result = purified(&script);
        assert_eq!(output("dash", &result), output("bash", &script), "{result}");
    }
}

#[test]
fn test_1411_other_backquotes_keep_their_form() {
    let result = purified("#!/bin/bash\nx=`echo a\necho b`\necho \"$x\"\n");
    assert!(
        result.contains("echo a\necho b)\"") || result.contains("'a'\nprintf '%s\\n' 'b')\""),
        "{result}"
    );
}
