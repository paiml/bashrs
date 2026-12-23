//! `[^a]`, a set of the characters that are not `a`. Every sh writes it `[!a]`.
//! dash reads `[^a]` as `^` or `a` from version 0.5.12 on, and as bash does before.

use super::params::{cuts, name_of};
use super::{Editor, Res};
use crate::bash_parser::shell_ast::*;

/// Stands for a `\` and the end of its line, which are no part of a pattern.
pub(super) const JOINED: char = '\0';

/// More characters than a class such as `[:alpha:]` has.
const LONGEST_CLASS: usize = 40;

/// A set such as `[^a-z]` in a pattern.
struct Set {
    text: String,
    /// Where each character of `text` stands in the pattern
    places: Vec<usize>,
}

impl Set {
    fn has_caret(&self) -> bool {
        self.text.starts_with("[^")
    }

    /// Whether dash reads the set in another way: it does not know `[=a=]` and `[.a.]`,
    /// and takes a character outside ASCII for several.
    fn is_other_in_dash(&self) -> bool {
        let has_collation = |(open, close): (&str, &str)| {
            let inside = self.text[1..].split_once(open);
            inside.is_some_and(|(_, rest)| rest.contains(close))
        };
        !self.text.is_ascii() || has_collation(("[=", "=]")) || has_collation(("[.", ".]"))
    }
}

/// The sets of a pattern, which has a `"` for every character that is quoted or
/// belongs to an expansion. A `[` that nothing closes is text.
fn sets(pattern: &str) -> Vec<Set> {
    let read = pattern.chars().enumerate().filter(|(_, c)| *c != JOINED);
    let (places, chars): (Vec<usize>, Vec<char>) = read.unzip();
    let ends = set_ends(&chars);
    let mut found = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        let end = match chars[at] {
            '[' => ends[inside_of_set(&chars, at)],
            _ => None,
        };
        if let Some(end) = end {
            found.push(Set {
                text: chars[at..end].iter().collect(),
                places: places[at..end].to_vec(),
            });
        }
        at = end.unwrap_or(at + 1);
    }
    found
}

/// Where the characters of the set that opens at `open` start. In the first place,
/// a `]` is one of them.
fn inside_of_set(chars: &[char], open: usize) -> usize {
    let first = match chars.get(open + 1) {
        Some('!' | '^') => open + 2,
        _ => open + 1,
    };
    first + usize::from(chars.get(first) == Some(&']'))
}

/// For each place that is inside a set, where the set ends: after its `]`. One pass
/// from the end, because there can be many a `[` without a `]`.
fn set_ends(chars: &[char]) -> Vec<Option<usize>> {
    let mut ends = vec![None; chars.len() + 1];
    for at in (0..chars.len()).rev() {
        ends[at] = match (chars[at], chars.get(at + 1)) {
            (']', _) => Some(at + 1),
            ('[', Some(kind @ (':' | '.' | '='))) => ends[end_of_class(chars, at, *kind)],
            _ => ends[at + 1],
        };
    }
    ends
}

/// The end of the `[:alpha:]` that opens at `open`, or the next character if it is none.
fn end_of_class(chars: &[char], open: usize, kind: char) -> usize {
    let inside = &chars[open + 2..chars.len().min(open + LONGEST_CLASS)];
    let close = inside.windows(2).position(|pair| pair == [kind, ']']);
    close.map_or(open + 1, |n| open + n + 4)
}

impl Editor {
    /// Write each `[^a]` in a pattern as `[!a]`. `bare` is the pattern as `sets` reads it.
    pub(super) fn pattern_sets(&mut self, bare: &str, start: usize) -> Res<()> {
        if self.facts.is_sh {
            return Ok(());
        }
        for set in sets(bare) {
            let place = |n: usize| start + set.places[n];
            if set.is_other_in_dash() {
                let (start, end) = (place(0), place(set.places.len() - 1) + 1);
                let what = format!("the pattern `{}`", self.source(Span { start, end }));
                return self.refuse_at(Span { start, end }, what);
            }
            if set.has_caret() {
                let (start, end) = (place(1), place(1) + 1);
                let why = "in a pattern, sh writes `[^` as `[!`";
                self.replace(Span { start, end }, "!", why);
            }
        }
        Ok(())
    }

