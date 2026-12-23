//! `$x` and `${...}`: what POSIX sh has, what can be translated, what cannot.

use super::{Editor, Joins, Res};
use crate::bash_parser::shell_ast::*;

/// A `${...}` split into its pieces.
pub(super) struct Expansion<'a> {
    pub name: &'a str,
    /// `${#name}`
    length: bool,
    subscript: Option<&'a str>,
    /// From the operator to the end, such as `:-default`
    pub operation: &'a str,
}

impl Expansion<'_> {
    /// Whether this is the value of the variable: `$x`, or `${x:-y}` and the like.
    pub(super) fn gives_value(&self) -> bool {
        let operation = self.operation.trim_start_matches(':');
        let is_plain = !self.length && self.subscript.is_none();
        is_plain && (operation.is_empty() || operation.starts_with(['-', '=', '?']))
    }
}

/// How a parameter was written once translated.
pub(super) struct Param {
    pub text: String,
    /// Can hold blanks or glob characters, so it needs double quotes
    pub needs_quotes: bool,
    /// Why the text differs from the script, if it does
    pub why: &'static str,
}

pub(super) fn split(raw: &str) -> Option<Expansion<'_>> {
    let Some(body) = raw.strip_prefix("${") else {
        return Some(Expansion {
            name: raw.strip_prefix('$')?,
            length: false,
            subscript: None,
            operation: "",
        });
    };
    let body = body.strip_suffix('}')?;
    let after_hash = body.strip_prefix('#').filter(|rest| {
        let end = name_end(rest);
        end > 0 && (rest.len() == end || rest[end..].starts_with('['))
    });
    let rest = after_hash.unwrap_or(body);
    let (name, mut operation) = rest.split_at(name_end(rest));
    let mut subscript = None;
    if let Some(inside) = operation.strip_prefix('[') {
        let end = inside.find(']')?;
        subscript = Some(&inside[..end]);
        operation = &inside[end + 1..];
    }
    (!name.is_empty()).then_some(Expansion {
        name,
        length: after_hash.is_some(),
        subscript,
        operation,
    })
}

fn name_end(s: &str) -> usize {
    match s.chars().next() {
        Some(c) if c.is_ascii_digit() => {
            s.len() - s.trim_start_matches(|c: char| c.is_ascii_digit()).len()
        }
        Some(c) if c.is_ascii_alphabetic() || c == '_' => s
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(s.len()),
        Some('@' | '*' | '#' | '?' | '-' | '$' | '!') => 1,
        _ => 0,
    }
}

/// The operator of `:-x`, `=x`, `%%x` and so on, if POSIX has it.
pub(super) fn posix_operator(operation: &str) -> Option<&str> {
    [
        ":-", ":=", ":?", ":+", "##", "%%", "-", "=", "?", "+", "#", "%",
    ]
    .into_iter()
    .find(|op| operation.starts_with(op))
}

/// The `:-y` of `${x:-y}`.
pub(super) fn operation_of(raw: &str) -> &str {
    split(raw).map(|e| e.operation).unwrap_or_default()
}

/// The `x` of `$x` and `${x:-y}`.
pub(super) fn name_of(raw: &str) -> &str {
    split(raw).map(|e| e.name).unwrap_or_default()
}

/// Whether this is a `${x%pattern}`, whose result is never several words.
pub(super) fn cuts(raw: &str) -> bool {
    operation_of(raw).starts_with(['#', '%'])
}

/// `$@`, `${@}` or `${@:-x}`
pub(super) fn is_all_arguments(part: &Part) -> bool {
    matches!(part, Part::Param { raw, .. } if raw == "$@" || raw.starts_with("${@"))
}

fn gives_default(operator: &str) -> bool {
    operator.contains(['-', '=', '?'])
}

/// Where a `${...}` stands.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Quoting {
    /// Between double quotes, or in a here-document
    InQuotes,
    /// Outside quotes; `purify` puts it between double quotes
    GetsQuotes,
    /// Outside quotes, and it stays there
    Unquoted,
    /// In the pattern of a quoted `${x%pattern}`, where quotes work again
    InPattern,
}

impl Editor {
    /// Translate a parameter.
    pub(super) fn param(
        &mut self,
        raw: &str,
        inner: &[Part],
        span: Span,
        quoting: Quoting,
    ) -> Res<Param> {
        let Some(expansion) = split(raw) else {
            return self.refuse_at(span, format!("`{raw}`"));
        };
        if let Some(text) = self.replaced_variable(&expansion, raw, span)? {
            let needs_quotes = text.starts_with("$(") || text == "$0";
            return Ok(Param {
                text,
                needs_quotes,
                why: if super::variables::CHANGING_VARIABLES.contains(&expansion.name) {
                    "every run must give the same result"
                } else {
                    "only bash sets this variable"
                },
            });
        }
        self.check_operation(&expansion, raw, span, quoting)?;
        if expansion.length && matches!(expansion.name, "@" | "*") {
            return Ok(plain("$#"));
        }
        self.operand(expansion.operation, inner, span, quoting)?;
        let text = self.joined_arguments(&expansion, raw, span)?;
        let why = if text.contains('*') && raw.contains('@') {
            "`$@` gives several words here in sh, and `$*` gives one"
        } else {
            "a digit after a variable can be read as part of its name"
        };
        Ok(Param {
            text,
            needs_quotes: !is_number(&expansion),
            why,
        })
    }

