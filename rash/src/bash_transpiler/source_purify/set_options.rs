//! The options that a `set` turns on or off.

use super::commands::option_letters;
use crate::bash_parser::shell_ast::*;

#[derive(Debug, Default)]
pub(super) struct SetOptions {
    /// Letters and names, and whether they are turned on
    changed: Vec<(String, bool)>,
    /// An option comes from a value, so it can be any
    is_unknown: bool,
}

impl SetOptions {
    /// `arguments` are the words after `set`. The options end at `--` or at the first
    /// word that is none: `set -- -e` turns nothing on.
    pub(super) fn of(arguments: &[Word]) -> Self {
        let mut options = Self::default();
        let mut words = arguments.iter();
        while let Some(word) = words.next() {
            let Some(value) = word.value() else {
                let start = word.text.trim_start_matches('"');
                options.is_unknown = start.starts_with(['-', '+', '$', '`']);
                break;
            };
            let Some(letters) = option_letters(&value) else {
                break;
            };
            let is_on = value.starts_with('-');
            for letter in letters.chars() {
                if letter != 'o' {
                    options.changed.push((letter.to_string(), is_on));
                } else if let Some(word) = words.next() {
                    let name = word.value();
                    options.is_unknown |= name.is_none();
                    options.changed.extend(name.map(|name| (name, is_on)));
                }
            }
        }
        options
    }

    pub(super) fn turns_on(&self, letter: &str, name: &str) -> bool {
        self.changes(letter, name, true)
    }

    pub(super) fn may_turn_off(&self, letter: &str, name: &str) -> bool {
        self.is_unknown || self.changes(letter, name, false)
    }

    fn changes(&self, letter: &str, name: &str, on: bool) -> bool {
        let mut changed = self.changed.iter();
        changed.any(|(option, is_on)| *is_on == on && (option == letter || option == name))
    }
}
