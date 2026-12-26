//! Here-document delimiter collection for `.ONESHELL` Makefile recipes (single physical lines,
//! POSIX `/bin/sh` delimiter quoting; out of scope: bash ANSI-C `<<$'...'`, unquoted
//! substitutions inside delimiter words, embedded `\\\n`, multi-backslash backtick unescaping,
//! and unclosed delimiter quotes).

use super::lost_lines_shell::{ends_a_word, handle_comment, handle_escaped, step_plain};
use std::collections::VecDeque;

/// An open here-document in `.ONESHELL` waiting for its delimiter line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct HereDoc {
    pub(super) delimiter: String,
    pub(super) strip_tabs: bool,
}

/// Collect here-document delimiters opened outside quotes, comments, `${…}`, and arithmetic `((…))` on `line`.
pub(super) fn collect_heredocs(
    line: &str,
    open: &mut Vec<char>,
    is_first: bool,
    out: &mut VecDeque<HereDoc>,
) {
    let text = if is_first {
        line.trim_start_matches(['\t', ' ', '@', '-', '+'])
    } else {
        line
    };
    let mut comment = false;
    let mut escaped = false;
    let mut before = ' ';
    let mut i = 0;
    while let Some(c) = text[i..].chars().next() {
        if comment {
            handle_comment(open, &mut comment, &mut before, c);
        } else if escaped {
            escaped = false;
            handle_escaped(open, &mut before, c);
        } else if let Some(next_i) = heredoc_at(text, i, open, out) {
            before = ' ';
            i = next_i;
            continue;
        } else {
            before = step_plain(open, before, c, &mut escaped, &mut comment);
        }
        i += c.len_utf8();
    }
}

#[derive(Clone, Copy)]
struct BtCtx {
    direct: bool,
    any: bool,
    dq: bool,
}

fn heredoc_at(text: &str, i: usize, open: &[char], out: &mut VecDeque<HereDoc>) -> Option<usize> {
    if !matches!(open.last(), None | Some('(' | 'S' | '`')) || !text[i..].starts_with("<<") {
        return None;
    }
    if text[i..].starts_with("<<<") {
        return Some(i + 3);
    }
    let bt = BtCtx {
        direct: open.last() == Some(&'`'),
        any: open.contains(&'`'),
        dq: in_dq_backticks(open),
    };
    let (doc, next_i) = parse_heredoc_delimiter(text, i + 2, bt);
    if let Some(doc) = doc {
        out.push_back(doc);
    }
    Some(next_i)
}

fn in_dq_backticks(open: &[char]) -> bool {
    let Some(bt) = open.iter().rposition(|&ch| ch == '`') else {
        return false;
    };
    open[..bt]
        .iter()
        .rev()
        .find(|&&ch| matches!(ch, '"' | '(' | 'S' | '`' | 'A'))
        == Some(&'"')
}

fn sq_bt_escape(rest: &str, bt: BtCtx) -> Option<char> {
    let next = rest.strip_prefix('\\')?.chars().next()?;
    (bt.any && matches!(next, '$' | '`') || bt.dq && next == '"').then_some(next)
}

fn parse_heredoc_delimiter(text: &str, mut i: usize, bt: BtCtx) -> (Option<HereDoc>, usize) {
    let strip_tabs = text[i..].starts_with('-');
    if strip_tabs {
        i += 1;
    }
    let trimmed = text[i..].trim_start_matches([' ', '\t']);
    i = text.len() - trimmed.len();
    let (started, delimiter, next_i) = read_heredoc_word(text, i, bt);
    let doc = started.then_some(HereDoc {
        delimiter,
        strip_tabs,
    });
    (doc, next_i)
}

fn read_heredoc_word(text: &str, mut i: usize, bt: BtCtx) -> (bool, String, usize) {
    let mut delimiter = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut started = false;
    while let Some(c) = text[i..].chars().next() {
        if escaped {
            step_heredoc_escaped(c, bt.dq, &mut quote, &mut started, &mut delimiter);
            escaped = false;
        } else if let Some(esc) = (quote == Some('\''))
            .then(|| sq_bt_escape(&text[i..], bt))
            .flatten()
        {
            delimiter.push(esc);
            i += 2;
            continue;
        } else if !step_heredoc_char(
            c,
            bt.direct,
            &mut started,
            &mut quote,
            &mut escaped,
            &mut delimiter,
        ) {
            break;
        }
        i += c.len_utf8();
    }
    (started, delimiter, i)
}

fn step_heredoc_escaped(
    c: char,
    in_dq_bt: bool,
    quote: &mut Option<char>,
    started: &mut bool,
    delimiter: &mut String,
) {
    if c == '"' && in_dq_bt {
        *quote = if *quote == Some('"') { None } else { Some('"') };
        *started = true;
        return;
    }
    if *quote == Some('"') && !matches!(c, '$' | '`' | '"' | '\\' | '\n') {
        delimiter.push('\\');
    }
    if c != '\n' {
        delimiter.push(c);
        *started = true;
    }
}

fn step_heredoc_char(
    c: char,
    in_backticks: bool,
    started: &mut bool,
    quote: &mut Option<char>,
    escaped: &mut bool,
    delimiter: &mut String,
) -> bool {
    match (*quote, c) {
        (Some(q), ch) if ch == q => *quote = None,
        (Some('"'), '\\') | (None, '\\') => *escaped = true,
        (Some(_), ch) => delimiter.push(ch),
        (None, '\'' | '"') => {
            *quote = Some(c);
            *started = true;
        }
        (None, '#') if !*started => return false,
        (None, '`') if in_backticks => return false,
        (None, ch) if ends_a_word(ch) => return false,
        (None, ch) => {
            delimiter.push(ch);
            *started = true;
        }
    }
    true
}

#[cfg(test)]
#[path = "lost_lines_heredoc_tests.rs"]
mod tests;
