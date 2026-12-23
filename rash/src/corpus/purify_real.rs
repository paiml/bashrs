//! Real scripts for the bash corpus of `purify` (#1362).
//!
//! `bashrs-oracle/data/wild-bash-manifest.tsv` lists some by link and checksum, and
//! `scripts/fetch-wild-bash.sh` fetches them. Real scripts install software and change settings,
//! so they are purified but never run. A verdict only says whether `sh` can read the result,
//! not whether it does the same.

use std::io::Write;
use std::process::{Command, Stdio};

use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase", tag = "verdict", content = "detail")]
pub enum Verdict {
    /// Purified, and `sh` can read the result
    Purified,
    /// `purify` stopped, with this message
    Refused(String),
    /// `sh` cannot read the purified script; what it says
    Unreadable(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Scored {
    /// Below the directory that was given
    pub path: String,
    #[serde(flatten)]
    pub verdict: Verdict,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Score {
    pub purified: usize,
    pub refused: usize,
    pub unreadable: usize,
    pub scripts: Vec<Scored>,
}

/// Purifies every script, given as its path and its text. Runs none of them.
#[contract("purify-corpus-v1", equation = "real_verdict")]
pub fn score(
    scripts: &[(String, String)],
    purify: impl Fn(&str) -> Result<String, String>,
) -> std::io::Result<Score> {
    let mut score = Score::default();
    for (path, text) in scripts {
        let verdict = match purify(text) {
            Err(message) => Verdict::Refused(message),
            Ok(purified) => read_by_sh(&purified)?,
        };
        match verdict {
            Verdict::Purified => score.purified += 1,
            Verdict::Refused(_) => score.refused += 1,
            Verdict::Unreadable(_) => score.unreadable += 1,
        }
        let path = path.clone();
        score.scripts.push(Scored { path, verdict });
    }
    Ok(score)
}

/// `sh -n` reads a script and runs nothing.
fn read_by_sh(script: &str) -> std::io::Result<Verdict> {
    let mut child = Command::new("sh")
        .arg("-n")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        // `sh` stops reading at a syntax error, and then this write can fail.
        let _ = stdin.write_all(script.as_bytes());
    }
    let output = child.wait_with_output()?;
    if output.status.success() {
        return Ok(Verdict::Purified);
    }
    let message = String::from_utf8_lossy(&output.stderr);
    Ok(Verdict::Unreadable(message.trim().to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn script(text: &str) -> Vec<(String, String)> {
        vec![("owner/tool/run.sh".to_owned(), text.to_owned())]
    }

    /// F-PCORPUS-005
    #[test]
    fn falsify_PCORPUS_005_real_scripts_are_read_and_not_run() {
        let dir = tempfile::tempdir().expect("a directory");
        let file = dir.path().join("made");
        let touch = format!("echo made > '{}'\n", file.display());
        let score = score(&script(&touch), |text| Ok(text.to_owned())).expect("a score");
        assert_eq!((score.purified, score.refused, score.unreadable), (1, 0, 0));
        assert!(!file.exists(), "the script was run");
    }

    #[test]
    fn test_1362_a_result_that_sh_cannot_read_is_counted() {
        let long = "echo a\n".repeat(40_000);
        for text in ["if true; then\n", "a=(1 2)\n", &format!("fi\n{long}")] {
            let score = score(&script("echo a"), |_| Ok(text.to_owned())).expect("a score");
            assert_eq!((score.purified, score.refused, score.unreadable), (0, 0, 1));
            let Verdict::Unreadable(message) = &score.scripts[0].verdict else {
                panic!("{:?}", score.scripts[0]);
            };
            assert!(!message.is_empty());
        }
    }

    #[test]
    fn test_1362_a_refused_real_script_keeps_the_reason() {
        let score = score(&script("a=(1)"), |_| Err("line 1: an array".to_owned()));
        let json = serde_json::to_value(score.expect("a score")).expect("JSON");
        let expected = serde_json::json!({
            "purified": 0, "refused": 1, "unreadable": 0,
            "scripts": [{
                "path": "owner/tool/run.sh",
                "verdict": "refused",
                "detail": "line 1: an array",
            }],
        });
        assert_eq!(json, expected);
    }
}
