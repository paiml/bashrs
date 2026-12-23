//! Words: quoting, brace lists, `$'...'`, backticks.

use super::params::Param;
use super::{text, Editor, Joins, Res};
use crate::bash_parser::shell_ast::*;

/// What the shell does with the word, which decides how it is quoted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Use {
    /// An argument: bash would split an unquoted `$x`
    Argument,
    /// Never split, as in `x=$y`; quotes change nothing
    Whole,
    /// Left as the author wrote it: `for` items and `case` patterns
    AsWritten,
}

const MOST_BRACE_WORDS: usize = 1000;

const UNSPLIT: &str = "without quotes, the shell splits the value at spaces and expands `*`";
const NO_ANSI_C: &str = "sh has no `$'...'`";
const ERREXIT_STAYS_ON: &str = "sh keeps `set -e` on inside `$( )`; bash turns it off";

impl Editor {
    pub(super) fn unsplit_word(&mut self, word: &Word) -> Res<()> {
        self.word(word, Use::Whole)
    }

    pub(super) fn argument(&mut self, word: &Word) -> Res<()> {
        self.home_in_argument(word);
        self.word(word, Use::Argument)?;
        self.brace_list(word)
    }

    pub(super) fn loop_items(&mut self, items: &[Word]) -> Res<()> {
        for item in items {
            self.word(item, Use::AsWritten)?;
            self.brace_list(item)?;
        }
        Ok(())
    }

    pub(super) fn pattern_word(&mut self, word: &Word) -> Res<()> {
        self.word_joining(word, Use::AsWritten, Joins::Word)?;
        for part in &word.parts {
            if let Part::Lit {
                glob: true, span, ..
            } = part
            {
                let source = self.source(*span);
                if source.contains("[^") && !source.contains(r"\[^") {
                    self.replace(
                        *span,
                        source.replace("[^", "[!"),
                        "in a pattern, sh writes `[^` as `[!`",
                    );
                }
            }
        }
        Ok(())
    }

    fn word(&mut self, word: &Word, purpose: Use) -> Res<()> {
        let joins = match purpose {
            Use::Whole => Joins::Word,
            _ => Joins::No,
        };
        self.word_joining(word, purpose, joins)
    }

    fn word_joining(&mut self, word: &Word, purpose: Use, joins: Joins) -> Res<()> {
        self.special_tilde(word);
        self.joining(joins, |editor| {
            word.parts.iter().try_for_each(|p| editor.part(p, purpose))
        })
    }

    fn part(&mut self, part: &Part, purpose: Use) -> Res<()> {
        match part {
            Part::Lit { .. } | Part::Single { .. } => Ok(()),
            Part::Double { parts, span } => {
                parts.iter().try_for_each(|p| self.part_in_quotes(p))?;
                self.without_locale_mark(*span);
                Ok(())
            }
            Part::AnsiC { raw, span } => {
                let value = self.ansi_c(raw, *span)?;
                self.replace(*span, text::single_quoted(&value), NO_ANSI_C);
                Ok(())
            }
            Part::Param { raw, inner, span } => self.bare_param(raw, inner, *span, purpose),
            Part::Arith { inner, span, .. } => self.arith_expansion(*span, inner),
            Part::CmdSubst { span, .. } => {
                self.substitution(part, false)?;
                self.quote(*span, purpose)
            }
            Part::ProcSubst { raw, span, .. } => {
                self.refuse_at(*span, format!("process substitution, `{raw}`"))
            }
        }
    }

    /// A part inside double quotes or a here-document.
    pub(super) fn part_in_quotes(&mut self, part: &Part) -> Res<()> {
        match part {
            Part::Param { raw, inner, span } => {
                let param = self.param(raw, inner, *span, true)?;
                self.replace_if_changed(*span, param);
                Ok(())
            }
            Part::CmdSubst { .. } => self.substitution(part, true),
            Part::AnsiC { raw, span } => {
                let value = self.ansi_c(raw, *span)?;
                let text = text::in_double_quotes(&value).replace('}', r"\}");
                self.replace(*span, text, NO_ANSI_C);
                Ok(())
            }
            _ => self.part(part, Use::Whole),
        }
    }

