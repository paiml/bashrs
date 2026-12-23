//! `$x` and `${...}`: what POSIX sh has, what can be translated, what cannot.

use super::{text, Editor, Joins, Res};
use crate::bash_parser::shell_ast::*;

/// A `${...}` split into its pieces.
struct Expansion<'a> {
    name: &'a str,
    /// `${#name}`
    length: bool,
    subscript: Option<&'a str>,
    /// From the operator to the end, such as `:-default`
    operation: &'a str,
}

/// How a parameter was written once translated.
pub(super) struct Param {
    pub text: String,
    /// Can hold blanks or glob characters, so it needs double quotes
    pub needs_quotes: bool,
    /// Why the text differs from the script, if it does
    pub why: &'static str,
}

/// Variables bash sets that sh does not, and the reason they are refused.
const BASH_VARIABLES: [&str; 27] = [
    "BASH",
    "BASHOPTS",
    "BASH_ALIASES",
    "BASH_ARGC",
    "BASH_ARGV",
    "BASH_COMMAND",
    "BASH_EXECUTION_STRING",
    "BASH_LINENO",
    "BASH_REMATCH",
    "BASH_SUBSHELL",
    "BASH_VERSINFO",
    "BASH_VERSION",
    "COMP_CWORD",
    "COMP_LINE",
    "COMP_WORDS",
    "COPROC",
    "DIRSTACK",
    "EPOCHREALTIME",
    "EPOCHSECONDS",
    "FUNCNAME",
    "GROUPS",
    "HOSTTYPE",
    "MACHTYPE",
    "MAPFILE",
    "OSTYPE",
    "PIPESTATUS",
    "SRANDOM",
];

/// Variables with another value on every run. Purify makes them 0.
pub(super) const CHANGING_VARIABLES: [&str; 4] = ["RANDOM", "SECONDS", "BASHPID", "PPID"];

fn split(raw: &str) -> Option<Expansion<'_>> {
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
fn posix_operator(operation: &str) -> Option<&str> {
    [
        ":-", ":=", ":?", ":+", "##", "%%", "-", "=", "?", "+", "#", "%",
    ]
    .into_iter()
    .find(|op| operation.starts_with(op))
}

/// `$@`, `${@}` or `${@:-x}`
pub(super) fn is_all_arguments(part: &Part) -> bool {
    matches!(part, Part::Param { raw, .. } if raw == "$@" || raw.starts_with("${@"))
}

fn gives_default(operator: &str) -> bool {
    operator.contains(['-', '=', '?'])
}

