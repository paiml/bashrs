//! Words: quoting, brace lists, `$'...'`, backticks.

use super::declarations::is_named_by_value;
use super::params::{has_all_arguments, is_all_arguments, operation_of, posix_operator, Param};
use super::params::{Quoting, NO_WORD};
use super::variables::HOST_NAME;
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

/// Whether a word with the name of a variable can give several names, or none:
/// `$(cat .env)` and `"$@"`, but not `$name=$value`.
pub(super) fn gives_names(word: &Word) -> bool {
    let is_sign = |p: &Part| matches!(p, Part::Lit { value, .. } if value.contains('='));
    let is_bare = |p: &Part| matches!(p, Part::Param { .. } | Part::CmdSubst { .. });
    let in_quotes =
        |p: &Part| matches!(p, Part::Double { parts, .. } if parts.iter().any(is_all_arguments));
    let is_split = word.parts.iter().any(is_bare) && !word.parts.iter().any(is_sign);
    is_named_by_value(word) && (is_split || word.parts.iter().any(in_quotes))
}

/// Whether the wildcard `pattern`, which has to start with a dot to match a
/// hidden name, matches a name made of `dots` dots.
fn matches_dots(pattern: &str, dots: usize) -> bool {
    pattern.starts_with('.') && matches_rest(&pattern[1..], dots - 1)
}

fn matches_rest(pattern: &str, dots: usize) -> bool {
    let Some(first) = pattern.chars().next() else {
        return dots == 0;
    };
    let rest = &pattern[first.len_utf8()..];
    match first {
        '*' => (0..=dots).any(|left| matches_rest(rest, left)),
        '.' | '?' => dots > 0 && matches_rest(rest, dots - 1),
        '[' => rest.split_once(']').is_some_and(|(list, rest)| {
            let has_dot = list.contains('.') != list.starts_with(['!', '^']);
            dots > 0 && has_dot && matches_rest(rest, dots - 1)
        }),
        _ => false,
    }
}

const MOST_BRACE_WORDS: usize = 1000;

const UNSPLIT: &str = "without quotes, the shell splits the value at spaces and expands `*`";
pub(super) const NO_ANSI_C: &str = "sh has no `$'...'`";
const ERREXIT_STAYS_ON: &str = "sh keeps `set -e` on inside `$( )`; bash turns it off";
/// More `{` than this in one word count as a long list, whatever they stand for.
const MOST_BRACES: usize = 50;

impl Editor {
    pub(super) fn unsplit_word(&mut self, word: &Word) -> Res<()> {
        self.word(word, Use::Whole)
    }

    /// Whether the word is `$(seq 5)` or `$(pgrep x)`. They print a list, and quotes
    /// would make one word of it. shellcheck asks for no quotes there either.
    pub(super) fn prints_a_list(&self, word: &Word) -> bool {
        let [Part::CmdSubst { body, .. }] = word.parts.as_slice() else {
            return false;
        };
        let [Node {
            kind: Kind::Simple(simple),
            ..
        }] = body.as_slice()
        else {
            return false;
        };
        let name = simple.argv.first().and_then(Word::value);
        name.is_some_and(|name| {
            matches!(name.as_str(), "seq" | "pgrep") && !self.facts.functions.contains(&name)
        })
    }

    pub(super) fn argument(&mut self, word: &Word) -> Res<()> {
        match self.prints_a_list(word) {
            true => self.split_word(word),
            false => self.one_argument(word),
        }
    }

    /// An argument that quotes keep in one word
    pub(super) fn one_argument(&mut self, word: &Word) -> Res<()> {
        self.refuse_sets_in_names(word)?;
        self.home_in_argument(word);
        self.word(word, Use::Argument)?;
        self.dot_names(word);
        self.brace_list(word)
    }

    /// `.*` matches `.` and `..` in sh, as in bash before 5.2.
    fn dot_names(&mut self, word: &Word) {
        if self.facts.is_sh {
            return;
        }
        let pattern: String = word
            .parts
            .iter()
            .map(|part| match part {
                Part::Lit {
                    value, glob: true, ..
                } => value.as_str(),
                // A name with quoted text or a variable is not `.` or `..`
                _ => "\"",
            })
            .collect();
        let is_wildcard = |name: &&str| name.contains(['*', '?', '[']);
        let mut names = pattern.split('/').filter(is_wildcard);
        if names.any(|name| matches_dots(name, 1) || matches_dots(name, 2)) {
            let message = format!("`{}` also matches `.` and `..` in sh", word.text);
            self.warn_at(word.span, message);
        }
    }

