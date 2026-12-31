//! Byte-preserving literal and quoted-newline masking for SC2136.

use std::collections::HashSet;

use super::{is_shell_delim, skip_comment};
use crate::linter::quoting::{heredoc_body_lines, unterminated_quote};

#[derive(Clone, Copy, PartialEq, Eq)]
enum QuoteCtx {
    Single,
    Double,
    DollarSingle,
    Subst { parens: usize },
    Brace { in_double: bool },
    Backtick,
}

fn line_col_offset(source: &str, target_line: usize, target_col: usize) -> usize {
    let mut off = 0usize;
    for (idx, line) in source.split('\n').enumerate() {
        if idx + 1 == target_line {
            return (off + target_col.saturating_sub(1)).min(source.len());
        }
        off += line.len() + 1;
    }
    source.len()
}

fn mask_quoted_escape(
    src: &[u8],
    bytes: &mut [u8],
    i: usize,
    limit: usize,
    line_num: &mut usize,
) -> usize {
    bytes[i] = b'x';
    if i + 1 < limit {
        if src[i + 1] == b'\n' {
            *line_num += 1;
        }
        bytes[i + 1] = b'x';
    }
    (i + 2).min(limit)
}

fn step_quote_double(
    src: &[u8],
    bytes: &mut [u8],
    i: usize,
    limit: usize,
    line_num: &mut usize,
    stack: &mut Vec<QuoteCtx>,
) -> usize {
    match src[i] {
        b'\\' => mask_quoted_escape(src, bytes, i, limit, line_num),
        b'"' => {
            stack.pop();
            i + 1
        }
        b'$' if src.get(i + 1) == Some(&b'(') => {
            stack.push(QuoteCtx::Subst { parens: 0 });
            i + 2
        }
        b'$' if src.get(i + 1) == Some(&b'{') => {
            stack.push(QuoteCtx::Brace { in_double: true });
            i + 2
        }
        b'`' => {
            stack.push(QuoteCtx::Backtick);
            i + 1
        }
        b'\n' => {
            bytes[i] = b'x';
            *line_num += 1;
            i + 1
        }
        _ => {
            bytes[i] = b'x';
            i + 1
        }
    }
}

fn step_quote_single(
    src: &[u8],
    bytes: &mut [u8],
    i: usize,
    limit: usize,
    line_num: &mut usize,
    stack: &mut Vec<QuoteCtx>,
    ansi: bool,
) -> usize {
    match src[i] {
        b'\\' if ansi => mask_quoted_escape(src, bytes, i, limit, line_num),
        b'\'' => {
            stack.pop();
            i + 1
        }
        b'\n' => {
            bytes[i] = b'x';
            *line_num += 1;
            i + 1
        }
        _ => {
            bytes[i] = b'x';
            i + 1
        }
    }
}

fn step_quote_dollar(src: &[u8], i: usize, stack: &mut Vec<QuoteCtx>) -> usize {
    match src.get(i + 1) {
        Some(b'\'') if !matches!(stack.last(), Some(QuoteCtx::Brace { in_double: true })) => {
            stack.push(QuoteCtx::DollarSingle);
            i + 2
        }
        Some(b'(') => {
            stack.push(QuoteCtx::Subst { parens: 0 });
            i + 2
        }
        Some(b'{') => {
            stack.push(QuoteCtx::Brace { in_double: false });
            i + 2
        }
        _ => i + 1,
    }
}

fn step_quote_delim(b: u8, stack: &mut Vec<QuoteCtx>) {
    match b {
        b'`' => {
            if stack.last() == Some(&QuoteCtx::Backtick) {
                stack.pop();
            } else {
                stack.push(QuoteCtx::Backtick);
            }
        }
        b'(' => {
            if let Some(QuoteCtx::Subst { parens }) = stack.last_mut() {
                *parens += 1;
            }
        }
        b')' => {
            if let Some(QuoteCtx::Subst { parens }) = stack.last_mut() {
                if *parens > 0 {
                    *parens -= 1;
                } else {
                    stack.pop();
                }
            }
        }
        b'}' if matches!(stack.last(), Some(QuoteCtx::Brace { .. })) => {
            stack.pop();
        }
        _ => {}
    }
}

fn step_quote_code(
    src: &[u8],
    i: usize,
    limit: usize,
    line_num: &mut usize,
    stack: &mut Vec<QuoteCtx>,
) -> usize {
    let in_brace = matches!(stack.last(), Some(QuoteCtx::Brace { .. }));
    let in_double_brace = matches!(stack.last(), Some(QuoteCtx::Brace { in_double: true }));
    match src[i] {
        b'\\' => {
            if i + 1 < limit && src[i + 1] == b'\n' {
                *line_num += 1;
            }
            (i + 2).min(limit)
        }
        b'\n' => {
            *line_num += 1;
            i + 1
        }
        b'#' if !in_brace && (i == 0 || is_shell_delim(src[i - 1]) || src[i - 1] == b'`') => {
            skip_comment(src, i, stack.contains(&QuoteCtx::Backtick)).min(limit)
        }
        b'\'' if !in_double_brace => {
            stack.push(QuoteCtx::Single);
            i + 1
        }
        b'"' => {
            stack.push(QuoteCtx::Double);
            i + 1
        }
        b'$' => step_quote_dollar(src, i, stack),
        b => {
            step_quote_delim(b, stack);
            i + 1
        }
    }
}

fn mask_quoted_regions(source: &str, bytes: &mut [u8], heredocs: &HashSet<usize>) {
    let src = source.as_bytes();
    let limit = unterminated_quote(source)
        .map_or(src.len(), |u| line_col_offset(source, u.line, u.col))
        .min(bytes.len());
    let mut stack = Vec::new();
    let mut line_num = 1usize;
    let mut i = 0usize;
    while i < limit {
        if heredocs.contains(&line_num) {
            if src[i] == b'\n' {
                line_num += 1;
            }
            i += 1;
            continue;
        }
        i = match stack.last().copied() {
            Some(QuoteCtx::Single) => {
                step_quote_single(src, bytes, i, limit, &mut line_num, &mut stack, false)
            }
            Some(QuoteCtx::DollarSingle) => {
                step_quote_single(src, bytes, i, limit, &mut line_num, &mut stack, true)
            }
            Some(QuoteCtx::Double) => {
                step_quote_double(src, bytes, i, limit, &mut line_num, &mut stack)
            }
            _ => step_quote_code(src, i, limit, &mut line_num, &mut stack),
        };
    }
}

pub(super) fn masked_bytes(source: &str) -> Vec<u8> {
    let mut bytes = source.as_bytes().to_vec();
    let heredocs = heredoc_body_lines(source);
    if !heredocs.is_empty() {
        let mut line_num = 1usize;
        for b in &mut bytes {
            if *b == b'\n' {
                line_num += 1;
            } else if heredocs.contains(&line_num) {
                *b = b' ';
            }
        }
    }
    mask_quoted_regions(source, &mut bytes, &heredocs);
    bytes
}
