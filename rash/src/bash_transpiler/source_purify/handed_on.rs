//! Commands that the script does not spell out: `$SUDO rm x`, `run echo -e x` with
//! `run() { "$@"; }`, and code in a string, as in `trap "rm $tmp" EXIT`.

use super::commands::static_text;
use super::declarations::is_named_by_value;
use super::params::has_all_arguments;
use super::wrappers::{Call, Wrapped};
use super::{text, Editor, Place, Res, SourceError};
use crate::bash_parser::shell_ast::*;
use std::rc::Rc;

/// A value in the text of code that is only read
const VALUE: char = '\u{1}';

/// How many functions deep a command is followed
const DEEPEST: usize = 20;

/// How many commands in functions are looked at for one call
const MOST_LOOKS: usize = 200;

/// The command that `command` or `command --` runs
pub(super) fn after_command(mut argv: &[Word]) -> &[Word] {
    while let Some((_, rest)) = argv
        .split_first()
        .filter(|(first, _)| first.text == "command")
    {
        let is_marked = rest.first().is_some_and(|w| w.text == "--");
        argv = &rest[usize::from(is_marked)..];
    }
    argv
}

/// Whether the word is one value without quotes, such as `$cmd` or `$(cmd)`, but not
/// `$dir/cmd`.
fn is_one_value(word: &Word) -> bool {
    matches!(
        word.parts.as_slice(),
        [Part::Param { .. } | Part::CmdSubst { .. }]
    )
}

/// Where the names of variables begin that a value can hold several of.
fn first_name(argv: &[Word]) -> usize {
    let text = |index: usize| argv.get(index).map_or("", |w| w.text.as_str());
    match (text(0), text(1)) {
        ("unset", _) => 1,
        ("command", "export" | "readonly" | "unset") => 2,
        _ => usize::MAX,
    }
}

/// The text of the code that a string holds, with `VALUE` for each value
fn text_in(parts: &[Part]) -> String {
    let text = |part: &Part| match part {
        Part::Lit { value, .. } | Part::Single { value, .. } => value.clone(),
        Part::Double { parts, .. } => text_in(parts),
        _ => VALUE.to_string(),
    };
    parts.iter().map(text).collect()
}

/// What a value between `before` and `after` looks like to a parser: a part of a name
/// in `"${a_$n}"`, a number in `"{1..$n}"`, or another value.
fn stand_in(before: &str, after: &str) -> &'static str {
    let is_name = |c: char| c == '_' || c.is_ascii_alphanumeric();
    let in_name = before.ends_with(is_name) || after.starts_with(is_name);
    let is_part = before.ends_with(['$', '{']) || after.starts_with('(');
    if after.starts_with("..") {
        "1"
    } else if before.ends_with("..") {
        "9"
    } else if in_name || is_part || after.starts_with("+=") || before.ends_with("for ") {
        "a_value"
    } else {
        "$a_value"
    }
}

/// The values in a string of code, as they are written
fn values_in<'w>(parts: &'w [Part]) -> Vec<&'w str> {
    let values = |part: &'w Part| match part {
        Part::Double { parts, .. } => values_in(parts),
        Part::Param { raw, .. } | Part::CmdSubst { raw, .. } | Part::Arith { raw, .. } => {
            vec![raw.as_str()]
        }
        _ => Vec::new(),
    };
    parts.iter().flat_map(values).collect()
}

/// The code in `text`, with something for each value
fn code_in(text: &str) -> String {
    let mut pieces = text.split(VALUE);
    let mut code = pieces.next().unwrap_or_default().to_string();
    for piece in pieces {
        code.push_str(stand_in(&code, piece));
        code.push_str(piece);
    }
    code
}

/// The words around all of `words`
fn span_of(words: &[Word]) -> Span {
    Span {
        start: words.first().map_or(0, |w| w.span.start),
        end: words.last().map_or(0, |w| w.span.end),
    }
}

/// The first line of `words`, for a message
fn shown(words: &[Word]) -> String {
    let texts: Vec<&str> = words.iter().map(|w| w.text.as_str()).collect();
    let line = texts.join(" ");
    line.lines().next().unwrap_or_default().to_string()
}

/// The word `text`, in the place of `runner`
pub(super) fn plain_word(text: &str, runner: &Word) -> Word {
    let part = Part::Lit {
        value: text.to_string(),
        glob: false,
        span: runner.span,
    };
    Word {
        text: text.to_string(),
        parts: vec![part],
        ..runner.clone()
    }
}

impl Editor {
    /// The words of a command. The one that names the command keeps its form if it is
    /// one value: quotes would make a command without a name of an empty `$SUDO`, and
    /// `$CMD` can hold a command with its first arguments.
    pub(super) fn words_of(&mut self, argv: &[Word]) -> Res<()> {
        let is_runner = |w: &&Word| matches!(w.text.as_str(), "command" | "exec");
        let command = argv.iter().take_while(is_runner).count();
        let names = first_name(argv);
        for (index, word) in argv.iter().enumerate() {
            if index == command && self.keeps_its_form(word) {
                self.split_word(word)?;
            } else if index >= names {
                self.names(word)?;
            } else {
                self.argument(word)?;
            }
        }
        Ok(())
    }