    pub(super) fn loop_items(&mut self, items: &[Word]) -> Res<()> {
        items.iter().try_for_each(|item| self.split_word(item))
    }

    /// A word that the script splits on purpose. It gets no quotes.
    pub(super) fn split_word(&mut self, word: &Word) -> Res<()> {
        self.refuse_bare_arguments(word)?;
        self.refuse_sets_in_names(word)?;
        self.refuse_caret_in_values(&word.parts)?;
        self.word(word, Use::AsWritten)?;
        self.dot_names(word);
        self.brace_list(word)
    }

    /// A word that names a variable for `export`, `local` or `unset`. A value can hold
    /// a list of them, as in `export $(cat .env)`, which quotes would make one name.
    pub(super) fn names(&mut self, word: &Word) -> Res<()> {
        match gives_names(word) {
            true => self.split_word(word),
            false => self.argument(word),
        }
    }

    /// What bash and dash do not split alike, where the text has no quotes: empty
    /// arguments with an own `IFS`, and `"$@"$x` with nothing in `$x`.
    fn refuse_bare_arguments(&self, item: &Word) -> Res<()> {
        if self.facts.is_sh {
            return Ok(());
        }
        let is_list = |part: &Part| {
            let Part::Param { inner, .. } = part else {
                return false;
            };
            has_all_arguments(std::slice::from_ref(part)) || has_all_arguments(inner)
        };
        if self.facts.sets_ifs && item.parts.iter().any(is_list) {
            let what = "without quotes, in a script that sets `IFS`";
            return self.refuse_at(item.span, format!("`{}` {what}", item.text));
        }
        let is_quoted_list = |part: &Part| matches!(part, Part::Double { parts, .. } if parts.iter().any(is_all_arguments));
        let is_bare = |part: &Part| matches!(part, Part::Param { .. } | Part::CmdSubst { .. });
        if item.parts.iter().any(is_quoted_list) && item.parts.iter().any(is_bare) {
            return self.refuse_at(item.span, format!("{NO_WORD}, `{}`", item.text));
        }
        Ok(())
    }

    pub(super) fn pattern_word(&mut self, word: &Word) -> Res<()> {
        self.word_joining(word, Use::AsWritten, Joins::Word)?;
        self.refuse_values_in_patterns(&word.parts)?;
        self.refuse_caret_in_values(&word.parts)?;
        self.pattern_sets(&self.bare_word(word), word.span.start)
    }

    /// sh does not read `${x:=a}` in a pattern, and bash takes one argument for all
    /// in `"${x:-$@}"`.
    fn refuse_values_in_patterns(&self, parts: &[Part]) -> Res<()> {
        parts.iter().try_for_each(|part| match part {
            Part::Double { parts, .. } => self.refuse_values_in_patterns(parts),
            Part::Param { raw, inner, span } => {
                let operator = posix_operator(operation_of(raw)).unwrap_or_default();
                let assigns = operator.contains('=') && raw != HOST_NAME;
                if assigns || has_all_arguments(inner) {
                    return self.refuse_at(*span, format!("`{raw}` in a pattern"));
                }
                Ok(())
            }
            _ => Ok(()),
        })
    }

    fn word(&mut self, word: &Word, purpose: Use) -> Res<()> {
        let joins = match purpose {
            Use::Whole => Joins::Word,
            _ => Joins::No,
        };
        self.word_joining(word, purpose, joins)
    }

    fn word_joining(&mut self, word: &Word, purpose: Use, joins: Joins) -> Res<()> {
        let purpose = match self.as_written {
            true => Use::AsWritten,
            false => purpose,
        };
        self.special_tilde(word);
        self.joining(joins, |editor| {
            word.parts.iter().try_for_each(|p| editor.part(p, purpose))
        })
    }

