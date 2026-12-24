#![allow(clippy::unwrap_used)]

use super::*;
use proptest::prelude::*;

const CORPUS: &str = include_str!("../../rash/src/corpus/purify_corpus.yaml");
const RESULTS: &str = include_str!("../../rash/src/corpus/purify_corpus_results.json");

#[derive(Deserialize)]
struct Corpus {
    scripts: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    id: String,
    set: String,
    script: String,
}

fn corpus() -> Vec<Entry> {
    serde_saphyr::from_str::<Corpus>(CORPUS).unwrap().scripts
}

fn unescape(html: &str) -> String {
    html.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#x27;", "'")
        .replace("&amp;", "&")
}

/// The text of the first element that starts with `open`.
fn text_of(html: &str, open: &str) -> String {
    let start = html
        .find(open)
        .unwrap_or_else(|| panic!("no {open} in {html}"));
    let rest = &html[start + open.len()..];
    unescape(&rest[..rest.find("</").unwrap()])
}

/// All tags of `html`.
fn tags(html: &str) -> Vec<&str> {
    let ends = |rest: &str| rest.find('>').map_or(rest.len(), |end| end + 1);
    html.match_indices('<')
        .map(|(at, _)| &html[at..][..ends(&html[at..])])
        .collect()
}

/// Every tag that a result may hold. None has a place for text of the script.
const TAGS: &[&str] = &[
    "<p id=\"status\" class=\"empty\" role=\"status\">",
    "<p id=\"status\" class=\"purified\" role=\"status\">",
    "<p id=\"status\" class=\"refused\" role=\"status\">",
    "<pre id=\"purified\">",
    "<pre class=\"before\">",
    "<pre class=\"after\">",
    "<button class=\"brick-button\" data-testid=\"copy\" aria-label=\"Copy\">",
    "<span id=\"copied\" role=\"status\">",
    "<ul id=\"warnings\">",
    "<ol id=\"changes\">",
    "<ul class=\"reasons\">",
    "<section id=\"recorded\">",
    "<p>",
    "<h2>",
    "<h3>",
    "<pre>",
    "<li>",
    "<del>",
    "<ins>",
    "</p>",
    "</h2>",
    "</h3>",
    "</pre>",
    "</li>",
    "</del>",
    "</ins>",
    "</button>",
    "</span>",
    "</ul>",
    "</ol>",
    "</section>",
];

fn assert_only_our_tags(html: &str) {
    for tag in tags(html) {
        assert!(TAGS.contains(&tag), "{tag} in {html}");
    }
}

/// The page shows what `purify` gives for `script`, and nothing else.
fn assert_agrees(script: &str) {
    let html = result_html(script);
    match purify_source(script) {
        Ok(purified) => {
            assert_eq!(text_of(&html, "<pre id=\"purified\">"), purified.code);
            assert_eq!(purified_code(script), purified.code);
            assert_eq!(
                html.matches("<pre class=\"after\">").count(),
                purified.changes.len()
            );
            for warning in &purified.warnings {
                let shown = format!(
                    "<li>Line {}: {}</li>",
                    warning.line,
                    escape_html(&warning.message)
                );
                assert!(html.contains(&shown), "{shown} not in {html}");
            }
        }
        Err(error) => {
            assert_eq!(
                text_of(&html, "<p id=\"status\" class=\"refused\" role=\"status\">"),
                format!("Refused. {error}")
            );
            assert_eq!(purified_code(script), "");
        }
    }
}

#[test]
fn falsify_PSHOW_001_page_shows_the_purified_script() {
    let corpus = corpus();
    assert!(corpus.len() > 80, "{} scripts", corpus.len());
    for entry in corpus {
        assert_agrees(&entry.script);
    }
}

#[test]
fn falsify_PSHOW_003_script_text_is_escaped() {
    let bad = "<script>alert(1)</script><img src=x onerror=\"alert(1)\">";
    for script in [
        // Code, a change, a warning, a refusal
        format!("#!/bin/sh\necho '{bad}'\n"),
        format!("[[ $a == '{bad}' ]] && echo '</pre>'\n"),
        format!("a='{bad}'\necho $a '{bad}'\n"),
        format!("a=('{bad}')\n"),
        format!("echo '{bad}\n"),
        bad.to_string(),
    ] {
        assert_only_our_tags(&result_html(&script));
    }
}