    /// With an own `IFS`, the shells do not split `$@` alike.
    fn keeps_its_form(&self, word: &Word) -> bool {
        is_one_value(word) && !(self.facts.sets_ifs && has_all_arguments(&word.parts))
    }

    /// The command that a value or a function runs: `$SUDO echo -e x`, `run echo -e x`,
    /// and `$E x` after `E="echo -e"`.
    pub(super) fn handed_on(&mut self, argv: &[Word], span: Span) -> Res<()> {
        let argv = after_command(argv);
        let Some((runner, rest)) = argv.split_first().filter(|_| !self.facts.is_sh) else {
            return Ok(());
        };
        let facts = Rc::clone(&self.facts);
        if let Some(name) = runner.value() {
            let mut commands = facts.wrappers.of_call(&name);
            return commands.try_for_each(|one| self.wrapped(runner, one, rest, runner, span));
        }
        let values = facts.values.of(&runner.parts);
        if self.calls.0 == 0 {
            self.without_a_name(runner, rest, &values, span);
        }
        self.without_a_known_name(runner, rest, &values, span);
        for value in values {
            let is_split = !matches!(runner.parts.as_slice(), [Part::Double { .. }]);
            let words: Vec<&str> = match is_split {
                true => value.split_whitespace().collect(),
                false => vec![&value],
            };
            let words = words.into_iter().map(|text| plain_word(text, runner));
            let argv: Vec<Word> = words.chain(rest.iter().cloned()).collect();
            self.as_it_is(runner, &argv, span)?;
        }
        Ok(())
    }

    /// `set -- echo -e x` gives a command that a later `"$@"` runs.
    pub(super) fn arguments_set(&mut self, argv: &[Word], span: Span) -> Res<()> {
        let Some(at) = argv.iter().position(|w| w.text == "--") else {
            return Ok(());
        };
        let (facts, function) = (Rc::clone(&self.facts), self.function.clone());
        let mut commands = facts.wrappers.of_set(&function);
        commands.try_for_each(|one| self.wrapped(one.name(), one, &argv[at + 1..], &argv[0], span))
    }

    /// The command that a function makes of its `arguments`, in the call at `place`
    fn wrapped(
        &mut self,
        runner: &Word,
        wrapped: &Wrapped,
        arguments: &[Word],
        place: &Word,
        span: Span,
    ) -> Res<()> {
        let (depth, looks) = self.calls;
        if depth == 0 {
            self.calls.1 = 0;
        } else if depth > DEEPEST || looks > MOST_LOOKS {
            let what = format!(
                "`{}` calls too many functions to check what they run",
                runner.text
            );
            self.warn_at(span, what);
            return Ok(());
        }
        self.calls.0 += 1;
        self.calls.1 += 1;
        let call = |skipped| Call {
            arguments,
            skipped,
            span: place.span,
        };
        let done = match wrapped.floats() {
            false => self.as_it_is(runner, &wrapped.words(&call(0)), span),
            true => {
                let mut ways = (0..=arguments.len()).map(|skipped| wrapped.words(&call(skipped)));
                if let Some(argv) = ways.find(|argv| self.differs(argv, span)) {
                    let (runner, argv) = (&runner.text, shown(&argv));
                    let what =
                        format!("if `{runner}` runs `{argv}`, sh does not do it as bash does");
                    self.warn_at(span, what);
                }
                Ok(())
            }
        };
        self.calls.0 -= 1;
        done
    }

    /// Without a value, `$SUDO` leaves the words after it as the command.
    fn without_a_name(&mut self, runner: &Word, rest: &[Word], values: &[String], span: Span) {
        let can_be_empty = values.is_empty() || values.iter().any(|v| v.trim().is_empty());
        // `$TOOL .` is about a folder
        let is_folder = matches!(rest, [word] if word.text == ".");
        if can_be_empty && is_one_value(runner) && !is_folder && self.differs(rest, span) {
            let (runner, rest) = (&runner.text, shown(rest));
            let what = format!("with an empty `{runner}`, sh does not run `{rest}` as bash does");
            self.warn_at(span, what);
        }
    }

    /// Nothing in the script shows what `$cmd` runs, but sh has no `echo -e` and no
    /// `test a == b`.
    fn without_a_known_name(
        &mut self,
        runner: &Word,
        rest: &[Word],
        values: &[String],
        span: Span,
    ) {
        if !values.is_empty() || static_text(&runner.parts).contains('/') {
            return;
        }
        let first = rest.first().and_then(Word::value).unwrap_or_default();
        let runner = &runner.text;
        if text::is_echo_option(&first) && first != "-n" {
            self.warn_at(
                span,
                format!("if `{runner}` is `echo`, sh prints the `{first}`"),
            );
        } else if rest.iter().any(|w| w.text == "==") {
            self.warn_at(
                span,
                format!("if `{runner}` is `test`, sh does not know `==`"),
            );
        }
    }