    fn part(&mut self, part: &Part, purpose: Use) -> Res<()> {
        match part {
            Part::Lit { .. } | Part::Single { .. } => Ok(()),
            Part::Double { parts, span } => {
                self.refuse_a_vanishing_word(parts, *span)?;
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

    /// Without arguments, and if `$x` is empty, bash leaves out the word `"$x$@"`. sh
    /// has an empty word there. `"$@"` alone is no word in both.
    fn refuse_a_vanishing_word(&self, parts: &[Part], span: Span) -> Res<()> {
        let is_text = |part: &Part| matches!(part, Part::Lit { value, .. } if !value.is_empty());
        let only_values = parts.len() > 1 && !parts.iter().any(is_text);
        let is_own_word = self.joins == Joins::No && !self.facts.is_sh;
        if is_own_word && only_values && parts.iter().any(is_all_arguments) {
            return self.refuse_at(span, format!("{NO_WORD}, `{}`", self.source(span)));
        }
        Ok(())
    }

    /// A part inside double quotes or a here-document.
    pub(super) fn part_in_quotes(&mut self, part: &Part) -> Res<()> {
        match part {
            Part::Param { raw, inner, span } => {
                let param = self.param(raw, inner, *span, Quoting::InQuotes)?;
                self.replace_if_changed(*span, param);
                Ok(())
            }
            Part::CmdSubst { .. } => self.substitution(part, self.joins != Joins::HereDocument),
            _ => self.part(part, Use::Whole),
        }
    }

    fn bare_param(&mut self, raw: &str, inner: &[Part], span: Span, purpose: Use) -> Res<()> {
        if !raw.starts_with('$') {
            return self.refuse_at(span, format!("the array `{raw}`"));
        }
        let argument = purpose == Use::Argument;
        let several = argument && self.param_keeps_words(raw, inner, span);
        if several || purpose == Use::AsWritten {
            return self.unquoted_param(raw, inner, span, argument);
        }
        let param = self.param(raw, inner, span, Quoting::GetsQuotes)?;
        let needs_quotes = param.needs_quotes;
        self.replace_if_changed(span, param);
        match raw {
            "$@" | "$*" | "${@}" | "${*}" => {
                self.all_arguments(raw, span, argument);
                Ok(())
            }
            _ if needs_quotes => self.quote(span, purpose),
            _ => Ok(()),
        }
    }

    fn unquoted_param(&mut self, raw: &str, inner: &[Part], span: Span, argument: bool) -> Res<()> {
        let param = self.param(raw, inner, span, Quoting::Unquoted)?;
        self.replace_if_changed(span, param);
        if argument && raw.contains([' ', '\t']) {
            self.warn_at(
                span,
                format!("`{raw}` is left unquoted: it can give several words"),
            );
        }
        Ok(())
    }

    /// A bare `$@` or `$*`.
    fn all_arguments(&mut self, raw: &str, span: Span, argument: bool) {
        let all = if argument { "\"$@\"" } else { "\"$*\"" };
        if argument {
            self.warn_at(
                span,
                format!("`{raw}` is now {all}: each argument stays one word"),
            );
        }
        self.replace(span, all, UNSPLIT);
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

    pub(super) fn replace_if_changed(&mut self, span: Span, param: Param) {
        if self.render(span) != param.text {
            self.replace(span, param.text, param.why);
        }
    }

    /// `$"..."` asks for a translation; sh prints the text as it is.
    fn without_locale_mark(&mut self, span: Span) {
        if self.src.get(span.start) == Some(&'$') {
            self.warn_of_bash_syntax(span, "`$\"...\"`");
            let text = self.render(span);
            self.replace(span, text[1..].to_string(), "sh has no `$\"...\"`");
        }
    }

    pub(super) fn ansi_c(&mut self, raw: &str, span: Span) -> Res<String> {
        self.warn_of_bash_syntax(span, "`$'...'`");
        let inner = raw.strip_prefix("$'").and_then(|r| r.strip_suffix('\''));
        match inner.and_then(text::decode_ansi_c) {
            Some(value) => Ok(value),
            None => self.refuse_at(span, format!("the string {raw}")),
        }
    }

    // ---- command substitution --------------------------------------------

    /// `quoted`: whether double quotes are around it.
    pub(super) fn substitution(&mut self, part: &Part, quoted: bool) -> Res<()> {
        let Part::CmdSubst {
            raw,
            backtick,
            command,
            body,
            span,
        } = part
        else {
            return Ok(());
        };
        // bash turns `set -e` off in here
        let is_cut = self.facts.errexit_cuts(body) && !raw.starts_with("$(set +e");
        if is_cut {
            self.status_after_set(body, *span)?;
        }
        if *backtick {
            return self.backquoted(command, body, is_cut, *span);
        }
        self.in_subshell(|e| e.quoting(quoted, |e| e.nodes(body, super::Place::List)))?;
        self.file_contents(body);
        if is_cut {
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

    /// Backquotes become `$(...)`.
    fn backquoted(&mut self, command: &str, body: &[Node], is_cut: bool, span: Span) -> Res<()> {
        let outer = std::mem::replace(&mut self.place, span.start);
        let mut code = self.in_subshell(|e| e.nested(command, span.start))?;
        self.place = outer;
        if is_file_contents(body) {
            code = format!("cat {}", code.trim_start());
        }
        if self.as_written && code == command && !is_cut {
            return Ok(());
        }
        let last = code.lines().last().unwrap_or_default();
        let before = if is_cut {
            "set +e; "
        } else if code.starts_with('(') {
            " "
        } else {
            ""
        };
        // The end word of a here-document stands alone on its line (#1411).
        let may_end_a_text = code.contains("<<") && code.contains('\n') && !code.ends_with('\n');
        let after = if may_end_a_text || last.contains('#') || last.ends_with('\\') {
            "\n"
        } else {
            ""
        };
        if is_cut {
            self.reasons.push((span.start, ERREXIT_STAYS_ON));
        }
        self.replace(
            span,
            format!("$({before}{code}{after})"),
            "`$( )` does the same as backticks and is easier to read",
        );
        Ok(())
    }

    /// `$(<file)` is `$(cat <file)`.
    fn file_contents(&mut self, body: &[Node]) {
        if is_file_contents(body) {
            let text = format!("cat {}", self.render(body[0].span));
            self.replace(body[0].span, text, "sh has no `$(<file)`");
        }
    }

    // ---- `~` ---------------------------------------------------------------

    /// `~+` and `~-`
    fn special_tilde(&mut self, word: &Word) {
        let Some(Part::Lit { span, .. }) = word.parts.first() else {
            return;
        };
        let source = self.source(*span);
        for (tilde, variable) in [("~+", "\"$PWD\""), ("~-", "\"${OLDPWD-~-}\"")] {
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

    /// bash writes out the list in `export x={a,b}` too, so only `b` stays in `x`.
    pub(super) fn refuse_brace_list(&mut self, word: &Word) -> Res<()> {
        let text = self.render(word.span);
        self.brace_list(word)?;
        if self.render(word.span) != text {
            return self.refuse_at(
                word.span,
                format!("the list `{}` in a declaration", word.text),
            );
        }
        Ok(())
    }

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
                Part::Lit { .. } => push_atoms(&mut atoms, &text.replace("\\\n", "")),
                Part::Param { raw, .. } if !raw.starts_with("${") => {
                    atoms.push(Atom::Bare(raw.clone(), text));
                }
                _ => atoms.push(Atom::Fixed(text)),
            }
        }
        let few = atoms.iter().filter(|atom| atom.is('{')).count() <= MOST_BRACES;
        let words = few.then(|| expand(&atoms, MOST_BRACE_WORDS)).flatten();
        let Some(words) = words else {
            return self.refuse_at(word.span, format!("the long list `{}`", word.text));
        };
        if words.len() == 1 {
            return Ok(());
        }
        self.warn_of_bash_syntax(word.span, &format!("`{}`", word.text));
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

/// `<file` alone: in a substitution, bash gives the text of the file.
fn is_file_contents(body: &[Node]) -> bool {
    let [Node {
        kind: Kind::Simple(simple),
        ..
    }] = body
    else {
        return false;
    };
    let only_reads = matches!(&simple.redirects[..], [r] if r.op == "<");
    only_reads && simple.argv.is_empty() && simple.assignments.is_empty()
}
