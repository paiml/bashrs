//! Makefile non-recipe line joining, comment stripping, and operator/rule parsing helpers.
//! Scope: lightweight normalizer (Rust whitespace as blanks; out of scope: `\:` before `=`, `\\#` backslash-pair halving, `\ ` escaped spaces in filenames, `;` in variable names, single-char `$X` refs, quoted `ifeq`/`ifneq` inter-arg blanks, operator-less `export`/`unexport`/`undefine`/`define` blanks, malformed empty-LHS lines).
pub(super) const SPLIT: char = '\0';
pub(super) fn as_make_joins(line: &str) -> String {
    let mut parts = line.split(SPLIT);
    let mut text = parts.next().unwrap_or_default().to_string();
    for rest in parts {
        text.truncate(text.trim_end().len());
        text.push(' ');
        text.push_str(rest.trim_start());
    }
    text
}
type CharStream<'a> = std::iter::Peekable<std::str::CharIndices<'a>>;
type Expansion = Option<(char, char, usize)>;
pub(super) fn scan_depth_zero<T>(
    text: &str,
    mut f: impl FnMut(usize, char) -> Option<T>,
) -> Option<T> {
    let (mut exp, mut escaped, mut chars) = (None, false, text.char_indices().peekable());
    while let Some((at, c)) = chars.next() {
        if exp.is_some() {
            step_in_expansion(c, &mut exp);
        } else if std::mem::replace(&mut escaped, false) {
        } else if c == '\\' && is_make_escape(&text[at + 1..]) {
            escaped = true;
        } else if !(c == '$' && open_make_expansion(&mut chars, &mut exp)) {
            if let Some(found) = f(at, c) {
                return Some(found);
            }
        }
    }
    None
}
fn is_make_escape(s: &str) -> bool {
    s.starts_with(['#', '\\', '|'])
        || (s.starts_with(':') && ![":=", "::=", ":::="].iter().any(|o| s.starts_with(o)))
}
pub(super) fn trailing_bs(s: &str) -> usize {
    s.len() - s.trim_end_matches('\\').len()
}
fn open_make_expansion(chars: &mut CharStream<'_>, exp: &mut Expansion) -> bool {
    let Some(&(_, n @ ('(' | '{' | '$'))) = chars.peek() else {
        return false;
    };
    chars.next();
    if n != '$' {
        *exp = Some((n, if n == '(' { ')' } else { '}' }, 1));
    }
    true
}
fn step_in_expansion(c: char, exp: &mut Expansion) {
    if let Some((open, close, depth)) = exp {
        if c == *open {
            *depth += 1;
        } else if c == *close {
            *depth -= 1;
            if *depth == 0 {
                *exp = None;
            }
        }
    }
}
pub(super) fn recipe_on_the_line(text: &str) -> Option<(&str, &str)> {
    let mut esc = None;
    let (at, end) = scan_depth_zero(text, |at, c| match c {
        '#' => Some(esc.map(|e| (e, at))),
        ';' if trailing_bs(&text[..at]).is_multiple_of(2) => Some(Some((at, text.len()))),
        ';' => {
            (trailing_bs(&text[..at]) % 4 == 1).then(|| esc.get_or_insert(at));
            None
        }
        _ => None,
    })
    .unwrap_or_else(|| esc.map(|e| (e, text.len())))?;
    is_rule(&as_make_joins(&text[..at])).then_some((&text[..at], &text[at + 1..end]))
}
pub(super) fn strip_make_comment(line: &str) -> &str {
    scan_depth_zero(line, |at, c| (c == '#').then_some(at)).map_or(line, |at| &line[..at])
}
pub(super) fn first_word(s: &str) -> &str {
    s.split(|c: char| c.is_whitespace() || c == '#')
        .next()
        .unwrap_or("")
}
pub(super) fn is_condition(line: &str) -> bool {
    let (t, w) = (line.trim_start(), first_word(line.trim_start()));
    matches!(w, "ifeq" | "ifneq" | "ifdef" | "ifndef" | "else" | "endif")
        && split_at_operator(t).is_none_or(|(l, op, _)| !op.ends_with('=') || l.trim() != w)
}
pub(super) fn is_directive(line: &str) -> bool {
    let (t, w) = (line.trim_start(), first_word(line.trim_start()));
    matches!(
        w,
        "include" | "-include" | "sinclude" | "vpath" | "load" | "-load"
    ) && split_at_operator(t).is_none_or(|(l, op, _)| !op.ends_with('=') || l.trim() != w)
}
pub(super) fn is_var_directive(line: &str) -> bool {
    let ws: Vec<&str> = strip_make_comment(line).split_whitespace().collect();
    let next = ws
        .iter()
        .find(|w| !matches!(**w, "export" | "override" | "private"));
    (matches!(ws.first(), Some(&"export" | &"unexport"))
        || matches!(next, Some(&"define" | &"undefine")))
        && !split_at_operator(line).is_some_and(|(_, o, _)| o.ends_with('='))
}
pub(super) fn is_variable(line: &str) -> bool {
    let ok = !is_condition(line) && !is_directive(line);
    ok && split_at_operator(line).is_some_and(|(_, o, _)| o.ends_with('='))
}
pub(super) fn is_rule(line: &str) -> bool {
    let ok = !is_condition(line) && !is_directive(line) && !is_var_directive(line);
    ok && split_at_operator(line).is_some_and(|(_, op, r)| {
        matches!(op, ":" | "::" | "&:" | "&::")
            && split_op(r, true).is_none_or(|(_, o, _)| !o.ends_with('='))
    })
}
fn has_depth_zero_hash(text: &str) -> bool {
    let (mut exp, mut chars) = (None, text.char_indices().peekable());
    while let Some((_, c)) = chars.next() {
        if exp.is_some() {
            step_in_expansion(c, &mut exp);
        } else if c == '#' {
            return true;
        } else if c == '$' {
            open_make_expansion(&mut chars, &mut exp);
        }
    }
    false
}
fn is_var_lhs(name: &str, ts: bool) -> bool {
    let ws = depth_zero_words(name);
    let m = &["export", "override", "private", "define", "undefine"][..4 + usize::from(ts)];
    !has_depth_zero_hash(name)
        && !ws.is_empty()
        && ws.len() <= ws.iter().take_while(|w| m.contains(*w)).count() + 1
}
pub(super) fn depth_zero_words(text: &str) -> Vec<&str> {
    let (mut out, mut start) = (Vec::new(), 0);
    scan_depth_zero(text, |at, c| -> Option<()> {
        if c.is_whitespace() {
            out.extend((start < at).then(|| &text[start..at]));
            start = at + c.len_utf8();
        }
        None
    });
    out.extend((start < text.len()).then(|| &text[start..]));
    out
}
pub(super) fn split_at_operator(line: &str) -> Option<(&str, &str, &str)> {
    split_op(line, false)
}
pub(super) fn split_op(line: &str, ts: bool) -> Option<(&str, &str, &str)> {
    const OPS: [&str; 11] = [
        ":::=", "::=", ":=", "?=", "+=", "!=", "=", "&::", "&:", "::", ":",
    ];
    let mut var_ok = true;
    scan_depth_zero(line, |at, c| {
        if c == '#' || (c == ';' && trailing_bs(&line[..at]).is_multiple_of(2)) {
            return Some(None);
        }
        let r = &line[at..];
        let op = OPS.iter().find(|o| {
            r.starts_with(**o)
                && (!o.starts_with('&') || !r[o.len()..].starts_with(['=', ':']))
                && (!o.ends_with('=') || {
                    var_ok = var_ok && is_var_lhs(&line[..at], ts);
                    var_ok
                })
        })?;
        Some(Some((&line[..at], *op, &r[op.len()..])))
    })?
}
#[cfg(test)]
#[path = "lost_lines_parse_tests.rs"]
mod tests;
