//! `bashrs corpus purify`: the score of `purify` on its own bash corpus (#1362).

use std::path::{Path, PathBuf};

use crate::bash_transpiler::source_purify::purify_source;
use crate::cli::args::{CorpusOutputFormat, CorpusSetArg};
use crate::cli::logic::is_shell_script_file;
use crate::corpus::purify_corpus::{score_all, Results, Score, Scored, Set, Verdict};
use crate::corpus::purify_real;
use crate::models::{Error, Result};

/// Scores the corpus, and the shell scripts below `real`.
pub(crate) fn corpus_purify(
    format: &CorpusOutputFormat,
    set: Option<&CorpusSetArg>,
    real: Option<&Path>,
) -> Result<()> {
    let set = set.map(|s| match s {
        CorpusSetArg::Train => Set::Train,
        CorpusSetArg::Heldout => Set::Heldout,
    });
    let real = real.map(scripts_below).transpose()?;
    let purify = |source: &str| {
        purify_source(source)
            .map(|p| p.code)
            .map_err(|e| e.to_string())
    };
    let results = score_all(set, real.as_deref(), purify)?;
    match format {
        CorpusOutputFormat::Human => print!("{}", report(&results)),
        CorpusOutputFormat::Json => {
            let json = serde_json::to_string_pretty(&results);
            println!("{}", json.map_err(|e| Error::Internal(e.to_string()))?);
        }
    }
    check(&results)
}

/// The path and the text of each shell script below `dir`, sorted by path
fn scripts_below(dir: &Path) -> Result<Vec<(String, String)>> {
    let mut scripts = Vec::new();
    for path in files_below(dir)? {
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            // Not text, such as a picture. A `.sh` file has to be text.
            Err(_) if !is_shell_script_file(&path, "") => continue,
            Err(e) => return Err(Error::Validation(format!("{}: {e}", path.display()))),
        };
        if is_shell_script_file(&path, &text) {
            let name = path.strip_prefix(dir).unwrap_or(&path);
            scripts.push((name.display().to_string(), text));
        }
    }
    if scripts.is_empty() {
        let message = format!("no shell script below {}", dir.display());
        return Err(Error::Validation(message));
    }
    scripts.sort();
    Ok(scripts)
}

/// Every file below `dir`, except those of git
fn files_below(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_file() {
            files.push(path);
        } else if path.is_dir() && !path.is_symlink() && !path.ends_with(".git") {
            files.extend(files_below(&path)?);
        }
    }
    Ok(files)
}

/// An error if a script of the corpus got another verdict than it asks for, or if `sh` cannot
/// read a purified real script.
fn check(results: &Results) -> Result<()> {
    let scores = [&results.written, &results.generated];
    let unexpected: usize = scores.iter().map(|s| s.unexpected).sum();
    if unexpected > 0 {
        let all: usize = scores.iter().map(|s| s.scripts.len()).sum();
        return Err(Error::Validation(format!(
            "{unexpected} of {all} scripts got another result than expected"
        )));
    }
    match results.real.as_ref().map_or(0, |real| real.unreadable) {
        0 => Ok(()),
        count => Err(Error::Validation(format!(
            "sh cannot read {count} of the purified real scripts"
        ))),
    }
}

fn report(results: &Results) -> String {
    let mut out = group("purify corpus", &results.written);
    if !results.generated.scripts.is_empty() {
        out.push_str(&group("random scripts", &results.generated));
    }
    if let Some(real) = &results.real {
        out.push_str(&real_group(real));
    }
    out
}

fn group(name: &str, score: &Score) -> String {
    let mut out = format!(
        "{name}: {} scripts\n  same behaviour  {}\n  refused         {}\n  wrong           {}\n",
        score.scripts.len(),
        score.same,
        score.refused,
        score.wrong
    );
    for scored in score.scripts.iter().filter(|s| !s.as_expected) {
        out.push_str(&unexpected(scored));
    }
    out
}

fn unexpected(scored: &Scored) -> String {
    let what = match &scored.verdict {
        Verdict::Same => "purified, but should be refused".to_owned(),
        Verdict::Refused(message) => format!("refused: {message}"),
        Verdict::Wrong(findings) => format!("wrong: {}", findings.join(", ")),
    };
    format!("  {}: {what}\n", scored.id)
}

fn real_group(score: &purify_real::Score) -> String {
    use purify_real::Verdict;
    let mut out = format!(
        "real scripts, not run: {} scripts\n  purified        {}\n  refused         {}\n  sh cannot read  {}\n",
        score.scripts.len(),
        score.purified,
        score.refused,
        score.unreadable
    );
    for scored in &score.scripts {
        let what = match &scored.verdict {
            Verdict::Purified => continue,
            Verdict::Refused(message) => format!("refused: {message}"),
            Verdict::Unreadable(message) => format!("sh cannot read it: {message}"),
        };
        out.push_str(&format!("  {}: {what}\n", scored.path));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scored(id: &str, verdict: Verdict, as_expected: bool) -> Scored {
        Scored {
            id: id.to_owned(),
            set: Set::Train,
            verdict,
            as_expected,
            bash: None,
        }
    }

    #[test]
    fn test_1362_report_names_each_unexpected_script() {
        let bad = Verdict::Wrong(vec!["stdout differs".to_owned()]);
        let written = Score {
            same: 2,
            refused: 1,
            unexpected: 2,
            scripts: vec![
                scored("fine", Verdict::Same, true),
                scored("kept", Verdict::Same, false),
                scored("no", Verdict::Refused("line 1: x".to_owned()), false),
            ],
            ..Score::default()
        };
        let generated = Score {
            wrong: 1,
            unexpected: 1,
            scripts: vec![scored("bad", bad, false)],
            ..Score::default()
        };
        let results = Results {
            written,
            generated,
            real: None,
        };
        assert_eq!(
            report(&results),
            "purify corpus: 3 scripts\n  same behaviour  2\n  refused         1\n  wrong           0\n  \
             kept: purified, but should be refused\n  no: refused: line 1: x\n\
             random scripts: 1 scripts\n  same behaviour  0\n  refused         0\n  wrong           1\n  \
             bad: wrong: stdout differs\n"
        );
        let error = check(&results).expect_err("three are unexpected");
        assert!(error.to_string().contains("3 of 4 scripts"), "{error}");
    }

    #[test]
    fn test_1362_real_scripts_are_reported_apart() {
        let scripts = ["a/ok.sh", "a/array.sh", "a/bad.sh"].map(|p| (p.to_owned(), p.to_owned()));
        let purify = |text: &str| match text {
            "a/array.sh" => Err("line 1: the array".to_owned()),
            "a/bad.sh" => Ok("fi".to_owned()),
            _ => Ok("echo".to_owned()),
        };
        let mut results = Results {
            real: Some(purify_real::score(&scripts, purify).expect("a score")),
            ..Results::default()
        };
        let text = report(&results);
        assert!(text.starts_with("purify corpus: 0 scripts\n"), "{text}");
        assert!(!text.contains("random"), "{text}");
        let expected =
            "real scripts, not run: 3 scripts\n  purified        1\n  refused         1\n  \
                        sh cannot read  1\n  a/array.sh: refused: line 1: the array\n  \
                        a/bad.sh: sh cannot read it: ";
        assert!(text.contains(expected), "{text}");
        let error = check(&results).expect_err("sh cannot read one");
        assert!(error.to_string().contains("cannot read 1 of"), "{error}");
        results.real = None;
        check(&results).expect("nothing is wrong");
    }
}
