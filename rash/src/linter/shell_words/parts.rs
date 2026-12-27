//! The parts of one word: `a"b"'c'$d` is a literal, two strings and an expansion.

use super::ShellWord;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PartKind {
    /// `'…'`, not `$'…'`.
    Single,
    /// `$'…'`.
    Ansi,
    /// `"…"`.
    Double,
    /// Text outside quotes, without a backslash or a glob.
    Literal,
    /// Everything else: expansions, substitutions, globs, escapes.
    Other,
}

/// A part and its byte range in `ShellWord::raw`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Part {
    pub(crate) kind: PartKind,
    pub(crate) from: usize,
    pub(crate) to: usize,
}

/// The byte ranges of `w.raw` that belong to an expansion or a substitution.
fn inner_ranges(w: &ShellWord) -> Vec<(usize, usize)> {
    let parts = w.expansions.iter().chain(&w.substitutions);
    parts
        .map(|e| (e.col - w.col, (e.end_col - w.col).min(w.raw.len())))
        .collect()
}

/// The end of the expansion or substitution that starts at `i`.
fn inner_end(inner: &[(usize, usize)], i: usize) -> Option<usize> {
    let ends = inner.iter().filter(|(start, _)| *start == i);
    ends.map(|(_, end)| (*end).max(i + 1)).max()
}

/// The index just past the `"` that closes the one at `open`. `inner`: see [`inner_ranges`].
fn end_of_double_quotes(bytes: &[u8], open: usize, inner: &[(usize, usize)]) -> usize {
    let mut i = open + 1;
    while let Some(&b) = bytes.get(i) {
        if let Some(end) = inner_end(inner, i) {
            i = end;
            continue;
        }
        match b {
            b'"' => return i + 1,
            b'\\' => i += 2,
            _ => i += 1,
        }
    }
    bytes.len()
}

/// The parts of `w`, in order; together they cover `w.raw`.
pub(crate) fn parts(w: &ShellWord) -> Vec<Part> {
    let bytes = w.raw.as_bytes();
    let inner = inner_ranges(w);
    let mut out: Vec<Part> = Vec::new();
    let mut from = 0;
    while from < bytes.len() {
        let (kind, to) = next_part(bytes, from, &inner);
        let to = to.clamp(from + 1, bytes.len());
        match out.last_mut() {
            Some(last) if last.kind == kind && matches!(kind, PartKind::Other) => last.to = to,
            _ => out.push(Part { kind, from, to }),
        }
        from = to;
    }
    out
}

fn next_part(bytes: &[u8], i: usize, inner: &[(usize, usize)]) -> (PartKind, usize) {
    if let Some(end) = inner_end(inner, i) {
        return (PartKind::Other, end);
    }
    match bytes.get(i) {
        Some(b'\'') => (PartKind::Single, super::skip_quoted(bytes, i, b'\'')),
        Some(b'"') => (PartKind::Double, end_of_double_quotes(bytes, i, inner)),
        Some(b'$') if bytes.get(i + 1) == Some(&b'\'') => {
            (PartKind::Ansi, super::skip_ansi(bytes, i + 1))
        }
        Some(b'\\') => (PartKind::Other, i + 2),
        Some(b) if is_special(*b) => (PartKind::Other, i + 1),
        _ => {
            let rest = bytes.iter().skip(i);
            let len = rest.take_while(|b| !is_special(**b)).count();
            (PartKind::Literal, i + len)
        }
    }
}

fn is_special(b: u8) -> bool {
    b"'\"$`*?[\\".contains(&b)
}