    /// Whether the word has `*`, `?` or a set outside quotes. A set can go on
    /// through quotes and variables, as in `["$x"]`.
    pub(super) fn has_wildcard(&self, word: &Word) -> bool {
        let bare = self.bare_word(word);
        bare.contains(['*', '?']) || !sets(&bare).is_empty()
    }

    /// The word, with a `"` for each character that is quoted or belongs to an expansion.
    pub(super) fn bare_word(&self, word: &Word) -> String {
        let is_text = |part: &&Part| matches!(part, Part::Lit { .. });
        let others = word.parts.iter().filter(|part| !is_text(part));
        self.bare(others.map(Part::span).collect(), word.span)
    }

    /// As a file name, `[^a]*` cannot become `[!a]*`: when no file matches, the command
    /// gets the text itself. In `sed s/[^a]//g` that is what the author wants.
    pub(super) fn refuse_sets_in_names(&self, word: &Word) -> Res<()> {
        if self.facts.is_sh || !word.text.contains('[') {
            return Ok(());
        }
        let sets = sets(&self.bare_word(word));
        if sets.iter().any(Set::is_other_in_dash) {
            return self.refuse_at(word.span, format!("the pattern `{}`", word.text));
        }
        if !sets.iter().any(Set::has_caret) {
            return Ok(());
        }
        let what = format!(
            "the file names `{}`, where sh can take `^` for a character of the set \
             (write `[!...]`, or quote it if it is no file name)",
            word.text
        );
        self.refuse_at(word.span, what)
    }

    /// The same for a `[^a]` that comes from a variable, as far as the script shows.
    pub(super) fn refuse_caret_in_values(&self, parts: &[Part]) -> Res<()> {
        for part in parts {
            let Part::Param { raw, span, .. } = part else {
                continue;
            };
            let in_default = !cuts(raw) && raw.contains("[^");
            if !self.facts.is_sh && (in_default || self.facts.gets_caret_set(name_of(raw))) {
                let what = format!(
                    "`{raw}` as a pattern with `[^...]`, where sh can take `^` for a character \
                     of the set (write `[!...]`)"
                );
                return self.refuse_at(*span, what);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{sets, Set};

    #[test]
    fn test_1357_carets_are_found_where_they_negate() {
        let cases: [(&str, &[usize]); 18] = [
            ("[^a]", &[1]),
            ("x[^a-z]*[^0-9]", &[2, 9]),
            ("[^]]", &[1]),
            ("[^]a]b[^c]", &[1, 7]),
            ("[^[:digit:]]*[^x]", &[1, 14]),
            ("[^[.-.][=a=]]", &[1]),
            ("[^[:a]", &[1]),
            // A `\` at the end of a line
            ("[\0\0^a]", &[3]),
            ("[^\0\0]\0\0]x[\0\0]", &[1]),
            // `[` and `^` are in the set
            ("[[^a]", &[]),
            ("[a^b]", &[]),
            ("[!^a]", &[]),
            // Not a set
            ("[^a", &[]),
            ("[^]", &[]),
            ("^a]", &[]),
            // Quoted
            ("\"^a]", &[]),
            ("[\"a]", &[]),
            ("", &[]),
        ];
        for (pattern, expected) in cases {
            let sets = sets(pattern);
            let negated = sets.iter().filter(|set| set.has_caret());
            let carets: Vec<usize> = negated.map(|set| set.places[1]).collect();
            assert_eq!(carets, expected, "{pattern}");
        }
    }

    #[test]
    fn test_1357_sets_that_dash_reads_in_another_way_are_found() {
        let has = |pattern| sets(pattern).iter().any(Set::is_other_in_dash);
        for pattern in ["[[=a=]]", "x*[^b[.-.]]", "[a][[=a=]b]", "é[aé]"] {
            assert!(has(pattern), "{pattern}");
        }
        for pattern in [
            "[=a=]",
            "[.a.]",
            "[[.]",
            "[[:alpha:]=.]",
            "[[=a]",
            "a[=b=]",
            "é[a]",
        ] {
            assert!(!has(pattern), "{pattern}");
        }
    }
}
