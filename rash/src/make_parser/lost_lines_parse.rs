//! Makefile non-recipe line joining, comment stripping, and operator/rule parsing helpers.
//! Scope: lightweight normalizer (Rust whitespace as blanks; out of scope: `\:` before `=`, `\\#` backslash-pair halving, `\ ` escaped spaces in filenames, `;` in variable names, single-char `$X` refs, quoted `ifeq`/`ifneq` inter-arg blanks, operator-less `export`/`unexport`/`undefine`/`define` blanks, malformed empty-LHS lines).
pub(super) const SPLIT: char = '\0';
pub(super) fn as_make_joins(line: &str) -> String {
    let mut parts = line.split(SPLIT);
    let mut text = parts.next().unwrap_or_default().to_string();
    for rest in parts {
        text.truncate(text.trim_end().len());
        text.push_str(&format!(" {}", rest.trim_start()));
    }
    text
}
type CharStream<'a> = std::iter::Peekable<std::str::CharIndices<'a>>;
fn scan_depth_zero<T>(text: &str, mut f: impl FnMut(usize, char) -> Option<T>) -> Option<T> {
    let (mut stack, mut escaped) = (Vec::new(), false);
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        if !stack.is_empty() {
            step_in_expansion(c, &mut chars, &mut stack);
        } else if std::mem::replace(&mut escaped, false) {
        } else if c == '\\' && is_make_escape(&text[at + 1..]) {
            escaped = true;
        } else if !(c == '$' && open_make_expansion(&mut chars, &mut stack)) {
            if let Some(found) = f(at, c) {
                return Some(found);
            }
        }
    }
    None
}
fn is_make_escape(s: &str) -> bool {
    s.starts_with(['#', ';', '\\'])
        || (s.starts_with(':') && ![":=", "::=", ":::="].iter().any(|o| s.starts_with(o)))
}
fn open_make_expansion(chars: &mut CharStream<'_>, stack: &mut Vec<char>) -> bool {
    let close = match chars.peek().map(|&(_, n)| n) {
        Some('(') => Some(')'),
        Some('{') => Some('}'),
        Some('$') => None,
        _ => return false,
    };
    chars.next();
    stack.extend(close);
    true
}
fn step_in_expansion(c: char, chars: &mut CharStream<'_>, stack: &mut Vec<char>) {
    if c == '$' {
        open_make_expansion(chars, stack);
    } else if Some(&c) == stack.last() {
        stack.pop();
    } else if matches!((c, stack.last()), ('(', Some(')')) | ('{', Some('}'))) {
        stack.push(if c == '(' { ')' } else { '}' });
    }
}
pub(super) fn recipe_on_the_line(text: &str) -> Option<(&str, &str)> {
    let at = scan_depth_zero(text, |at, c| {
        matches!(c, '#' | ';').then_some((c == ';').then_some(at))
    })??;
    is_rule(&as_make_joins(&text[..at])).then_some((&text[..at], &text[at + 1..]))
}
pub(super) fn strip_make_comment(line: &str) -> &str {
    scan_depth_zero(line, |at, c| (c == '#').then_some(at)).map_or(line, |at| &line[..at])
}
fn first_word(s: &str, stop: char) -> &str {
    s.split_once(|c: char| c.is_whitespace() || c == stop)
        .map_or(s, |(w, _)| w)
}
pub(super) fn is_condition(line: &str) -> bool {
    let w = first_word(line.trim_start(), '#');
    matches!(w, "ifeq" | "ifneq" | "ifdef" | "ifndef" | "else" | "endif")
        || ["ifeq(", "ifneq("].iter().any(|p| w.starts_with(p))
}
pub(super) fn is_directive(line: &str) -> bool {
    let (t, w) = (line.trim_start(), first_word(line.trim_start(), '#'));
    matches!(w, "include" | "-include" | "sinclude" | "vpath")
        && split_at_operator(t).is_none_or(|(l, op, _)| !op.ends_with('=') || l.trim() != w)
}
pub(super) fn is_variable(line: &str) -> bool {
    let ok = !is_condition(line) && !is_directive(line);
    ok && split_at_operator(line).is_some_and(|(_, o, _)| o.ends_with('='))
}
pub(super) fn is_rule(line: &str) -> bool {
    let ok = !is_condition(line) && !is_directive(line);
    ok && split_at_operator(line).is_some_and(|(_, op, r)| {
        matches!(op, ":" | "::" | "&:")
            && split_op(r, false).is_none_or(|(_, o, _)| !o.ends_with('='))
    })
}
pub(super) use is_variable as sets_one_variable;
fn is_var_lhs(name: &str, def: bool) -> bool {
    let ws = depth_zero_words(name);
    let m = &["export", "override", "private", "define"][..3 + usize::from(def)];
    !ws.is_empty() && ws.len() <= ws.iter().take_while(|w| m.contains(*w)).count() + 1
}
fn depth_zero_words(text: &str) -> Vec<&str> {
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
pub(super) fn meaning_of(line: &str) -> String {
    let line = strip_make_comment(line).trim_start();
    if is_condition(line) {
        return condition_meaning(line);
    } else if is_directive(line) {
        return directive_meaning(line);
    }
    let (mut out, mut cur, mut colons) = (String::new(), line, 0u8);
    while let Some((left, op, rest)) = split_op(cur, colons == 0) {
        let l = depth_zero_words(left).join(" ");
        let sp = if needs_op_space(&l, op) { " " } else { "" };
        out.push_str(&format!("{l}{sp}{op}"));
        if op.ends_with('=') {
            return format!("{out}{}", rest.trim_start());
        }
        colons += 1;
        let next = rest.trim_start();
        if colons >= 2 || split_op(next, false).is_none() {
            out.extend(next.starts_with(['=', ':']).then_some(' '));
            return format!("{out}{}", prereq_meaning(next));
        }
        out.push(' ');
        cur = next;
    }
    format!("{out}{}", cur.trim_end())
}
fn needs_op_space(l: &str, op: &str) -> bool {
    let odd_bs = (l.len() - l.trim_end_matches('\\').len()) % 2 == 1;
    (op == ":" && l.ends_with('&'))
        || (matches!(op, ":" | "::") && odd_bs)
        || (op.starts_with([':', '=']) && l.ends_with(':'))
        || (op == "=" && l.ends_with(['+', '?', '!']))
}
fn prereq_meaning(s: &str) -> String {
    let j = |x| depth_zero_words(x).join(" ");
    let Some(at) = scan_depth_zero(s, |at, c| (c == '|').then_some(at)) else {
        return j(s);
    };
    let (a, b) = (j(&s[..at]), j(&s[at + 1..]));
    format!("{a} | {b}").trim().to_string()
}
fn directive_meaning(line: &str) -> String {
    let w = line.split(char::is_whitespace).next().unwrap_or("");
    let kw = if w == "sinclude" { "-include" } else { w };
    let rest = depth_zero_words(&line[w.len()..]).join(" ");
    format!("{kw} {rest}").trim_end().to_string()
}
fn condition_meaning(line: &str) -> String {
    let t = line.trim();
    let kw = first_word(t, '(');
    let rest = t[kw.len()..].trim();
    if kw == "else" && is_condition(rest) && !rest.starts_with("else") {
        return format!("else {}", condition_meaning(rest));
    }
    if let Some(s) = matches!(kw, "ifeq" | "ifneq")
        .then(|| rest.strip_prefix('(')?.strip_suffix(')'))
        .flatten()
    {
        let mut p = 0usize;
        if let Some(at) = scan_depth_zero(s, |at, c| {
            p = (p + usize::from(c == '(')).saturating_sub(usize::from(c == ')'));
            (c == ',' && p == 0).then_some(at)
        }) {
            return format!("{kw} ({},{})", s[..at].trim_end(), s[at + 1..].trim_start());
        }
    }
    format!("{kw} {rest}").trim_end().to_string()
}
pub(super) fn split_at_operator(line: &str) -> Option<(&str, &str, &str)> {
    split_op(line, true)
}
fn split_op(line: &str, def: bool) -> Option<(&str, &str, &str)> {
    const OPS: [&str; 10] = [":::=", "::=", ":=", "?=", "+=", "!=", "=", "::", "&:", ":"];
    let mut var_ok = true;
    scan_depth_zero(line, |at, c| {
        if matches!(c, '#' | ';') {
            return Some(None);
        }
        let r = &line[at..];
        let op = OPS.iter().find(|o| {
            r.starts_with(**o)
                && (**o != "&:" || !r[2..].starts_with(['=', ':']))
                && (!o.ends_with('=') || {
                    var_ok = var_ok && is_var_lhs(&line[..at], def);
                    var_ok
                })
        })?;
        Some(Some((&line[..at], *op, &r[op.len()..])))
    })?
}
#[cfg(test)]
#[path = "lost_lines_parse_tests.rs"]
mod tests;