    fn bare_param(&mut self, raw: &str, inner: &[Part], span: Span, purpose: Use) -> Res<()> {
        if !raw.starts_with('$') {
            return self.refuse_at(span, format!("the array `{raw}`"));
        }
        let as_written = purpose == Use::AsWritten;
        if as_written || self.param_keeps_words(raw, inner, span) {
            let blanks = purpose == Use::Argument && raw.contains([' ', '\t']);
            let param = self.param(raw, inner, span, as_written)?;
            self.replace_if_changed(span, param);
            if blanks {
                self.warn_at(
                    span,
                    format!("`{raw}` is left unquoted: it can give several words"),
                );
            }
            return Ok(());
        }
        let param = self.param(raw, inner, span, false)?;
        let needs_quotes = param.needs_quotes;
        self.replace_if_changed(span, param);
        match raw {
            "$@" | "$*" | "${@}" | "${*}" => {
                let all = if purpose == Use::Argument {
                    "\"$@\""
                } else {
                    "\"$*\""
                };
                if purpose == Use::Argument {
                    self.warn_at(
                        span,
                        format!("`{raw}` is now {all}: each argument stays one word"),
                    );
                }
                self.replace(span, all, UNSPLIT);
                Ok(())
            }
            _ if needs_quotes => self.quote(span, purpose),
            _ => Ok(()),
        }
    }

    fn quote(&mut self, span: Span, purpose: Use) -> Res<()> {
        if purpose == Use::AsWritten {
            return Ok(());
        }
        if purpose == Use::Argument {
            let written = self.source(span);
            let shown = written.lines().next().unwrap_or_default().to_string();
            self.warn_at(
                span,
                format!("`{shown}` is now quoted, so it is always one word"),
            );
        }
        let quoted = format!("\"{}\"", self.render(span));
        self.replace(span, quoted, UNSPLIT);
        Ok(())
    }

    fn replace_if_changed(&mut self, span: Span, param: Param) {
        if self.render(span) != param.text {
            self.replace(span, param.text, param.why);
        }
    }

    /// `$"..."` asks for a translation; sh prints the text as it is.
    fn without_locale_mark(&mut self, span: Span) {
        if self.src.get(span.start) == Some(&'$') {
            let text = self.render(span);
            self.replace(span, text[1..].to_string(), "sh has no `$\"...\"`");
        }
    }

    pub(super) fn ansi_c(&self, raw: &str, span: Span) -> Res<String> {
        let inner = raw.strip_prefix("$'").and_then(|r| r.strip_suffix('\''));
        match inner.and_then(text::decode_ansi_c) {
            Some(value) => Ok(value),
            None => self.refuse_at(span, format!("the string {raw}")),
        }
    }

    // ---- command substitution --------------------------------------------

    fn substitution(&mut self, part: &Part, in_quotes: bool) -> Res<()> {
        let Part::CmdSubst {
            raw,
            backtick,
            body,
            span,
        } = part
        else {
            return Ok(());
        };
        if *backtick {
            let command = text::backtick_command(raw, in_quotes);
            let code = self.nested(&command, span.start)?;
            let last = code.lines().last().unwrap_or_default();
            let before = if self.facts.errexit_cuts(body) {
                "set +e; "
            } else if code.starts_with('(') {
                " "
            } else {
                ""
            };
            let after = if last.contains('#') || last.ends_with('\\') {
                "\n"
            } else {
                ""
            };
            if before.starts_with("set") {
                self.reasons.push((span.start, ERREXIT_STAYS_ON));
            }
            self.replace(
                *span,
                format!("$({before}{code}{after})"),
                "`$( )` does the same as backticks and is easier to read",
            );
            return Ok(());
        }
        self.nodes(body, super::Place::List)?;
        self.file_contents(body);
        if self.facts.errexit_cuts(body) && !raw.starts_with("$(set +e") {
            let code = self.render(*span);
            self.replace(
                *span,
                format!("$(set +e; {}", code[2..].trim_start_matches(' ')),
                ERREXIT_STAYS_ON,
            );
        } else if raw.starts_with("$((") {
            // sh reads `$((` as arithmetic, even in `$((a); b)`
            let code = self.render(*span);
            self.replace(
                *span,
                format!("$( {}", &code[2..]),
                "sh reads `$((` as the start of arithmetic",
            );
        }
        Ok(())
    }

