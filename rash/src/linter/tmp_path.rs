//! Paths in the shared folders `/tmp` and `/var/tmp` (#1501).

use std::ops::Range;

/// The paths in `line` that start with `/tmp/` or `/var/tmp/`. `/data/tmp/x` and `$ROOT/tmp/x`
/// are other folders.
pub(crate) fn paths(line: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    line.match_indices("/tmp/").filter_map(|(at, tmp)| {
        let before = line.get(..at)?;
        let before = before.strip_suffix("/var").unwrap_or(before);
        let is_name = |c: char| c.is_ascii_alphanumeric() || "_-.+".contains(c);
        let name = |rest: &str| rest.find(|c| !is_name(c)).unwrap_or(rest.len());
        let end = at + tmp.len();
        let end = end + line.get(end..).map_or(0, name);
        starts_a_path(before).then_some(before.len()..end)
    })
}

/// Can a path start after `before`?
fn starts_a_path(before: &str) -> bool {
    // `//tmp` is `/tmp`, and so is `file:///tmp`.
    let before = before.trim_end_matches('/');
    let Some(last) = before.chars().next_back() else {
        return true;
    };
    let is_part = last.is_alphanumeric() || "_.+%~*?])}".contains(last);
    !is_part || is_option(before)
}

/// `cc -o/tmp/a`: the path starts after the letter.
fn is_option(before: &str) -> bool {
    let word = before.rsplit([' ', '\t']).next().unwrap_or(before);
    word.len() == 2 && word.starts_with('-')
}
