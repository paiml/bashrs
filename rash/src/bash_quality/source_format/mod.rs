//! `bashrs format`: changes the layout of a script and nothing else
//! (contract `format-layout-v1`, bashrs#1358).
//!
//! The script is edited in place. Its indentation, trailing blanks, blank lines,
//! function headers and `then`/`do` lines change; every other character stays as
//! written. The result is parsed again, and it is only returned if its syntax
//! tree is the one the script had before.

mod compare;
mod layout;
mod structure;
#[cfg(test)]
mod tests;

use super::formatter_config::FormatterConfig;
use crate::bash_parser::shell_ast::{Node, Span};
use crate::bash_parser::shell_parse::parse_for_format;
use std::fmt;

/// Why a script was left as it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormatError {
    /// The script has syntax that bashrs cannot read.
    Unparsed { line: usize, reason: String },
    /// The new layout would have been another script. This is a bug in bashrs.
    Changed,
}

impl fmt::Display for FormatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FormatError::Unparsed { line, reason } => {
                write!(f, "Parse error: line {line}: {reason}")
            }
            FormatError::Changed => f.write_str(
                "formatting would change what this script does, so it was left as it is; \
                 please report this at https://github.com/paiml/bashrs/issues",
            ),
        }
    }
}

impl std::error::Error for FormatError {}

/// Lay out `source` again. The result has the same syntax tree.
#[contract("format-layout-v1", equation = "layout_only")]
pub fn format_source(source: &str, config: &FormatterConfig) -> Result<String, FormatError> {
    let before = parse(source)?;
    let formatted = lay_out(source, &before, config)?;
    accept(source, &before, formatted)
}

/// Give `formatted` back only if it is still the script `source`.
fn accept(source: &str, before: &[Node], formatted: String) -> Result<String, FormatError> {
    let after = parse(&formatted).map_err(|_| FormatError::Changed)?;
    if compare::same_script(source, before, &formatted, &after) {
        Ok(formatted)
    } else {
        Err(FormatError::Changed)
    }
}

fn lay_out(source: &str, nodes: &[Node], config: &FormatterConfig) -> Result<String, FormatError> {
    let chars: Vec<char> = source.chars().collect();
    let edits = structure::read(&chars, nodes, config).edits;
    if edits.is_empty() {
        return Ok(layout::apply(&chars, nodes, config));
    }
    let edited = edit(&chars, edits);
    let nodes = parse(&edited).map_err(|_| FormatError::Changed)?;
    let chars: Vec<char> = edited.chars().collect();
    Ok(layout::apply(&chars, &nodes, config))
}

fn parse(source: &str) -> Result<Vec<Node>, FormatError> {
    parse_for_format(source).map_err(|e| FormatError::Unparsed {
        line: e.line,
        reason: e.reason + line_ends(source),
    })
}

/// What to add to an error about a script from Windows.
fn line_ends(source: &str) -> &'static str {
    if source.contains("\r\n") {
        " (its lines end with a carriage return, which bash reads as part of the last word)"
    } else {
        ""
    }
}

/// Replace each span with its text. The spans do not overlap.
fn edit(chars: &[char], mut edits: Vec<(Span, String)>) -> String {
    edits.sort_by_key(|(span, _)| span.start);
    let mut out = String::new();
    let mut at = 0;
    for (span, text) in edits {
        out.extend(&chars[at..span.start]);
        out.push_str(&text);
        at = span.end;
    }
    out.extend(&chars[at..]);
    out
}