    /// `$(<file)` is `$(cat <file)`.
    fn file_contents(&mut self, body: &[Node]) {
        let [Node {
            kind: Kind::Simple(simple),
            span,
            ..
        }] = body
        else {
            return;
        };
        let only_reads = matches!(&simple.redirects[..], [r] if r.op == "<");
        if only_reads && simple.argv.is_empty() && simple.assignments.is_empty() {
            let text = format!("cat {}", self.render(*span));
            self.replace(*span, text, "sh has no `$(<file)`");
        }
    }

    // ---- `~` ---------------------------------------------------------------

    /// `~+` and `~-`
    fn special_tilde(&mut self, word: &Word) {
        let Some(Part::Lit { span, .. }) = word.parts.first() else {
            return;
        };
        let source = self.source(*span);
        for (tilde, variable) in [("~+", "\"$PWD\""), ("~-", "\"$OLDPWD\"")] {
            if let Some(rest) = source.strip_prefix(tilde) {
                if rest.starts_with('/') || word.text == tilde {
                    self.replace(*span, format!("{variable}{rest}"), "sh has no `~+` or `~-`");
                }
            }
        }
    }

    /// bash expands `~` in the argument `dir=~/x`; sh does not.
    fn home_in_argument(&mut self, word: &Word) {
        let Some(Part::Lit { span, .. }) = word.parts.first() else {
            return;
        };
        let source = self.source(*span);
        let Some((name, value)) = source.split_once('=') else {
            return;
        };
        if let Some(rest) = value.strip_prefix('~').filter(|_| text::is_name(name)) {
            if rest.starts_with('/') || (rest.is_empty() && word.parts.len() == 1) {
                self.replace(
                    *span,
                    format!("{name}=\"$HOME\"{rest}"),
                    "sh leaves the `~` in `name=~` as it is",
                );
            }
        }
    }

    // ---- brace lists -------------------------------------------------------

