//! The values that a script gives to its variables, as far as its text shows them.

use super::commands::static_text;
use super::params::split;
use crate::bash_parser::shell_ast::*;
use std::collections::{HashMap, HashSet};

/// The most values that are put together for one word
const MOST: usize = 64;

/// How often values that are made of others are put together
const ROUNDS: usize = 8;

#[derive(Debug, Clone)]
enum Piece {
    Text(String),
    /// `$name`, or `${name:-text}`
    Value(String, Option<String>),
}

/// What one value is made of
#[derive(Debug, Clone)]
struct Made {
    pieces: Vec<Piece>,
    /// Each word in it is a value, as in `for name in $words`
    each: bool,
}

#[derive(Debug, Clone, Default)]
pub(super) struct Values {
    /// What the script makes the values of. It leaves out what a command prints.
    given: HashMap<String, Vec<Made>>,
    known: HashMap<String, Vec<String>>,
    /// Whether `known` has all that is `given`
    settled: bool,
}

/// The pieces of a word, unless only a run of the script shows what is in it
fn pieces_of(parts: &[Part]) -> Option<Vec<Piece>> {
    let mut pieces = Vec::new();
    for part in parts {
        match part {
            Part::Double { parts, .. } => pieces.append(&mut pieces_of(parts)?),
            Part::Param { raw, .. } => pieces.push(value_of(raw)?),
            Part::AnsiC { .. } => pieces.push(text_of(part)),
            part if part.is_static() => pieces.push(text_of(part)),
            _ => return None,
        }
    }
    Some(pieces)
}

fn text_of(part: &Part) -> Piece {
    Piece::Text(static_text(std::slice::from_ref(part)))
}

fn value_of(raw: &str) -> Option<Piece> {
    let expansion = split(raw).filter(|expansion| expansion.gives_value())?;
    let default = default_in(expansion.operation);
    Some(Piece::Value(expansion.name.to_string(), default))
}

/// The `echo -e` of `:-"echo -e"`, if it is plain text
fn default_in(operation: &str) -> Option<String> {
    let text = operation.strip_prefix(':').unwrap_or(operation);
    let text = text.strip_prefix(['-', '='])?;
    let quoted = |mark: char| text.strip_prefix(mark)?.strip_suffix(mark);
    let text = quoted('"').or_else(|| quoted('\'')).unwrap_or(text);
    let is_plain = !text.contains(['"', '\'', '\\', '$', '`']);
    is_plain.then(|| text.to_string())
}

impl Values {
    /// The script gives `name` a value, or appends to it with `+=`.
    pub(super) fn give(&mut self, name: &str, parts: &[Part], appends: bool) {
        let Some(mut pieces) = pieces_of(parts) else {
            return;
        };
        if let Some(Piece::Text(text)) = pieces.first_mut() {
            // `export name=value` is one word
            let value = text.strip_prefix(name).and_then(|t| t.strip_prefix('='));
            if let Some(value) = value {
                *text = value.to_string();
            }
        }
        if appends {
            pieces.insert(0, Piece::Value(name.to_string(), None));
        }
        self.note(name, pieces, false);
    }

    /// `for name in item` gives `name` each word of the item.
    pub(super) fn give_each(&mut self, name: &str, item: &[Part]) {
        let each = !matches!(item, [Part::Double { .. } | Part::Single { .. }]);
        if let Some(pieces) = pieces_of(item) {
            self.note(name, pieces, each);
        }
    }

    fn note(&mut self, name: &str, pieces: Vec<Piece>, each: bool) {
        let given = self.given.entry(name.to_string()).or_default();
        given.push(Made { pieces, each });
        self.settled = false;
    }

    /// `${name:=text}` gives a value too.
    pub(super) fn give_default(&mut self, raw: &str) {
        let given = split(raw).filter(|e| e.operation.trim_start_matches(':').starts_with('='));
        let text = given.and_then(|e| Some((e.name, default_in(e.operation)?)));
        if let Some((name, text)) = text {
            self.note(name, vec![Piece::Text(text)], false);
        }
    }

    /// Puts together the values that are made of others, as in `E="$E -e"`.
    pub(super) fn settle(&mut self) {
        for _ in 0..ROUNDS {
            if self.settled {
                break;
            }
            let known = self.given.iter().map(|(name, given)| {
                let mut seen = HashSet::new();
                let texts = given.iter().flat_map(|made| self.values_of(made));
                (
                    name.clone(),
                    texts.filter(|text| seen.insert(text.clone())).collect(),
                )
            });
            let known: HashMap<String, Vec<String>> = known.collect();
            self.settled = known == self.known;
            self.known = known;
        }
        self.settled = true;
    }

    fn values_of(&self, made: &Made) -> Vec<String> {
        let texts = self.texts(&made.pieces);
        if !made.each {
            return texts;
        }
        let words = texts.iter().flat_map(|text| text.split_whitespace());
        words.map(str::to_string).collect()
    }

    /// What `pieces` can be together; nothing if one of them has no known value
    fn texts(&self, pieces: &[Piece]) -> Vec<String> {
        if let [piece] = pieces {
            return self.ways(piece, usize::MAX);
        }
        let mut texts = vec![String::new()];
        for piece in pieces {
            let ways = self.ways(piece, MOST);
            let together = texts
                .iter()
                .flat_map(|text| ways.iter().map(move |way| format!("{text}{way}")));
            texts = together.take(MOST).collect();
        }
        texts
    }

    /// What `piece` can be, but no more than `most` values
    fn ways(&self, piece: &Piece, most: usize) -> Vec<String> {
        match piece {
            Piece::Text(text) => vec![text.clone()],
            Piece::Value(name, default) => {
                let known = self.known.get(name).into_iter().flatten();
                known.chain(default).take(most).cloned().collect()
            }
        }
    }

    /// What a word can be. Nothing, if the text of the script does not show it.
    pub(super) fn of(&self, parts: &[Part]) -> Vec<String> {
        pieces_of(parts).map_or_else(Vec::new, |pieces| self.texts(&pieces))
    }
}
