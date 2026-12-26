//! Makefile non-recipe line canonicalizer for lost-line comparison (same lightweight scope as `lost_lines_parse`).
use super::lost_lines_parse::{
    depth_zero_words, first_word, is_condition, is_directive, is_var_directive, scan_depth_zero,
    split_op, strip_make_comment, trailing_bs,
};
pub(super) fn meaning_of(line: &str) -> String {
    let line = strip_make_comment(line).trim_start();
    match (
        is_condition(line),
        is_directive(line),
        is_var_directive(line),
    ) {
        (true, _, _) => return condition_meaning(line),
        (_, true, _) => return directive_meaning(line),
        (_, _, true) => return line.trim_end().to_string(),
        _ => {}
    }
    let (mut out, mut cur, mut colons) = (String::new(), line, 0u8);
    while let Some((left, op, rest)) = split_meaning_op(cur, colons) {
        let l = depth_zero_words(left).join(" ");
        let sp = if needs_op_space(&l, op) { " " } else { "" };
        out.push_str(&l);
        out.push_str(sp);
        out.push_str(op);
        if op.ends_with('=') {
            return format!("{out}{}", rest.trim_start());
        }
        colons += 1;
        let next = rest.trim_start();
        if colons >= 2 || split_op(next, true).is_none() {
            out.extend(next.starts_with(['=', ':']).then_some(' '));
            return format!("{out}{}", prereq_meaning(next));
        }
        out.push(' ');
        cur = next;
    }
    format!("{out}{}", cur.trim_end())
}
fn split_meaning_op(cur: &str, colons: u8) -> Option<(&str, &str, &str)> {
    let (left, op, rest) = split_op(cur, colons > 0)?;
    if colons > 0 && !op.ends_with('=') {
        let c = left.len() + usize::from(op.starts_with('&'));
        return Some((&cur[..c], ":", &cur[c + 1..]));
    }
    Some((left, op, rest))
}
fn needs_op_space(l: &str, op: &str) -> bool {
    (matches!(op, ":" | "::") && (l.ends_with('&') || trailing_bs(l) % 2 == 1))
        || (op.starts_with([':', '=']) && l.ends_with(':'))
        || (op == "=" && l.ends_with(['+', '?', '!']))
}
fn prereq_meaning(s: &str) -> String {
    let j = |x| depth_zero_words(x).join(" ");
    scan_depth_zero(s, |at, c| (c == '|').then_some(at)).map_or_else(
        || j(s),
        |at| {
            format!("{} | {}", j(&s[..at]), j(&s[at + 1..]))
                .trim()
                .into()
        },
    )
}
fn directive_meaning(line: &str) -> String {
    let w = first_word(line);
    let kw = if w == "sinclude" { "-include" } else { w };
    let rest = depth_zero_words(&line[w.len()..]).join(" ");
    format!("{kw} {rest}").trim_end().to_string()
}
fn condition_meaning(line: &str) -> String {
    let (t, kw) = (line.trim(), first_word(line.trim()));
    let rest = t[kw.len()..].trim();
    if kw == "else" && is_condition(rest) && !rest.starts_with("else") {
        return format!("else {}", condition_meaning(rest));
    }
    if let Some(s) = matches!(kw, "ifeq" | "ifneq")
        .then(|| rest.strip_prefix('(')?.strip_suffix(')'))
        .flatten()
    {
        if let Some(at) = find_top_comma(s) {
            return format!("{kw} ({},{})", s[..at].trim_end(), s[at + 1..].trim_start());
        }
    }
    format!("{kw} {rest}").trim_end().to_string()
}
fn find_top_comma(s: &str) -> Option<usize> {
    let mut p = 0usize;
    for (at, c) in s.char_indices() {
        match c {
            '(' => p += 1,
            ')' => p = p.saturating_sub(1),
            ',' if p == 0 => return Some(at),
            _ => {}
        }
    }
    None
}
#[cfg(test)]
#[path = "lost_lines_meaning_tests.rs"]
mod tests;
