//! Scripts that read their own text, as in `sed -n '2,9p' "$0"` for a usage text.

use super::{Editor, Warning};
use crate::bash_parser::shell_ast::*;

/// Programs that read the files they get as arguments
const READERS: [&str; 16] = [
    "awk", "cat", "cut", "egrep", "fgrep", "gawk", "grep", "head", "less", "more", "nl", "perl",
    "sed", "tac", "tail", "wc",
];

/// Whether the word is the file of the script
pub(super) fn is_the_script(word: &Word) -> bool {
    let names = [
        "$0",
        "${0}",
        "$BASH_SOURCE",
        "${BASH_SOURCE}",
        "${BASH_SOURCE[0]}",
    ];
    names.contains(&word.template().as_str())
}

impl Editor {
    /// Notes a command that reads the text of the script.
    pub(super) fn note_reader(&mut self, name: &str, argv: &[Word]) {
        if !READERS.contains(&name) {
            return;
        }
        if let Some(word) = argv.iter().skip(1).find(|word| is_the_script(word)) {
            self.own_text.push(self.line_at(word.span.start));
        }
    }

    /// The script reads its own text, and `purified` has more lines or fewer.
    pub(super) fn warn_of_own_text(&mut self, original: &str, purified: &str) {
        if original.lines().count() == purified.lines().count() {
            return;
        }
        let warnings = std::mem::take(&mut self.own_text).into_iter();
        self.warnings.extend(warnings.map(|line| {
            Warning {
                line,
                message: "the script reads its own text here, and the purified script has other \
                      line numbers"
                    .to_string(),
            }
        }));
    }
}
