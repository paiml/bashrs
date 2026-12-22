//! Writes the lines of a script with their new indentation.

use super::super::formatter_config::FormatterConfig;
use super::structure::{is_blank, line_starts, read, Rule};
use crate::bash_parser::shell_ast::Node;

pub(super) fn apply(chars: &[char], nodes: &[Node], config: &FormatterConfig) -> String {
    let rules = read(chars, nodes, config).rules;
    let starts = line_starts(chars);
    let ends = starts.iter().skip(1).map(|next| next - 1);
    let lines: Vec<&[char]> = starts
        .iter()
        .zip(ends.chain([chars.len()]))
        .map(|(start, end)| &chars[*start..end])
        .collect();
    let depths = depths(&lines, &rules);
    let written: Vec<Line> = (0..lines.len())
        .map(|i| write_line(&lines, &rules, depths[i], i, config))
        .collect();
    join(&written, chars.last() == Some(&'\n'), config)
}

struct Line {
    text: String,
    /// A blank line that may go
    is_spare: bool,
}

/// How deep each line is. A line that keeps its own indentation is as deep as
/// the line above.
fn depths(lines: &[&[char]], rules: &[Rule]) -> Vec<usize> {
    let mut depths: Vec<usize> = Vec::with_capacity(rules.len());
    for i in 0..rules.len() {
        let depth = match comment_rule(lines, rules, i) {
            Rule::Top => 0,
            Rule::Under { line, extra, .. } => depths.get(line).map_or(0, |d| d + extra),
            Rule::Keep | Rule::Verbatim => depths.last().copied().unwrap_or(0),
        };
        depths.push(depth);
    }
    depths
}

/// A comment is indented like the code below it, unless that ends the block.
fn comment_rule(lines: &[&[char]], rules: &[Rule], i: usize) -> Rule {
    let own = rules[i];
    if matches!(own, Rule::Keep | Rule::Verbatim) || !is_comment(lines[i]) {
        return own;
    }
    let below = (i + 1..lines.len()).find(|j| !is_comment(lines[*j]) && !is_empty(lines[*j]));
    match below.map(|j| rules[j]) {
        Some(rule @ Rule::Under { line, closes, .. }) if !closes && line < i => rule,
        Some(Rule::Top) => Rule::Top,
        _ => own,
    }
}

fn is_empty(line: &[char]) -> bool {
    line.iter().all(|c| is_blank(*c))
}

fn is_comment(line: &[char]) -> bool {
    line.iter().find(|c| !is_blank(**c)) == Some(&'#')
}

/// Whether an odd number of backslashes ends the line, so that the next line
/// continues it.
fn continues(line: &[char]) -> bool {
    line.iter().rev().take_while(|c| **c == '\\').count() % 2 == 1
}

fn write_line(
    lines: &[&[char]],
    rules: &[Rule],
    depth: usize,
    i: usize,
    config: &FormatterConfig,
) -> Line {
    let line = lines[i];
    let above = i.checked_sub(1).map(|j| lines[j]);
    let after_continuation = above.is_some_and(continues);
    let is_kept = matches!(rules[i], Rule::Keep | Rule::Verbatim);
    let next_is_kept = matches!(rules.get(i + 1), Some(Rule::Keep));
    let body = if rules[i] == Rule::Verbatim || next_is_kept {
        line
    } else {
        without_blanks_at_end(line)
    };
    if is_kept {
        return Line {
            text: body.iter().collect(),
            is_spare: false,
        };
    }
    let old_indent = line.iter().take_while(|c| is_blank(**c)).count();
    if old_indent >= body.len() {
        return Line {
            text: String::new(),
            is_spare: !after_continuation,
        };
    }
    let (old, text) = body.split_at(old_indent);
    let new = indentation(depth, config);
    let may_glue = after_continuation && !ends_in_blank(above.unwrap_or_default());
    let is_late_shebang = i == 0 && text.starts_with(&['#', '!']);
    let keeps_indent = is_late_shebang || (may_glue && joins_words(old, &new));
    let mut out = if keeps_indent {
        old.iter().collect()
    } else {
        new
    };
    out.extend(text);
    Line {
        text: out,
        is_spare: false,
    }
}

/// Whether the change of indent adds or removes the only blank between a
/// continued line and the next one, which would join or split a word.
fn joins_words(old: &[char], new: &str) -> bool {
    old.is_empty() || new.is_empty()
}

fn indentation(depth: usize, config: &FormatterConfig) -> String {
    if config.use_tabs {
        "\t".repeat(depth)
    } else {
        " ".repeat(depth * config.indent_width)
    }
}

/// Whether there is a blank before the backslash that ends the line.
fn ends_in_blank(line: &[char]) -> bool {
    line.len() < 2 || is_blank(line[line.len() - 2])
}

/// The line without the blanks at its end, but with an escaped one (`\ `).
fn without_blanks_at_end(line: &[char]) -> &[char] {
    let end = line.len() - line.iter().rev().take_while(|c| is_blank(**c)).count();
    let escaped = end < line.len() && continues(&line[..end]);
    &line[..end + usize::from(escaped)]
}

fn join(lines: &[Line], had_newline: bool, config: &FormatterConfig) -> String {
    let limit = if config.preserve_blank_lines {
        config.max_blank_lines
    } else {
        0
    };
    // The text after the last newline is not a line
    let lines = &lines[..lines.len() - usize::from(had_newline)];
    let mut out: Vec<&str> = Vec::new();
    let mut spare = 0;
    for line in lines {
        if line.is_spare {
            spare += 1;
            continue;
        }
        let wanted = if out.is_empty() {
            // `#!` below a blank line is a comment. It must not become line 1.
            usize::from(line.text.starts_with("#!")).min(spare)
        } else {
            limit.min(spare)
        };
        out.extend(std::iter::repeat_n("", wanted));
        out.push(&line.text);
        spare = 0;
    }
    let mut text = out.join("\n");
    let open_end = !had_newline && out.last().is_some_and(|l| ends_in_backslash(l));
    if !out.is_empty() && !open_end {
        text.push('\n');
    }
    text
}

fn ends_in_backslash(line: &str) -> bool {
    continues(&line.chars().collect::<Vec<_>>())
}