    /// Write out `{a,b}` and `{1..3}`.
    fn brace_list(&mut self, word: &Word) -> Res<()> {
        let has_brace = |p: &Part| matches!(p, Part::Lit { value, .. } if value.contains('{'));
        if !word.parts.iter().any(has_brace) {
            return Ok(());
        }
        let mut atoms = Vec::new();
        for part in &word.parts {
            let text = self.render(part.span());
            match part {
                Part::Lit { .. } => push_atoms(&mut atoms, &text),
                Part::Param { raw, .. } if !raw.starts_with("${") => {
                    atoms.push(Atom::Bare(raw.clone(), text));
                }
                _ => atoms.push(Atom::Fixed(text)),
            }
        }
        let Some(words) = expand(&atoms, MOST_BRACE_WORDS) else {
            return self.refuse_at(word.span, format!("the long list `{}`", word.text));
        };
        if words.len() == 1 {
            return Ok(());
        }
        // bash writes the list out before it looks for variables
        if words.iter().any(|w| w.windows(2).any(joins_a_name)) {
            let what = format!("`{}`, where the list becomes part of the name", word.text);
            return self.refuse_at(word.span, what);
        }
        let words: Vec<String> = words
            .iter()
            .map(|w| join(w))
            .filter(|w| !w.is_empty())
            .collect();
        self.replace(word.span, words.join(" "), "sh has no `{a,b}` lists");
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Atom {
    /// An unquoted character
    Char(char),
    /// Quoted text or an expansion, kept as it is
    Fixed(String),
    /// `$x` or `$#` without braces, and its translation
    Bare(String, String),
}

impl Atom {
    fn text(&self) -> String {
        match self {
            Atom::Char(c) => c.to_string(),
            Atom::Fixed(text) | Atom::Bare(_, text) => text.clone(),
        }
    }

    fn is(&self, wanted: char) -> bool {
        *self == Atom::Char(wanted)
    }
}

/// Whether the second atom would lengthen the name of the variable before it
fn joins_a_name(pair: &[Atom]) -> bool {
    let [Atom::Bare(raw, _), Atom::Char(next)] = pair else {
        return false;
    };
    let is_name = |c: char| c == '_' || c.is_ascii_alphanumeric();
    text::is_name(&raw[1..]) && is_name(*next)
}

/// The text of a word. sh reads `$#1` in its own way, so it becomes `${#}1`.
fn join(word: &[Atom]) -> String {
    let mut out = String::new();
    for (at, atom) in word.iter().enumerate() {
        let next = word.get(at + 1);
        let before_digit = matches!(next, Some(Atom::Char(c)) if c.is_ascii_digit());
        match atom {
            Atom::Bare(raw, text) if raw == text && before_digit => {
                out.push_str(&format!("${{{}}}", &raw[1..]));
            }
            _ => out.push_str(&atom.text()),
        }
    }
    out
}

fn push_atoms(atoms: &mut Vec<Atom>, literal: &str) {
    let mut chars = literal.chars();
    while let Some(c) = chars.next() {
        match chars.clone().next() {
            Some(next) if c == '\\' => {
                chars.next();
                atoms.push(Atom::Fixed(format!("\\{next}")));
            }
            _ => atoms.push(Atom::Char(c)),
        }
    }
}

/// All the words a brace word stands for; `None` if there are over `most`.
fn expand(atoms: &[Atom], most: usize) -> Option<Vec<Vec<Atom>>> {
    let found = (0..atoms.len())
        .filter(|at| atoms[*at].is('{'))
        .find_map(|at| alternatives(&atoms[at..], most).map(|(list, len)| (at, list, len)));
    let Some((at, list, len)) = found else {
        return Some(vec![atoms.to_vec()]);
    };
    let tails = expand(&atoms[at + len..], most)?;
    let mut words = Vec::new();
    for alternative in list {
        for middle in expand(&alternative, most)? {
            for tail in &tails {
                words.push([&atoms[..at], &middle, tail].concat());
                if words.len() > most {
                    return None;
                }
            }
        }
    }
    Some(words)
}

/// The alternatives of the `{...}` at the start, and its length.
fn alternatives(atoms: &[Atom], most: usize) -> Option<(Vec<Vec<Atom>>, usize)> {
    let mut depth = 0;
    let mut commas = Vec::new();
    let mut end = None;
    for (i, atom) in atoms.iter().enumerate() {
        match atom {
            Atom::Char('{') => depth += 1,
            Atom::Char('}') => depth -= 1,
            Atom::Char(',') if depth == 1 => commas.push(i),
            _ => {}
        }
        if depth == 0 {
            end = Some(i);
            break;
        }
    }
    let end = end?;
    if commas.is_empty() {
        let text: String = atoms[1..end].iter().map(Atom::text).collect();
        let words = sequence(&text, most)?;
        let words = words.iter().map(|w| w.chars().map(Atom::Char).collect());
        return Some((words.collect(), end + 1));
    }
    let mut list = Vec::new();
    let mut from = 1;
    for to in commas.into_iter().chain([end]) {
        list.push(atoms[from..to].to_vec());
        from = to + 1;
    }
    Some((list, end + 1))
}

/// `1..5`, `01..10..2` or `a..e`. One more than `most` marks a longer list.
fn sequence(text: &str, most: usize) -> Option<Vec<String>> {
    let pieces: Vec<&str> = text.split("..").collect();
    let (first, last, step) = match pieces[..] {
        [first, last] => (first, last, 1),
        [first, last, step] => (first, last, step.parse::<i64>().ok()?.abs().max(1)),
        _ => return None,
    };
    let one_letter = |s: &str| {
        let mut chars = s.chars();
        let c = chars.next().filter(char::is_ascii_alphabetic)?;
        chars.next().is_none().then_some(i64::from(u32::from(c)))
    };
    let (from, to, letters) = match (one_letter(first), one_letter(last)) {
        (Some(a), Some(b)) => (a, b, true),
        _ => (first.parse().ok()?, last.parse().ok()?, false),
    };
    let padded =
        |s: &str| s.trim_start_matches('-').len() > 1 && s.trim_start_matches('-').starts_with('0');
    let width = if padded(first) || padded(last) {
        first.len().max(last.len())
    } else {
        0
    };
    let show = |n: i64| match u8::try_from(n) {
        Ok(byte) if letters => char::from(byte).to_string(),
        _ => format!("{n:0width$}"),
    };
    let count = usize::try_from((to - from).abs() / step).ok()?.min(most);
    let step = if to < from { -step } else { step };
    Some((0..=count).map(|i| show(from + step * i as i64)).collect())
}
