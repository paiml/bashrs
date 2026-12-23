//! What the page shows for a script.

use bashrs::bash_transpiler::source_purify::{purify_source, Change, Purified, Warning};
use presentar_core::html::escape_html;
use presentar_core::Brick;
use presentar_widgets::{Button, Select, SelectOption};
use provable_contracts_macros::contract;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::sync::OnceLock;

pub const SCRIPT: &str = "#script";
pub const RESULT: &str = "#result";
pub const EXAMPLES: &str = "#examples";
pub const COPY: &str = "[data-testid=copy]";
pub const COPIED: &str = "#copied";

/// Longer scripts are for the command line: the page works on every key press.
const MOST_BYTES: usize = 64 * 1024;

/// A script of the purify corpus, with what `bash` did when it was recorded.
/// The corpus checks that `sh` does the same with the purified script.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Example {
    /// The id in the corpus
    pub id: String,
    pub title: String,
    pub script: String,
    /// `None` for a script that `purify` refuses, which is not run
    pub recorded: Option<Recorded>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recorded {
    pub stdout: String,
    pub exit_code: i32,
    pub files: BTreeMap<String, String>,
}

pub fn examples() -> &'static [Example] {
    static EXAMPLES: OnceLock<Vec<Example>> = OnceLock::new();
    EXAMPLES.get_or_init(|| {
        serde_json::from_str(include_str!("examples.json")).expect("a test reads this file")
    })
}

pub fn example(id: &str) -> Option<&'static Example> {
    examples().iter().find(|e| e.id == id)
}

/// The purified script, or nothing if it is refused.
pub fn purified_code(script: &str) -> String {
    purify_source(script).map(|p| p.code).unwrap_or_default()
}

/// What the page says after Copy.
pub fn copied(done: bool) -> &'static str {
    if done {
        "Copied"
    } else {
        "The browser did not allow it. Select the script and copy it."
    }
}

/// The result for `script`.
#[contract("purify-showcase-v1", equation = "page_state")]
pub fn result_html(script: &str) -> String {
    if script.trim().is_empty() {
        return status("empty", "Type a script, or choose an example.");
    }
    if script.len() > MOST_BYTES {
        let most = MOST_BYTES / 1024;
        return status(
            "refused",
            &format!(
                "This page takes scripts up to {most} KB. Use `bashrs purify` for longer ones."
            ),
        );
    }
    match purify_source(script) {
        Err(error) => status("refused", &format!("Refused. {error}")),
        Ok(purified) => purified_html(&purified) + &recorded_html(script),
    }
}

/// Shown while `purify` runs, so it stays only if `purify` fails.
pub fn stopped_html() -> String {
    status(
        "refused",
        "bashrs stopped on this script. That is a bug: please report the script, then reload the page.",
    )
}

fn status(kind: &str, message: &str) -> String {
    format!(
        "<p id=\"status\" class=\"{kind}\" role=\"status\">{}</p>",
        escape_html(message)
    )
}

fn purified_html(purified: &Purified) -> String {
    let copy = Button::new("Copy").with_test_id("copy").to_html();
    let summary = match purified.changes.len() {
        0 => "This script is already plain sh.".to_string(),
        1 => "Purified, with 1 change.".to_string(),
        n => format!("Purified, with {n} changes."),
    };
    format!(
        "{}<h2>Purified script</h2>\
         <pre id=\"purified\">{}</pre>\
         <p>{copy} <span id=\"copied\" role=\"status\"></span></p>{}{}",
        status("purified", &summary),
        escape_html(&purified.code),
        warnings_html(&purified.warnings),
        changes_html(&purified.changes),
    )
}

fn warnings_html(warnings: &[Warning]) -> String {
    if warnings.is_empty() {
        return String::new();
    }
    let item = |w: &Warning| format!("<li>Line {}: {}</li>", w.line, escape_html(&w.message));
    let items: String = warnings.iter().map(item).collect();
    format!("<h2>Please check</h2><ul id=\"warnings\">{items}</ul>")
}

fn changes_html(changes: &[Change]) -> String {
    if changes.is_empty() {
        return String::new();
    }
    let items: String = changes.iter().map(change_html).collect();
    format!("<h2>What changed, and why</h2><ol id=\"changes\">{items}</ol>")
}

fn change_html(change: &Change) -> String {
    let before = match change.before.as_str() {
        "" => String::new(),
        text => format!(
            "<pre class=\"before\"><del>{}</del></pre>",
            escape_html(text)
        ),
    };
    let reason = |why: &&str| format!("<li>{}</li>", escape_html(why));
    let reasons: String = change.reasons.iter().map(reason).collect();
    format!(
        "<li><h3>Line {}</h3>{before}<pre class=\"after\"><ins>{}</ins></pre>\
         <ul class=\"reasons\">{reasons}</ul></li>",
        change.line,
        escape_html(&change.after),
    )
}

/// What an example did when it was recorded; nothing for any other script.
fn recorded_html(script: &str) -> String {
    let found = examples().iter().find(|e| e.script == script);
    let Some(recorded) = found.and_then(|e| e.recorded.as_ref()) else {
        return String::new();
    };
    let file = |(name, text): (&String, &String)| {
        // The corpus records an empty directory as an entry without text
        if let Some(name) = name.strip_prefix("//DIR/WORKDIR/") {
            return format!("<h3>Empty directory {}</h3>", escape_html(name));
        }
        format!(
            "<h3>File {}</h3><pre>{}</pre>",
            escape_html(name),
            escape_html(text)
        )
    };
    let files: String = recorded.files.iter().map(file).collect();
    format!(
        "<section id=\"recorded\"><h2>Recorded run</h2>\
         <p>bash ran the original and sh ran the purified script. Both ended with status {} \
         and gave this output:</p><pre>{}</pre>{files}</section>",
        recorded.exit_code,
        escape_html(&recorded.stdout),
    )
}

/// The whole page, with the first example already worked out.
pub fn index_html() -> String {
    let list = examples()
        .iter()
        .map(|e| SelectOption::new(e.id.as_str(), e.title.as_str()));
    let list = Select::new()
        .options(list)
        .selected(Some(0))
        .disabled(true)
        .with_test_id("examples")
        .with_accessible_name("Example");
    let first = examples().first().map_or("", |e| e.script.as_str());
    include_str!("index.html")
        .replace("{{examples}}", &list.to_html())
        .replace("{{version}}", env!("CARGO_PKG_VERSION"))
        .replace("{{result}}", &result_html(first))
        .replace("{{script}}", &escape_html(first))
}

#[cfg(test)]
#[path = "page_tests.rs"]
#[allow(non_snake_case)]
mod tests;