impl Editor {
    /// Translate a parameter. `quoted` is true between double quotes.
    pub(super) fn param(
        &mut self,
        raw: &str,
        inner: &[Part],
        span: Span,
        quoted: bool,
    ) -> Res<Param> {
        let Some(expansion) = split(raw) else {
            return self.refuse_at(span, format!("`{raw}`"));
        };
        if let Some(text) = self.replaced_variable(&expansion, raw, span)? {
            let needs_quotes = text.starts_with("$(") || text == "$0";
            return Ok(Param {
                text,
                needs_quotes,
                why: if CHANGING_VARIABLES.contains(&expansion.name) {
                    "every run must give the same result"
                } else {
                    "only bash sets this variable"
                },
            });
        }
        self.check_operation(&expansion, raw, span)?;
        if expansion.length && matches!(expansion.name, "@" | "*") {
            return Ok(plain("$#"));
        }
        if !quoted {
            self.quoted_operand(&expansion, inner, span);
        }
        inner
            .iter()
            .try_for_each(|part| self.part_in_quotes(part))?;
        Ok(Param {
            text: self.joined_arguments(&expansion, raw, span)?,
            needs_quotes: !is_number(&expansion),
            why: "a digit after a variable can be read as part of its name",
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

    /// Variables that only bash sets, unless the script gives them a value.
    fn replaced_variable(
        &mut self,
        e: &Expansion<'_>,
        raw: &str,
        span: Span,
    ) -> Res<Option<String>> {
        if let Some(text) = script_path(e) {
            return Ok(Some(text));
        }
        let changes = CHANGING_VARIABLES.contains(&e.name);
        if self.facts.assigned.contains(e.name) && !changes {
            return Ok(None);
        }
        let operator = posix_operator(e.operation).unwrap_or_default();
        let value = match e.name {
            _ if changes => "0",
            "UID" => "$(id -ru)",
            "EUID" => "$(id -u)",
            "HOSTNAME" => "$(hostname)",
            // Asks whether bash is running; the answer in sh is no
            "BASH_VERSION" if operator.contains(['-', '+']) => return Ok(None),
            name if is_bash_only(name) => {
                return self.refuse_at(span, format!("the bash variable `{raw}`"));
            }
            _ => return Ok(None),
        };
        if !is_plain_or_default(e) {
            return self.refuse_at(span, format!("`{raw}`"));
        }
        if changes {
            self.warn_at(
                span,
                format!("`{raw}` is now 0, so that every run gives the same result"),
            );
        }
        Ok(Some(value.to_string()))
    }

    fn check_operation(&self, e: &Expansion<'_>, raw: &str, span: Span) -> Res<()> {
        if e.subscript.is_some() {
            return self.refuse_at(span, format!("the array `{raw}`"));
        }
        if e.operation.is_empty() {
            return Ok(());
        }
        let what = match posix_operator(e.operation) {
            Some(op) if op.contains(['#', '%']) && matches!(e.name, "@" | "*") => {
                "a pattern on every argument"
            }
            Some(_) => return Ok(()),
            None if e.name == "!" => "an indirect variable",
            None => match e.operation.chars().next() {
                Some('/') => "replacing text in a variable",
                Some('^' | ',') => "changing the case of a variable",
                Some(':') => "taking part of a variable",
                Some('@') => "a `${x@...}` operator",
                _ => "this expansion",
            },
        };
        self.refuse_at(span, format!("{what}, `{raw}`"))
    }

    /// Between double quotes, `'` is an ordinary character. So when quotes go
    /// around `${x:-'a b'}`, its text must be written without them.
    fn quoted_operand(&mut self, e: &Expansion<'_>, inner: &[Part], span: Span) {
        let operator = posix_operator(e.operation).unwrap_or_default();
        if operator.is_empty()
            || operator.contains(['#', '%'])
            || keeps_words(self, inner, span, operator)
        {
            return;
        }
        for piece in self.operand_quotes(inner, span) {
            let source = self.source(piece);
            let value = match source.strip_prefix('\\') {
                Some(c) if ["$", "`", "\"", "\\", "\n", "}"].contains(&c) => continue,
                Some(c) => c.to_string(),
                None => source.trim_matches('\'').to_string(),
            };
            self.replace(
                piece,
                text::in_double_quotes(&value).replace('}', r"\}"),
                "between double quotes, a single quote is ordinary text",
            );
        }
    }

    /// The `'...'` strings and `\c` escapes that belong to `${...}` itself.
    fn operand_quotes(&self, inner: &[Part], span: Span) -> Vec<Span> {
        let mut found = Vec::new();
        let mut at = span.start + 2;
        while at < span.end {
            if let Some(part) = inner.iter().find(|p| p.span().start == at) {
                at = part.span().end;
                continue;
            }
            let end = match self.src[at] {
                '\\' => at + 2,
                '\'' => {
                    let close = self.src[at + 1..span.end].iter().position(|c| *c == '\'');
                    close.map_or(span.end, |n| at + n + 2)
                }
                _ => {
                    at += 1;
                    continue;
                }
            };
            found.push(Span { start: at, end });
            at = end;
        }
        found
    }

    /// `${x:+"$x"}` and `${x:+-o "$x"}` give no word or several, by design.
    pub(super) fn param_keeps_words(&self, raw: &str, inner: &[Part], span: Span) -> bool {
        let operation = split(raw).map(|e| e.operation).unwrap_or_default();
        let operator = posix_operator(operation).unwrap_or_default();
        keeps_words(self, inner, span, operator)
    }
}

fn keeps_words(editor: &Editor, inner: &[Part], span: Span, operator: &str) -> bool {
    if !operator.contains(['+', '-']) {
        return false;
    }
    let quotes = editor.operand_quotes(inner, span);
    let covered = |at: usize| {
        let within = |s: &Span| s.start <= at && at < s.end;
        quotes.iter().any(within) || inner.iter().any(|p| within(&p.span()))
    };
    let has_blank = (span.start..span.end).any(|at| editor.src[at].is_whitespace() && !covered(at));
    let whole_operand_quoted = operator.contains('+')
        && matches!(inner, [Part::Double { span: quoted, .. }]
            if quoted.end + 1 == span.end && editor.source(Span { start: span.start, end: quoted.start }).ends_with(operator));
    has_blank || whole_operand_quoted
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

fn is_bash_only(name: &str) -> bool {
    name.starts_with("BASH_") || BASH_VARIABLES.contains(&name)
}

/// `${x}` or an expansion with a default, not `${#x}` or `${x[0]}`.
fn is_plain_or_default(e: &Expansion<'_>) -> bool {
    let operator = posix_operator(e.operation).unwrap_or_default();
    !e.length && e.subscript.is_none() && (e.operation.is_empty() || gives_default(operator))
}

/// `$BASH_SOURCE` is `$0` in a script that runs on its own.
fn script_path(e: &Expansion<'_>) -> Option<String> {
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
