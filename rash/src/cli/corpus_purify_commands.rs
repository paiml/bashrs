//! `bashrs corpus purify`: the score of `purify` on its own bash corpus (#1362).

use crate::bash_transpiler::source_purify::purify_source;
use crate::cli::args::{CorpusOutputFormat, CorpusSetArg};
use crate::corpus::purify_corpus::{entries, score, Score, Scored, Set, Verdict};
use crate::models::{Error, Result};

pub(crate) fn corpus_purify(format: &CorpusOutputFormat, set: Option<&CorpusSetArg>) -> Result<()> {
    let set = set.map(|s| match s {
        CorpusSetArg::Train => Set::Train,
        CorpusSetArg::Heldout => Set::Heldout,
    });
    let entries = entries(set).map_err(Error::Internal)?;
    let purify = |source: &str| {
        purify_source(source)
            .map(|p| p.code)
            .map_err(|e| e.to_string())
    };
    let score = score(&entries, purify)?;
    match format {
        CorpusOutputFormat::Human => print!("{}", report(&score)),
        CorpusOutputFormat::Json => {
            let json =
                serde_json::to_string_pretty(&score).map_err(|e| Error::Internal(e.to_string()))?;
            println!("{json}");
        }
    }
    if score.unexpected == 0 {
        return Ok(());
    }
    Err(Error::Validation(format!(
        "{} of {} scripts got another result than expected",
        score.unexpected,
        score.scripts.len()
    )))
}

fn report(score: &Score) -> String {
    let mut out = format!(
        "purify corpus: {} scripts\n  same behaviour  {}\n  refused         {}\n  wrong           {}\n",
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
        let score = Score {
            same: 2,
            refused: 1,
            wrong: 1,
            unexpected: 3,
            scripts: vec![
                scored("fine", Verdict::Same, true),
                scored("kept", Verdict::Same, false),
                scored("no", Verdict::Refused("line 1: x".to_owned()), false),
                scored(
                    "bad",
                    Verdict::Wrong(vec!["stdout differs".to_owned()]),
                    false,
                ),
            ],
        };
        assert_eq!(
            report(&score),
            "purify corpus: 4 scripts\n  same behaviour  2\n  refused         1\n  wrong           1\n  \
             kept: purified, but should be refused\n  no: refused: line 1: x\n  bad: wrong: stdout differs\n"
        );
    }
}
