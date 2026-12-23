//! The options that a `set` turns on or off.

use super::commands::option_letters;
use crate::bash_parser::shell_ast::*;

#[derive(Debug, Default)]
pub(super) struct SetOptions {
    /// Letters and names, and whether they are turned on
    changed: Vec<(String, bool)>,
    /// A word with a value that can be an option, or more of them
    pub unknown: Option<Word>,
}

impl SetOptions {
    /// `arguments` are the words after `set`. The options end at `--` or at the first
    /// word that is none: `set -- -e` turns nothing on, `set -e$x` surely `-e`.
    pub(super) fn of(arguments: &[Word]) -> Self {
        let mut options = Self::default();
        let mut words = arguments.iter();
        while let Some(word) = words.next() {
            let mut text = String::new();
            if !written(&word.parts, &mut text) {
                options.letters(&text, &mut [].iter());
                if text.is_empty() || text.starts_with(['-', '+']) {
                    options.unknown = Some(word.clone());
                }
                break;
            }
            // bash skips a lone `+`
            if !options.letters(&text, &mut words) && text != "+" {
                break;
            }
        }
        options
    }

    /// Reads `-eo`, which takes a name from `words` for the `o`. Says whether `text` is an option.
    fn letters(&mut self, text: &str, words: &mut std::slice::Iter<'_, Word>) -> bool {
        let letters = option_letters(text).unwrap_or_default();
        let is_on = text.starts_with('-');
        for letter in letters.chars() {
            let name = words.as_slice().first().filter(|_| letter == 'o');
            match name.map(Word::value) {
                None => self.changed.push((letter.to_string(), is_on)),
                Some(Some(name)) => self.changed.push((name, is_on)),
                Some(None) => self.unknown = name.cloned(),
            }
            if letter == 'o' {
                words.next();
            }
        }
        !letters.is_empty()
    }

    pub(super) fn turns_on(&self, letter: &str, name: &str) -> bool {
        self.changes(letter, name, true)
    }

    pub(super) fn may_turn_off(&self, letter: &str, name: &str) -> bool {
        self.unknown.is_some() || self.changes(letter, name, false)
    }

    fn changes(&self, letter: &str, name: &str, on: bool) -> bool {
        let mut changed = self.changed.iter();
        changed.any(|(option, is_on)| *is_on == on && (option == letter || option == name))
    }
}

/// Puts the start of a word, up to its first expansion, into `text`. Says whether that is
/// the whole word.
fn written(parts: &[Part], text: &mut String) -> bool {
    parts.iter().all(|part| match part {
        Part::Double { parts, .. } => written(parts, text),
        part if part.is_static() => {
            part.value_into(text);
            true
        }
        _ => false,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::bash_parser::shell_parse::parse_script;

    /// What a `set` turns on, what it turns off, and the word that nobody can read
    fn read(script: &str) -> (String, String, String) {
        let program = parse_script(script).unwrap();
        let Kind::Simple(simple) = &program[0].kind else {
            panic!("{script}");
        };
        let options = SetOptions::of(&simple.argv[1..]);
        let of = |on: bool| {
            let changed = options.changed.iter().filter(|(_, is_on)| *is_on == on);
            let names: Vec<&str> = changed.map(|(name, _)| name.as_str()).collect();
            names.join(" ")
        };
        let unknown = options.unknown.as_ref().map(|word| word.text.clone());
        (of(true), of(false), unknown.unwrap_or_default())
    }

    #[test]
    fn test_1357_the_options_of_set_end_where_the_arguments_begin() {
        for (script, on, off, unknown) in [
            ("set -eu", "e u", "", ""),
            ("set -e -u -- -x a", "e u", "", ""),
            ("set -- -e", "", "", ""),
            ("set a -e", "", "", ""),
            ("set - -e", "", "", ""),
            ("set + -e", "e", "", ""),
            ("set -e +u", "e", "u", ""),
            ("set +o errexit", "", "errexit", ""),
            ("set -euo pipefail", "e u pipefail", "", ""),
            ("set -oe errexit", "errexit e", "", ""),
            ("set -oo errexit nounset -x", "errexit nounset x", "", ""),
            ("set -o", "o", "", ""),
            ("set '-e' \"-u\"", "e u", "", ""),
            ("set -eu${x:+x} -v", "e u", "", "-eu${x:+x}"),
            ("set -e\"$x\"", "e", "", "-e\"$x\""),
            ("set \"-e$x\"", "e", "", "\"-e$x\""),
            ("set -$x", "", "", "-$x"),
            ("set $x -e", "", "", "$x"),
            ("set \"$@\"", "", "", "\"$@\""),
            ("set -e a$x", "e", "", ""),
            ("set -o $x", "", "", "$x"),
            ("set -o $x -u a$x", "u", "", "$x"),
        ] {
            let expected = (on.to_string(), off.to_string(), unknown.to_string());
            assert_eq!(read(script), expected, "{script}");
        }
    }
}