    /// Whether sh needs another form of a command that the script may run.
    fn differs(&mut self, argv: &[Word], span: Span) -> bool {
        let known = self.warnings.len();
        let differs = argv
            .first()
            .is_some_and(|first| self.as_it_is(first, argv, span).is_err());
        self.warnings.truncate(known);
        differs
    }

    /// `runner` runs `argv` as it is written, so it is refused if sh needs another
    /// form of it.
    fn as_it_is(&mut self, runner: &Word, argv: &[Word], span: Span) -> Res<()> {
        let Some(first) = argv.first() else {
            return Ok(());
        };
        let name = first.value().unwrap_or_default();
        if name.is_empty() || self.facts.functions.contains(&name) {
            return self.handed_on(argv, span);
        }
        let by_value = argv.iter().any(is_named_by_value);
        match name.as_str() {
            "shift" | "." => self.warn_of_end(&name, span),
            "export" | "readonly" | "unset" if by_value => self.warn_of_end(&name, span),
            _ => {}
        }
        let edits = std::mem::take(&mut self.edits);
        let around = std::mem::replace(&mut self.as_written, true);
        let checked = self.builtin(&name, argv, span);
        self.as_written = around;
        let needed = std::mem::replace(&mut self.edits, edits);
        checked?;
        if !needed.is_empty() || matches!(name.as_str(), "declare" | "typeset" | "local") {
            let what = format!("`{}` behind `{}`", shown(argv), runner.text);
            return self.refuse_at(span, what);
        }
        Ok(())
    }

    /// The code in the words of an `eval`, or in the action of a `trap`.
    pub(super) fn code_in_words(&mut self, name: &str, words: &[Word]) -> Res<()> {
        let span = span_of(words);
        let values: Option<Vec<String>> = words.iter().map(Word::value).collect();
        if let Some(values) = values {
            let code = values.join(" ");
            let purified = self.nested(&code, span.start)?;
            if purified != code {
                let why = "the script inside this text is purified too";
                self.replace(span, text::single_quoted(&purified), why);
            }
            return Ok(());
        }
        match self.facts.is_sh {
            true => Ok(()),
            false => self.code_with_values(name, words, span),
        }
    }

    /// Code with a value in it, as in `trap "rm $tmp" EXIT`. It is only read.
    fn code_with_values(&mut self, name: &str, words: &[Word], span: Span) -> Res<()> {
        let values: Vec<&str> = words.iter().flat_map(|w| values_in(&w.parts)).collect();
        let value = match values.as_slice() {
            [value] => value,
            _ => "...",
        };
        let own_words = |text: &str| text.replace("$a_value", value).replace("a_value", value);
        let code: Vec<String> = words.iter().map(|w| text_in(&w.parts)).collect();
        let around = std::mem::replace(&mut self.as_written, true);
        let inner = self.inner(&code_in(&code.join(" ")), self.line_at(span.start));
        self.as_written = around;
        let inner = inner.map_err(|error| match error {
            SourceError::Unsupported { line, what } => SourceError::Unsupported {
                line,
                what: own_words(&what),
            },
            other => other,
        })?;
        let shown = shown(words);
        if !inner.edits.is_empty() {
            let what = format!("code for `{name}` with a value in it: {shown}");
            return self.refuse_at(span, what);
        }
        for mut warning in inner.warnings {
            warning.message = own_words(&warning.message);
            self.warnings.push(warning);
        }
        if inner.runs_a_value {
            let what = format!("`{name}` runs the code in {shown}, which purify cannot see: it has to be code for sh");
            self.warn_at(span, what);
        }
        Ok(())
    }

    /// Notes a command that a value names, in code that is only read.
    pub(super) fn note_value(&mut self, command: &Word) {
        let is_value = command.value().is_none() && !command.template().contains('=');
        self.runs_a_value |= self.as_written && is_value;
    }

    /// Reads the code in a string, with what is known here.
    pub(super) fn inner(&mut self, code: &str, line: usize) -> Res<Self> {
        let (program, bash_only) = super::parse_at(code, line, self.facts.is_sh)?;
        if let Some(line) = self.facts.pipefail_reaches(&program, line) {
            return self.refuse_pipefail(line, line);
        }
        let facts = Rc::new(self.facts.and(&program, line));
        let mut inner = Self::over(code, line, facts, self.in_function);
        inner.inside_pipelines.clone_from(&self.inside_pipelines);
        inner.in_quoted_substitution = self.in_quoted_substitution;
        inner.is_subshell = self.is_subshell;
        inner.as_written = self.as_written;
        let is_looked_at = self.looked_at.contains(self.place);
        let readers = &self.facts.status_readers;
        inner.looked_at = self.looked_at.and(&program, is_looked_at, readers);
        inner.function.clone_from(&self.function);
        inner.readonly.clone_from(&self.readonly);
        inner.certain = self.certain.called();
        inner.refuse_noted(&bash_only)?;
        inner.nodes(&program, Place::List)?;
        Ok(inner)
    }
}
