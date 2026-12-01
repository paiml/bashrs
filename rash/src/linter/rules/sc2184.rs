// SC2184: Quote arguments to unset so they're not glob expanded.
//
// An unquoted `unset` argument that contains `[` is a glob pattern to the
// shell, e.g. `unset arr[i]` matches a file named `arr i`. Quote it:
// `unset "arr[i]"`.
use crate::linter::{Diagnostic, LintResult, Severity, Span};

pub fn check(source: &str) -> LintResult {
    let mut result = LintResult::new();
    for (line_num, line) in source.lines().enumerate() {
        if line.trim_start().starts_with('#') {
            continue;
        }
        for (col, word) in unset_bracket_words(line) {
            let diagnostic = Diagnostic::new(
                "SC2184",
                Severity::Warning,
                "Quote arguments to unset so they're not glob expanded.".to_string(),
                Span::new(line_num + 1, col, line_num + 1, col + word.len()),
            );
            result.add(diagnostic);
        }
    }
    result
}

/// Unquoted `unset` arguments containing `[`, as (1-based start column, word).
fn unset_bracket_words(line: &str) -> Vec<(usize, &str)> {
    let mut found = Vec::new();
    let mut search_from = 0;
    while let Some(rel) = line[search_from..].find("unset ") {
        let at = search_from + rel;
        search_from = at + "unset ".len();
        if at > 0 && line.as_bytes()[at - 1].is_ascii_alphanumeric() {
            continue;
        }
        let args_start = search_from;
        let args_end = line[args_start..]
            .find([';', '&', '|'])
            .map_or(line.len(), |i| args_start + i);
        found.extend(bracket_words_in(line, args_start, args_end));
    }
    found
}

fn bracket_words_in(line: &str, from: usize, to: usize) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut offset = from;
    for word in line[from..to].split(' ') {
        let col = offset + 1;
        offset += word.len() + 1;
        let is_option = word.starts_with('-');
        let quoted = word.contains(['"', '\'', '$']);
        if !word.is_empty() && !is_option && !quoted && word.contains('[') {
            out.push((col, word));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sc2184_unquoted_bracket_flagged() {
        assert_eq!(check("unset arr[i]").diagnostics.len(), 1);
    }

    #[test]
    fn test_sc2184_quoted_bracket_ok() {
        assert_eq!(check("unset \"arr[0]\"").diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2184_plain_name_ok() {
        assert_eq!(check("unset name").diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2184_comment_skipped() {
        assert_eq!(check("# unset arr[i]").diagnostics.len(), 0);
    }
}
