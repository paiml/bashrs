#![allow(clippy::unwrap_used)]

use super::*;
use crate::bash_transpiler::source_purify::purify_source;
use std::collections::BTreeSet;

fn purify(source: &str) -> Result<String, String> {
    purify_source(source)
        .map(|p| p.code)
        .map_err(|e| e.to_string())
}

fn entry(expect: Expect, script: &str) -> Entry {
    Entry {
        id: "planted".to_owned(),
        set: Set::Train,
        expect,
        names: None,
        from: None,
        since: "8.1.0".to_owned(),
        script: script.to_owned(),
    }
}

/// The recorded results, written by `bashrs corpus purify --format json`.
const RESULTS: &str = include_str!("purify_corpus_results.json");

/// F-PCORPUS-001
#[test]
fn falsify_PCORPUS_001_no_script_is_wrong() {
    let results = score_all(None, None, purify).unwrap();
    for score in [&results.written, &results.generated] {
        let bad: Vec<_> = score.scripts.iter().filter(|s| !s.as_expected).collect();
        assert!(bad.is_empty(), "{bad:#?}");
        assert_eq!((score.wrong, score.unexpected), (0, 0));
    }
    let json = serde_json::to_string_pretty(&results).unwrap();
    assert_eq!(json, RESULTS.trim_end(), "the recorded results are old");
}

/// F-PCORPUS-002
#[test]
fn falsify_PCORPUS_002_a_planted_wrong_rewrite_is_counted() {
    let planted = [
        ("echo a", "echo b", "stdout"),
        ("exit 3", "exit 4", "exit"),
        ("echo a > f", "echo a > g", "file"),
        ("echo a > f", "echo b > f", "file"),
        (
            "cd \"$(dirname \"$0\")\"; echo a > f",
            "cd \"$(dirname \"$0\")\"; echo b > f",
            "file",
        ),
    ];
    for (script, wrong, finding) in planted {
        let score = score(&[entry(Expect::Same, script)], |_| Ok(wrong.to_owned())).unwrap();
        assert_eq!((score.same, score.wrong, score.unexpected), (0, 1, 1));
        let Verdict::Wrong(found) = &score.scripts[0].verdict else {
            panic!("{script} is not wrong");
        };
        assert!(found.iter().any(|f| f.contains(finding)), "{found:?}");
    }
}

/// F-PCORPUS-002: a script is a file, so that a line too many in its header shows
#[test]
fn falsify_PCORPUS_002_a_script_can_read_itself() {
    let script = "#!/bin/bash\n# Usage: tool FILE\nsed -n '2p' \"$0\"\n";
    let kept = score(&[entry(Expect::Same, script)], |s| Ok(s.to_owned())).unwrap();
    assert_eq!(kept.same, 1);
    let shown = kept.scripts[0].bash.as_ref().unwrap();
    assert_eq!(
        (shown.stdout.as_str(), shown.exit_code),
        ("# Usage: tool FILE\n", 0)
    );
    assert!(shown.files.is_empty(), "the script itself is no result");
    let moved = |s: &str| Ok(s.replacen('\n', "\n# shellcheck disable=SC3043\n", 1));
    let wrong = score(&[entry(Expect::Same, script)], moved).unwrap();
    assert_eq!(wrong.wrong, 1);
}

/// F-PCORPUS-003
#[test]
fn falsify_PCORPUS_003_a_refusal_is_never_the_same() {
    let refuse = |_: &str| Err("line 1: no".to_owned());
    let refused = score(&[entry(Expect::Same, "echo a")], refuse).unwrap();
    assert_eq!((refused.refused, refused.unexpected), (1, 1));
    let mut asked = entry(Expect::Refused, "echo a");
    asked.names = Some("line 1".to_owned());
    assert_eq!(score(&[asked.clone()], refuse).unwrap().unexpected, 0);
    asked.names = Some("line 2".to_owned());
    assert_eq!(score(&[asked.clone()], refuse).unwrap().unexpected, 1);
    // A script that should be refused but is purified, even correctly
    let kept = score(&[asked], |s| Ok(s.to_owned())).unwrap();
    assert_eq!((kept.same, kept.unexpected), (1, 1));
}

/// F-PCORPUS-004
#[test]
fn falsify_PCORPUS_004_sets_are_apart() {
    let mut all = written(None).unwrap();
    let (train, held) = (
        written(Some(Set::Train)).unwrap(),
        written(Some(Set::Heldout)).unwrap(),
    );
    assert_eq!(train.len() + held.len(), all.len());
    assert!(held.len() * 5 >= all.len(), "at least a fifth is held out");
    // A learner can make random scripts itself, so none of them is held out
    assert!(generated(Some(Set::Heldout)).unwrap().is_empty());
    all.extend(generated(None).unwrap());
    let ids: BTreeSet<_> = all.iter().map(|e| &e.id).collect();
    let texts: BTreeSet<_> = all.iter().map(|e| &e.script).collect();
    assert_eq!((ids.len(), texts.len()), (all.len(), all.len()));
    for e in &all {
        assert_eq!(e.expect == Expect::Refused, e.names.is_some(), "{}", e.id);
        let numbers: Vec<_> = e.since.split('.').map(str::parse::<u32>).collect();
        assert!(
            numbers.len() == 3 && numbers.iter().all(Result::is_ok),
            "{}",
            e.id
        );
    }
}

#[test]
fn test_1362_a_script_that_never_ends_is_stopped() {
    let endless = |_: &str| Ok("while :; do sleep 1; done".to_owned());
    let score = score(&[entry(Expect::Same, "exit 0")], endless).unwrap();
    assert_eq!(score.wrong, 1);
}