    /// Where bash joins `"$@"` into one text, `[` in sh gets several words. `"$*"` is
    /// one text in both, but follows `IFS`; bash uses a space whatever `IFS` is.
    fn joined_arguments(&self, e: &Expansion<'_>, raw: &str, span: Span) -> Res<String> {
        let text = self.braced_before_digit(e, raw, span);
        let joined = match self.joins {
            Joins::No => false,
            Joins::Word => e.name == "@",
            Joins::HereDocument => matches!(e.name, "@" | "*"),
        };
        if !joined {
            return Ok(text);
        }
        if self.facts.sets_ifs {
            let what = format!("`{raw}` as one text, in a script that sets `IFS`");
            return self.refuse_at(span, what);
        }
        Ok(text.replacen('@', "*", 1))
    }

    /// `$1x` is safe, but `$10` needs braces to keep meaning `${1}0` in every sh.
    fn braced_before_digit(&self, e: &Expansion<'_>, raw: &str, span: Span) -> String {
        let next_is_digit = matches!(self.src.get(span.end), Some(c) if c.is_ascii_digit());
        let one_digit = matches!(e.name.as_bytes(), [b'0'..=b'9']);
        if next_is_digit && !raw.starts_with("${") && one_digit {
            return format!("${{{}}}", e.name);
        }
        self.render(span)
    }

    fn check_operation(
        &self,
        e: &Expansion<'_>,
        raw: &str,
        span: Span,
        quoting: Quoting,
    ) -> Res<()> {
        if e.subscript.is_some() {
            return self.refuse_at(span, format!("the array `{raw}`"));
        }
        if e.operation.is_empty() {
            return Ok(());
        }
        let what = match posix_operator(e.operation) {
            Some(op) if matches!(e.name, "@" | "*") => match self.other_test(e, op, quoting) {
                Some(what) => what,
                None => return Ok(()),
            },
            // `${!#}` is the last argument, not a pattern for `$!`
            Some("#" | "##" | "?") if e.name == "!" => "an indirect variable",
            Some(_) => return Ok(()),
            None if e.name == "!" => "an indirect variable",
            None => bash_operation(e.operation),
        };
        self.refuse_at(span, format!("{what}, `{raw}`"))
    }

    /// Why sh reads a `${@...}` or `${*...}` in another way than bash.
    fn other_test(&self, e: &Expansion<'_>, op: &str, quoting: Quoting) -> Option<&'static str> {
        if op.contains(['#', '%']) {
            return Some("a pattern on every argument");
        }
        if self.facts.is_sh {
            return None;
        }
        let in_quotes = quoting == Quoting::InQuotes;
        let keeps_all = matches!(e.operation, "+\"$@\"" | "+$@");
        if in_quotes && self.joins == Joins::No && (keeps_all || op == ":+" && e.name == "@") {
            return Some(NO_WORD);
        }
        if keeps_all {
            return None;
        }
        // Without arguments, `$@` is not set in bash. In sh it is set, and empty.
        if !op.starts_with(':') {
            return Some("a test for no arguments without a `:`");
        }
        // One empty argument is nothing in sh. In bash it is only nothing in quotes.
        (!in_quotes).then_some("a test for no arguments without quotes")
    }
}

/// Without arguments, bash gives no word at all for some quoted texts, such as
/// `"$x$@"`. sh gives an empty word.
pub(super) const NO_WORD: &str = "a word that bash leaves out without arguments";

/// Whether an operand gives the arguments of the script.
pub(super) fn has_all_arguments(inner: &[Part]) -> bool {
    inner.iter().any(|part| match part {
        Part::Double { parts, .. } => has_all_arguments(parts),
        Part::Param { raw, inner, .. } => {
            let all = is_all_arguments(part) || matches!(raw.as_str(), "$*" | "${*}");
            all || !cuts(raw) && has_all_arguments(inner)
        }
        _ => false,
    })
}

/// What an operator that POSIX lacks does.
fn bash_operation(operation: &str) -> &'static str {
    match operation.chars().next() {
        Some('/') => "replacing text in a variable",
        Some('^' | ',') => "changing the case of a variable",
        Some(':') => "taking part of a variable",
        Some('@') => "a `${x@...}` operator",
        _ => "this expansion",
    }
}

fn plain(text: &str) -> Param {
    Param {
        text: text.to_string(),
        needs_quotes: false,
        why: "this expansion is only in bash",
    }
}

/// `${#x}`, `$?`, `$#`, `$$` and `$!` are always a number, which needs no quotes.
fn is_number(e: &Expansion<'_>) -> bool {
    e.length || matches!(e.name, "?" | "#" | "$" | "!") && e.operation.is_empty()
}

/// `${x}` or an expansion with a default, not `${#x}` or `${x[0]}`.
pub(super) fn is_plain_or_default(e: &Expansion<'_>) -> bool {
    let operator = posix_operator(e.operation).unwrap_or_default();
    !e.length && e.subscript.is_none() && (e.operation.is_empty() || gives_default(operator))
}

/// `$BASH_SOURCE` is `$0` in a script that runs on its own.
pub(super) fn script_path(e: &Expansion<'_>) -> Option<String> {
    if e.name != "BASH_SOURCE" || !matches!(e.subscript, None | Some("0")) || e.length {
        return None;
    }
    if is_plain_or_default(&Expansion {
        subscript: None,
        ..*e
    }) {
        return Some("$0".to_string());
    }
    // `${BASH_SOURCE%/*}` works the same on `$0`
    let operator = posix_operator(e.operation).unwrap_or_default();
    let cuts = operator.contains(['%', '#']);
    cuts.then(|| format!("${{0{}}}", e.operation))
}