#[test]
fn falsify_PSHOW_006_examples_show_recorded_results() {
    #[derive(Deserialize)]
    struct Results {
        written: Written,
    }
    #[derive(Deserialize)]
    struct Written {
        scripts: Vec<Scored>,
    }
    #[derive(Deserialize)]
    struct Scored {
        id: String,
        verdict: String,
        bash: Option<Recorded>,
    }
    let corpus = corpus();
    let results: Results = serde_json::from_str(RESULTS).unwrap();
    assert!(examples().len() > 5);
    for example in examples() {
        let id = &example.id;
        let entry = corpus.iter().find(|e| &e.id == id).unwrap();
        let result = results
            .written
            .scripts
            .iter()
            .find(|s| &s.id == id)
            .unwrap();
        assert_eq!(
            entry.set, "train",
            "{id} is held out, so it must not be shown"
        );
        assert_eq!(
            entry.script, example.script,
            "{id}: run bashrs-showcase/examples.sh"
        );
        assert_eq!(
            result.bash, example.recorded,
            "{id}: run bashrs-showcase/examples.sh"
        );
        // "Both ended with" is only true for these
        assert_eq!(result.verdict == "same", example.recorded.is_some(), "{id}");
        let html = result_html(&example.script);
        assert_eq!(html.contains("id=\"recorded\""), example.recorded.is_some());
        if let Some(recorded) = &example.recorded {
            let status = format!("Both ended with status {} ", recorded.exit_code);
            assert!(html.contains(&status), "{id}: {html}");
            assert!(
                html.contains(&escape_html(&recorded.stdout)),
                "{id}: {html}"
            );
            for (name, text) in &recorded.files {
                if let Some(name) = name.strip_prefix("//DIR/WORKDIR/") {
                    assert!(html.contains(&format!("<h3>Empty directory {name}</h3>")));
                    continue;
                }
                let file = format!(
                    "<h3>File {}</h3><pre>{}</pre>",
                    escape_html(name),
                    escape_html(text)
                );
                assert!(html.contains(&file), "{id}: {html}");
            }
        }
    }
}

#[test]
fn test_1361_another_script_has_no_recorded_run() {
    let changed = format!("{}echo more\n", examples()[0].script);
    assert!(!result_html(&changed).contains("Recorded run"));
}

#[test]
fn test_1361_recorded_files_are_shown() {
    let with_files = examples().iter().find(|e| {
        let recorded = e.recorded.as_ref();
        recorded.is_some_and(|r| !r.files.is_empty())
    });
    let html = result_html(&with_files.expect("an example that writes files").script);
    assert!(html.contains("<h3>File "), "{html}");
}

#[test]
fn test_1361_each_change_has_its_line_and_reasons() {
    let html = result_html("#!/bin/sh\nx=1\n[[ $x == 1 ]] && echo yes\n");
    assert!(html.contains("Purified, with 1 change."), "{html}");
    assert!(html.contains("<h3>Line 3</h3>"), "{html}");
    let change = &purify_source("#!/bin/sh\nx=1\n[[ $x == 1 ]] && echo yes\n")
        .unwrap()
        .changes[0];
    for why in &change.reasons {
        assert!(html.contains(&escape_html(why)), "{why} not in {html}");
    }
}

#[test]
fn test_1361_sh_script_has_nothing_to_change() {
    let html = result_html("#!/bin/sh\necho hi\n");
    assert!(html.contains("This script is already plain sh."), "{html}");
    assert!(!html.contains("id=\"changes\""), "{html}");
    assert!(!html.contains("id=\"warnings\""), "{html}");
}

#[test]
fn test_1361_empty_and_long_scripts() {
    for empty in ["", " \n\t"] {
        assert!(result_html(empty).contains("Type a script"));
    }
    let longest = "#".repeat(MOST_BYTES);
    assert!(result_html(&longest).contains("id=\"purified\""));
    assert!(result_html(&(longest + "#")).contains("up to 64 KB"));
}

#[test]
fn test_1361_stopped_message_uses_only_our_tags() {
    assert_only_our_tags(&stopped_html());
    assert!(stopped_html().contains("please report"));
}

#[test]
fn test_1361_example_by_id() {
    assert_eq!(example("args.flags"), examples().first());
    assert_eq!(example("no.such"), None);
}

#[test]
fn test_1361_index_is_complete_without_the_module() {
    let html = index_html();
    let first = &examples()[0];
    assert!(!html.contains("{{"), "{html}");
    assert!(html.contains(&result_html(&first.script)));
    assert!(html.contains(&format!(
        "disabled>\n{}</textarea>",
        escape_html(&first.script)
    )));
    assert!(html.contains(&format!("bashrs {}.", env!("CARGO_PKG_VERSION"))));
    for e in examples() {
        assert!(
            html.contains(&format!("<option value=\"{}\"", e.id)),
            "{}",
            e.id
        );
    }
    // The selectors that `dom` looks up
    for id in ["script", "result", "examples", "loading", "copied"] {
        assert_eq!(html.matches(&format!(" id=\"{id}\"")).count(), 1, "{id}");
    }
    for (selector, id) in [
        (SCRIPT, "script"),
        (RESULT, "result"),
        (EXAMPLES, "examples"),
        (COPIED, "copied"),
    ] {
        assert_eq!(selector, format!("#{id}"));
    }
    assert!(html.contains(&COPY[1..COPY.len() - 1].replace('=', "=\"")));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(300))]

    #[test]
    fn prop_PSHOW_003_only_our_tags(
        parts in prop::collection::vec(prop::sample::select(vec![
            "<", ">", "&", "\"", "'", "`", "$x", "$(", ")", "[[ ", " ]]", "\n", " ", ";", "=", "a", "é",
            "echo ", "<b>", "</pre>", "&lt;", "<<E\n", "\nE\n", "((", "))", "{a,b}", "{{script}}",
        ]), 0..24)
    ) {
        let script = parts.concat();
        assert_only_our_tags(&result_html(&script));
        if !script.trim().is_empty() {
            assert_agrees(&script);
        }
    }
}

#[test]
fn test_1361_copy_says_whether_it_worked() {
    assert_eq!(copied(true), "Copied");
    assert!(copied(false).contains("Select the script"));
}
