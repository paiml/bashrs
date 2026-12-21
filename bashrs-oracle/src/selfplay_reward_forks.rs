//! Static fork count of a shell script text (GH-1269, `selfplay-reward-v1` `measured_win`).
//!
//! The count is a pure function of the text: nothing is run, no clock is read, and the result
//! is the same on every machine. The script is read with a recursive-descent reader of the
//! POSIX (dash) command grammar; a text that does not parse has no count.
//!
//! `forks(s)` is the sum of five terms:
//! 1. one for each simple command whose name is not in [`BUILTINS`] (an expansion as the name
//!    counts one; a call to a function of the script counts one; a command with no name counts none;
//!    `command` counts by what it runs: none for `command`, `command -v x`, `command -V x` and
//!    `command BUILTIN`, one for `command EXTERNAL`, as measured with dash);
//! 2. one for each command substitution, `$( )` or backquotes, besides the commands inside it;
//! 3. one for each subshell `( )`, besides the commands inside it;
//! 4. in a pipeline of two or more stages, one for each stage that is a simple command named in
//!    [`BUILTINS`] and one for each stage that is a compound command other than a subshell;
//! 5. one for each list ended by `&`, besides the commands inside it.
//!
//! `eval`, `exec`, `.`, `trap`, the wrappers of [`OPAQUE_NAMES`] and any command whose name holds a
//! `/` (a program or file run by path) start commands this count does not see; [`opaque_commands`]
//! lists them so the reward can refuse a win that hides work behind them.

/// The closed list of 38 names that dash runs inside the shell process, so a simple command named
/// by one of them is not a fork by itself.
pub const BUILTINS: [&str; 38] = [
    ":", ".", "[", "test", "echo", "printf", "true", "false", "cd", "pwd", "read", "export",
    "readonly", "unset", "set", "shift", "exit", "return", "break", "continue", "eval", "exec",
    "trap", "wait", "kill", "command", "type", "local", "alias", "unalias", "getopts", "umask",
    "times", "ulimit", "hash", "jobs", "fg", "bg",
];

/// Words that close a compound list when they stand where a command could start.
const CLOSERS: [&str; 8] = ["then", "else", "elif", "fi", "do", "done", "esac", "}"];

/// Deepest nesting of lists, subshells and substitutions read; a deeper text has no count.
const MAX_DEPTH: usize = 100;

/// Count the forks of `script` by the static definition, or `None` when it does not parse.
#[must_use]
pub fn static_forks(script: &str) -> Option<u64> {
    parse(script).map(|parser| parser.forks)
}

fn parse(script: &str) -> Option<Parser> {
    let mut parser = Parser::new(script.chars().collect(), 0);
    match parser.list(true) {
        Ok(Closer::Eof) => Some(parser),
        _ => None,
    }
}

/// Command names that start other commands the static count cannot see: the shell's own
/// `eval`, `exec`, `.`, `source`, `trap` and `builtin`, other shells, and wrappers that run the
/// command they are given. The list is closed; a wrapper outside it is not read as opaque.
pub const OPAQUE_NAMES: [&str; 34] = [
    "eval", "exec", ".", "source", "trap", "builtin", "sh", "bash", "dash", "ash", "zsh", "ksh",
    "busybox", "env", "xargs", "nohup", "nice", "timeout", "time", "setsid", "sudo", "doas", "su",
    "chroot", "flock", "ssh", "stdbuf", "ionice", "chrt", "taskset", "unshare", "nsenter",
    "parallel", "watch",
];

/// Whether a command name, as the value of its word (quotes and escapes already removed), is
/// opaque: a name in [`OPAQUE_NAMES`], or any name with a `/`, which runs a program or file by path
/// whose commands the count cannot see (#1313: `/bin/sh -c`, `/usr/bin/env`, `./x`). A name
/// from an expansion has no value and is read as opaque by the callers.
fn is_opaque_name(name: &str) -> bool {
    name.contains('/') || OPAQUE_NAMES.contains(&name)
}

/// Whether a command name is opaque: [`is_opaque_name`] of its value, or an unquoted glob character in
/// the word (#1313: `s?` and `[s]h` expand to `sh`, `/bin/s*` to a shell, and the count sees one
/// unknown name). A quoted or escaped glob character is a plain character of the name, and the
/// builtin `[` (the test command) is a name, not a pattern.
fn is_opaque_word(word: &Word, name: &str) -> bool {
    is_opaque_name(name) || (word.glob && name != "[")
}

/// One opaque command of a script: a simple command that starts other commands the static count
/// cannot see (see `opaque_win` in `selfplay-reward-v1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpaqueCommand {
    /// The source text of the command, from its name to its last word or redirection.
    pub text: String,
    /// Whether the text holds no `$` and no backquote, so it fixes what the command runs.
    pub literal: bool,
}

/// The opaque commands of `script` in the order they are read, or `None` when it has no count.
/// A command is opaque when its name is in [`OPAQUE_NAMES`] or holds a `/` or an unquoted glob
/// character (after `command`, its options and a further `command`) or is an expansion.
#[must_use]
pub fn opaque_commands(script: &str) -> Option<Vec<OpaqueCommand>> {
    parse(script).map(|parser| parser.opaque)
}

/// Whether `command OPERANDS` runs an opaque command; `command -v` and `-V` only look a name up.
/// An expansion is opaque, since its value is unknown. A run of `command` words is read in one
/// loop, never one call per word (#1304): the stack use does not grow with the script.
fn command_runs_opaque(operands: &[Word]) -> bool {
    let mut rest = operands;
    // After `--` the next word is the name, even when it starts with `-`.
    let mut options_done = false;
    while let Some((first, tail)) = rest.split_first() {
        let Some(text) = first.literal.as_deref() else {
            return true;
        };
        rest = tail;
        let kind = if options_done {
            CommandWord::Name
        } else {
            command_word(text)
        };
        match kind {
            CommandWord::EndOfOptions => options_done = true,
            CommandWord::Option => {}
            CommandWord::Lookup => return false,
            CommandWord::Name if text == "command" => options_done = false,
            CommandWord::Name => return is_opaque_word(first, text),
        }
    }
    false
}

/// What one literal word after `command` is, before `--` has been read.
enum CommandWord {
    /// `--`: the next word is the name.
    EndOfOptions,
    /// `-v` or `-V` (alone or in a group): the command only looks a name up.
    Lookup,
    /// Any other option group, such as `-p`.
    Option,
    /// The name of the command to run.
    Name,
}

fn command_word(text: &str) -> CommandWord {
    if text == "--" {
        return CommandWord::EndOfOptions;
    }
    match text.strip_prefix('-').filter(|o| !o.is_empty()) {
        Some(options) if options.contains(['v', 'V']) => CommandWord::Lookup,
        Some(_) => CommandWord::Option,
        None => CommandWord::Name,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Unparsed;

type Res<T> = Result<T, Unparsed>;

/// What ended a compound list.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Closer {
    Eof,
    RParen,
    DoubleSemi,
    Word(&'static str),
}

/// What one command of a pipeline is, for term (4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    /// An assignment or a bare redirection.
    Nameless,
    /// A simple command named in [`BUILTINS`].
    Builtin,
    /// Any other simple command, counted already under term (1).
    External,
    /// `( list )`, counted already under term (3).
    Subshell,
    /// A brace group, loop, `if` or `case`.
    Compound,
    /// A function definition.
    Function,
}

struct Heredoc {
    delimiter: String,
    strip_tabs: bool,
    expands: bool,
}

/// One scanned word: its text when it holds no expansion, and whether it can start an assignment.
struct Word {
    literal: Option<String>,
    assignment: bool,
    quoted: bool,
    /// Whether an unquoted `*`, `?` or `[` stands in the word: the shell may expand it to a name.
    glob: bool,
}

struct Parser {
    src: Vec<char>,
    pos: usize,
    forks: u64,
    depth: usize,
    pending: Vec<Heredoc>,
    /// The opaque commands read so far, in order.
    opaque: Vec<OpaqueCommand>,
    /// Set when the body of a here-document does not parse; it makes the whole text unparsed.
    failed: bool,
}

fn is_delimiter(c: char) -> bool {
    matches!(
        c,
        ' ' | '\t' | '\n' | '|' | '&' | ';' | '<' | '>' | '(' | ')'
    )
}

fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn is_name(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && chars.all(is_name_char)
}

fn closer_word(word: &str) -> Option<&'static str> {
    CLOSERS.iter().copied().find(|c| *c == word)
}

/// Whether `command OPERANDS` starts no process. Dash (measured with strace): `command -v x` and
/// `command -V x` look a name up and start nothing; `command` with no operand starts nothing;
/// `command NAME` runs the builtin `NAME` inside the shell, skips functions, and forks for an
/// external name; `command command NAME` is `command NAME`. Options are the words made of `p`, `v`
/// and `V` after a `-`, up to `--`. An operand or option that is an expansion has an unknown value
/// and counts as an external name.
///
/// One loop over the operands and no recursion: a run of `command` words costs no stack (#1304).
fn runs_in_shell(operands: &[Word]) -> bool {
    // Whether the next word is still read as an option of the current `command`.
    let mut options = true;
    for word in operands {
        let Some(text) = word.literal.as_deref() else {
            return false;
        };
        match Operand::of(text, options) {
            Operand::EndOfOptions => options = false,
            Operand::Option => {}
            Operand::Lookup => return true,
            // `command command NAME` is `command NAME`: the next word starts over.
            Operand::Name if text == "command" => options = true,
            Operand::Name => return BUILTINS.contains(&text),
        }
    }
    true
}

/// What one literal operand of `command` is.
enum Operand {
    /// `--`: the words after it are not options.
    EndOfOptions,
    /// An option with `v` or `V`: the name is looked up and nothing starts.
    Lookup,
    /// Any other option word.
    Option,
    /// The name `command` would run.
    Name,
}

impl Operand {
    fn of(text: &str, options: bool) -> Self {
        if !options {
            return Self::Name;
        }
        if text == "--" {
            return Self::EndOfOptions;
        }
        match text.strip_prefix('-').filter(|o| !o.is_empty()) {
            Some(letters) if letters.contains(['v', 'V']) => Self::Lookup,
            Some(_) => Self::Option,
            None => Self::Name,
        }
    }
}

impl Parser {
    fn new(src: Vec<char>, depth: usize) -> Self {
        Self {
            src,
            pos: 0,
            forks: 0,
            depth,
            pending: Vec::new(),
            opaque: Vec::new(),
            failed: false,
        }
    }

    fn peek(&self) -> Option<char> {
        self.src.get(self.pos).copied()
    }

    fn peek_at(&self, ahead: usize) -> Option<char> {
        self.src.get(self.pos + ahead).copied()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek();
        if c.is_some() {
            self.pos += 1;
        }
        c
    }

    fn eat(&mut self, c: char) -> bool {
        let found = self.peek() == Some(c);
        if found {
            self.pos += 1;
        }
        found
    }

    fn enter(&mut self) -> Res<()> {
        if self.depth >= MAX_DEPTH {
            return Err(Unparsed);
        }
        self.depth += 1;
        Ok(())
    }

    fn leave(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }

    // ---- layout ------------------------------------------------------------------------------

    /// Blanks, line continuations and comments (a `#` seen here starts a token, so it is a comment).
    fn skip_blanks(&mut self) {
        loop {
            match self.peek() {
                Some(' ' | '\t') => self.pos += 1,
                Some('\\') if self.peek_at(1) == Some('\n') => self.pos += 2,
                Some('#') => {
                    while self.peek().is_some_and(|c| c != '\n') {
                        self.pos += 1;
                    }
                }
                _ => return,
            }
        }
    }

    /// Blanks and newlines; a newline also reads the bodies of the here-documents waiting for it.
    fn skip_separators(&mut self) {
        loop {
            self.skip_blanks();
            if self.peek() == Some('\n') {
                self.pos += 1;
                self.read_heredocs();
            } else {
                return;
            }
        }
    }

    /// The word at the cursor when it is written without quotes, escapes or expansions.
    fn plain_word_ahead(&self) -> Option<String> {
        let mut text = String::new();
        let mut at = self.pos;
        while let Some(&c) = self.src.get(at) {
            if is_delimiter(c) {
                break;
            }
            if matches!(c, '\'' | '"' | '\\' | '$' | '`') {
                return None;
            }
            text.push(c);
            at += 1;
        }
        (!text.is_empty()).then_some(text)
    }

    fn eat_plain(&mut self, want: &str) -> Res<()> {
        if self.plain_word_ahead().as_deref() == Some(want) {
            self.pos += want.chars().count();
            Ok(())
        } else {
            Err(Unparsed)
        }
    }

    // ---- lists -------------------------------------------------------------------------------

    /// What stands at the cursor after the separators, if it closes a list.
    fn closer_ahead(&self) -> Option<Closer> {
        match self.peek() {
            None => Some(Closer::Eof),
            Some(')') => Some(Closer::RParen),
            Some(';') if self.peek_at(1) == Some(';') => Some(Closer::DoubleSemi),
            _ => self
                .plain_word_ahead()
                .and_then(|w| closer_word(&w))
                .map(Closer::Word),
        }
    }

    /// A compound list; stops, without consuming it, at what closes it and returns that.
    fn list(&mut self, allow_empty: bool) -> Res<Closer> {
        self.enter()?;
        let result = self.list_body(allow_empty);
        self.leave();
        if self.failed {
            return Err(Unparsed);
        }
        result
    }

    fn list_body(&mut self, allow_empty: bool) -> Res<Closer> {
        let mut commands = 0_usize;
        loop {
            self.skip_separators();
            if let Some(closer) = self.closer_ahead() {
                return if commands == 0 && !allow_empty {
                    Err(Unparsed)
                } else {
                    Ok(closer)
                };
            }
            self.and_or()?;
            commands += 1;
            self.skip_blanks();
            match self.peek() {
                Some('&') => {
                    self.pos += 1;
                    self.forks += 1;
                }
                Some(';') if self.peek_at(1) != Some(';') => self.pos += 1,
                Some('\n' | ';' | ')') | None => {}
                Some(_) => return Err(Unparsed),
            }
        }
    }

    fn and_or(&mut self) -> Res<()> {
        self.pipeline()?;
        loop {
            self.skip_blanks();
            let both = matches!(
                (self.peek(), self.peek_at(1)),
                (Some('&'), Some('&')) | (Some('|'), Some('|'))
            );
            if !both {
                return Ok(());
            }
            self.pos += 2;
            self.skip_separators();
            self.pipeline()?;
        }
    }

    fn pipeline(&mut self) -> Res<()> {
        if self.plain_word_ahead().as_deref() == Some("!") {
            self.pos += 1;
            self.skip_blanks();
        }
        let mut stages = vec![self.command()?];
        loop {
            self.skip_blanks();
            if self.peek() == Some('|') && self.peek_at(1) != Some('|') {
                self.pos += 1;
                self.skip_separators();
                stages.push(self.command()?);
            } else {
                break;
            }
        }
        if stages.len() >= 2 {
            let counted = stages
                .iter()
                .filter(|s| matches!(s, Stage::Builtin | Stage::Compound))
                .count();
            self.forks += u64::try_from(counted).unwrap_or(u64::MAX);
        }
        Ok(())
    }

    // ---- commands ----------------------------------------------------------------------------

    fn command(&mut self) -> Res<Stage> {
        self.skip_blanks();
        if self.peek() == Some('(') {
            return self.subshell();
        }
        let Some(word) = self.plain_word_ahead() else {
            return self.simple();
        };
        match word.as_str() {
            "{" => self.brace_group(),
            "if" => self.if_clause(),
            "while" | "until" => self.while_clause(&word),
            "for" => self.for_clause(),
            "case" => self.case_clause(),
            w if closer_word(w).is_some() => Err(Unparsed),
            _ => self.simple(),
        }
    }

    fn subshell(&mut self) -> Res<Stage> {
        self.pos += 1;
        self.forks += 1;
        self.expect_closer(Closer::RParen)?;
        self.pos += 1;
        self.redirections()?;
        Ok(Stage::Subshell)
    }

    /// A non-empty list that must end at `want`; the closer is left for the caller to consume.
    fn expect_closer(&mut self, want: Closer) -> Res<()> {
        if self.list(false)? == want {
            Ok(())
        } else {
            Err(Unparsed)
        }
    }

    fn expect_word_closer(&mut self, want: &'static str) -> Res<()> {
        self.expect_closer(Closer::Word(want))?;
        self.pos += want.chars().count();
        Ok(())
    }

    fn brace_group(&mut self) -> Res<Stage> {
        self.pos += 1;
        self.expect_word_closer("}")?;
        self.redirections()?;
        Ok(Stage::Compound)
    }

    fn if_clause(&mut self) -> Res<Stage> {
        self.pos += 2;
        self.expect_word_closer("then")?;
        loop {
            match self.list(false)? {
                Closer::Word("elif") => {
                    self.pos += 4;
                    self.expect_word_closer("then")?;
                }
                Closer::Word("else") => {
                    self.pos += 4;
                    self.expect_word_closer("fi")?;
                    break;
                }
                Closer::Word("fi") => {
                    self.pos += 2;
                    break;
                }
                _ => return Err(Unparsed),
            }
        }
        self.redirections()?;
        Ok(Stage::Compound)
    }

    fn while_clause(&mut self, keyword: &str) -> Res<Stage> {
        self.pos += keyword.chars().count();
        self.expect_word_closer("do")?;
        self.expect_word_closer("done")?;
        self.redirections()?;
        Ok(Stage::Compound)
    }

    fn for_clause(&mut self) -> Res<Stage> {
        self.pos += 3;
        self.skip_blanks();
        let name = self.plain_word_ahead().ok_or(Unparsed)?;
        if !is_name(&name) {
            return Err(Unparsed);
        }
        self.pos += name.chars().count();
        self.skip_separators();
        if self.plain_word_ahead().as_deref() == Some("in") {
            self.pos += 2;
            self.for_words()?;
        }
        self.skip_blanks();
        self.eat(';');
        self.skip_separators();
        self.eat_plain("do")?;
        self.expect_word_closer("done")?;
        self.redirections()?;
        Ok(Stage::Compound)
    }

    /// The words after `in`, up to the `;` or newline that ends them.
    fn for_words(&mut self) -> Res<()> {
        loop {
            self.skip_blanks();
            match self.peek() {
                Some(';' | '\n') => return Ok(()),
                None => return Err(Unparsed),
                Some(_) => {
                    self.word()?;
                }
            }
        }
    }

    fn case_clause(&mut self) -> Res<Stage> {
        self.pos += 4;
        self.skip_blanks();
        self.word()?;
        self.skip_separators();
        self.eat_plain("in")?;
        loop {
            self.skip_separators();
            if self.plain_word_ahead().as_deref() == Some("esac") {
                self.pos += 4;
                break;
            }
            self.case_item()?;
        }
        self.redirections()?;
        Ok(Stage::Compound)
    }

    fn case_item(&mut self) -> Res<()> {
        self.eat('(');
        loop {
            self.skip_blanks();
            self.word()?;
            self.skip_blanks();
            if !self.eat('|') {
                break;
            }
        }
        if !self.eat(')') {
            return Err(Unparsed);
        }
        match self.list(true)? {
            Closer::DoubleSemi => {
                self.pos += 2;
                Ok(())
            }
            Closer::Word("esac") => Ok(()),
            _ => Err(Unparsed),
        }
    }

    fn simple(&mut self) -> Res<Stage> {
        let mut name: Option<Word> = None;
        let mut operands: Vec<Word> = Vec::new();
        let mut items = 0_usize;
        let (mut name_start, mut last_end) = (self.pos, self.pos);
        loop {
            self.skip_blanks();
            if self.redirection()? {
                items += 1;
                last_end = self.pos;
                continue;
            }
            match self.peek() {
                None | Some('\n' | ';' | '&' | '|' | ')') => break,
                Some('(') => return self.function_definition(name, items),
                Some(_) => {}
            }
            let start = self.pos;
            let word = self.word()?;
            items += 1;
            last_end = self.pos;
            if name.is_none() && !word.assignment {
                name = Some(word);
                name_start = start;
            } else if name.is_some() {
                operands.push(word);
            }
        }
        if items == 0 {
            return Err(Unparsed);
        }
        self.note_opaque(name.as_ref(), &operands, name_start..last_end);
        Ok(self.classify(name, &operands))
    }

    /// Record the simple command read from `range` when it is opaque.
    fn note_opaque(
        &mut self,
        name: Option<&Word>,
        operands: &[Word],
        range: std::ops::Range<usize>,
    ) {
        let Some(name) = name else { return };
        let opaque = match name.literal.as_deref() {
            None => true,
            Some("command") => command_runs_opaque(operands),
            Some(l) => is_opaque_word(name, l),
        };
        if opaque {
            let text: String = self.src[range].iter().collect();
            let literal = !text.contains(['$', '`']);
            self.opaque.push(OpaqueCommand { text, literal });
        }
    }

    fn classify(&mut self, name: Option<Word>, operands: &[Word]) -> Stage {
        let Some(name) = name else {
            return Stage::Nameless;
        };
        let builtin = match name.literal.as_deref() {
            Some("command") => runs_in_shell(operands),
            Some(l) => BUILTINS.contains(&l),
            None => false,
        };
        if builtin {
            Stage::Builtin
        } else {
            self.forks += 1;
            Stage::External
        }
    }

    /// `name ( ) compound-command`: only when the name was the one item before the parenthesis.
    fn function_definition(&mut self, name: Option<Word>, items: usize) -> Res<Stage> {
        let is_function = items == 1
            && name
                .as_ref()
                .and_then(|w| w.literal.as_deref())
                .is_some_and(is_name);
        if !is_function {
            return Err(Unparsed);
        }
        self.pos += 1;
        self.skip_blanks();
        if !self.eat(')') {
            return Err(Unparsed);
        }
        self.skip_separators();
        self.enter()?;
        let body = self.command();
        self.leave();
        match body? {
            Stage::Compound | Stage::Subshell => Ok(Stage::Function),
            _ => Err(Unparsed),
        }
    }

    // ---- redirections ------------------------------------------------------------------------

    fn redirections(&mut self) -> Res<()> {
        loop {
            self.skip_blanks();
            if !self.redirection()? {
                return Ok(());
            }
        }
    }

    /// One redirection (with its optional file descriptor number) at the cursor, if there is one.
    fn redirection(&mut self) -> Res<bool> {
        let mut at = self.pos;
        while self.src.get(at).is_some_and(char::is_ascii_digit) {
            at += 1;
        }
        let Some(&op) = self.src.get(at) else {
            return Ok(false);
        };
        if op != '<' && op != '>' {
            return Ok(false);
        }
        self.pos = at + 1;
        let next = self.peek();
        let heredoc = op == '<' && next == Some('<');
        let strip_tabs = heredoc && self.peek_at(1) == Some('-');
        if heredoc {
            self.pos += if strip_tabs { 2 } else { 1 };
        } else if matches!(
            (op, next),
            ('<', Some('&' | '>')) | ('>', Some('>' | '&' | '|'))
        ) {
            self.pos += 1;
        }
        self.skip_blanks();
        if self.peek().is_none_or(is_delimiter) {
            return Err(Unparsed);
        }
        let target = self.word()?;
        if heredoc {
            self.register_heredoc(target, strip_tabs)?;
        }
        Ok(true)
    }

    fn register_heredoc(&mut self, target: Word, strip_tabs: bool) -> Res<()> {
        let delimiter = target.literal.ok_or(Unparsed)?;
        self.pending.push(Heredoc {
            delimiter,
            strip_tabs,
            expands: !target.quoted,
        });
        Ok(())
    }

    /// Read the bodies of the waiting here-documents, which start on the line after the command.
    /// A body with no delimiter line runs to the end of the text, as dash accepts it.
    fn read_heredocs(&mut self) {
        let waiting = std::mem::take(&mut self.pending);
        for doc in waiting {
            let mut body = String::new();
            while self.pos < self.src.len() {
                let start = self.pos;
                while self.peek().is_some_and(|c| c != '\n') {
                    self.pos += 1;
                }
                let line: String = self.src[start..self.pos].iter().collect();
                self.eat('\n');
                let shown = if doc.strip_tabs {
                    line.trim_start_matches('\t')
                } else {
                    line.as_str()
                };
                if shown == doc.delimiter {
                    break;
                }
                body.push_str(&line);
                body.push('\n');
            }
            if doc.expands {
                self.scan_heredoc_body(&body);
            }
        }
    }

    /// Substitutions inside an unquoted here-document body count like those inside double quotes;
    /// a body that does not read cleanly (dash: a syntax error) leaves the text without a count.
    fn scan_heredoc_body(&mut self, body: &str) {
        let mut sub = Parser::new(body.chars().collect(), self.depth);
        let mut text = String::new();
        let mut dynamic = false;
        if sub.double_quoted(None, &mut text, &mut dynamic).is_ok() && !sub.failed {
            self.forks += sub.forks;
            self.opaque.extend(sub.opaque);
        } else {
            self.failed = true;
        }
    }

    // ---- words -------------------------------------------------------------------------------

    /// One word, with every substitution inside it counted.
    fn word(&mut self) -> Res<Word> {
        let start = self.pos;
        let mut text = String::new();
        let mut dynamic = false;
        let mut quoted = false;
        let mut glob = false;
        let mut assign = AssignScan::default();
        while let Some(c) = self.peek() {
            if is_delimiter(c) {
                break;
            }
            match c {
                '\\' => {
                    self.pos += 1;
                    quoted = true;
                    assign.break_name();
                    match self.bump() {
                        Some('\n') => {}
                        Some(escaped) => text.push(escaped),
                        None => text.push('\\'),
                    }
                }
                '\'' => {
                    self.pos += 1;
                    quoted = true;
                    assign.break_name();
                    self.single_quoted(&mut text)?;
                }
                '"' => {
                    self.pos += 1;
                    quoted = true;
                    assign.break_name();
                    self.double_quoted(Some('"'), &mut text, &mut dynamic)?;
                }
                '$' => {
                    assign.break_name();
                    self.dollar(&mut text, &mut dynamic)?;
                }
                '`' => {
                    assign.break_name();
                    dynamic = true;
                    self.backquote(false)?;
                }
                _ => {
                    self.pos += 1;
                    glob |= matches!(c, '*' | '?' | '[');
                    assign.plain(c, text.is_empty());
                    text.push(c);
                }
            }
        }
        if self.pos == start {
            return Err(Unparsed);
        }
        Ok(Word {
            literal: (!dynamic).then_some(text),
            assignment: assign.found,
            quoted,
            glob,
        })
    }

    fn single_quoted(&mut self, text: &mut String) -> Res<()> {
        loop {
            match self.bump() {
                Some('\'') => return Ok(()),
                Some(c) => text.push(c),
                None => return Err(Unparsed),
            }
        }
    }

    /// The inside of a double-quoted string, up to `close` (or the end of the text when `None`).
    fn double_quoted(
        &mut self,
        close: Option<char>,
        text: &mut String,
        dynamic: &mut bool,
    ) -> Res<()> {
        loop {
            match self.peek() {
                None if close.is_none() => return Ok(()),
                None => return Err(Unparsed),
                Some(c) if Some(c) == close => {
                    self.pos += 1;
                    return Ok(());
                }
                Some('\\') => {
                    self.pos += 1;
                    if let Some(escaped) = self.bump() {
                        text.push(escaped);
                    }
                }
                Some('$') => self.dollar(text, dynamic)?,
                Some('`') => {
                    *dynamic = true;
                    self.backquote(close == Some('"'))?;
                }
                Some(c) => {
                    self.pos += 1;
                    text.push(c);
                }
            }
        }
    }

    /// A `$` at the cursor: a substitution (counted), an expansion (skipped) or a literal `$`.
    fn dollar(&mut self, text: &mut String, dynamic: &mut bool) -> Res<()> {
        self.pos += 1;
        match self.peek() {
            Some('(') if self.peek_at(1) == Some('(') => {
                self.pos += 2;
                *dynamic = true;
                self.arithmetic()
            }
            Some('(') => {
                self.pos += 1;
                *dynamic = true;
                self.forks += 1;
                if self.list(true)? != Closer::RParen {
                    return Err(Unparsed);
                }
                self.pos += 1;
                Ok(())
            }
            Some('{') => {
                self.pos += 1;
                *dynamic = true;
                self.enter()?;
                let body = self.parameter_body();
                self.leave();
                body
            }
            Some(c) if c.is_ascii_alphabetic() || c == '_' => {
                *dynamic = true;
                while self.peek().is_some_and(is_name_char) {
                    self.pos += 1;
                }
                Ok(())
            }
            Some(c)
                if c.is_ascii_digit() || matches!(c, '@' | '*' | '#' | '?' | '-' | '$' | '!') =>
            {
                *dynamic = true;
                self.pos += 1;
                Ok(())
            }
            _ => {
                text.push('$');
                Ok(())
            }
        }
    }

    /// The text of `$(( ... ))` after the opening, up to the matching `))`.
    fn arithmetic(&mut self) -> Res<()> {
        let mut open = 0_usize;
        loop {
            match self.peek() {
                None => return Err(Unparsed),
                Some('$') if self.peek_at(1) == Some('(') && self.peek_at(2) != Some('(') => {
                    let mut ignored = String::new();
                    let mut dynamic = false;
                    self.dollar(&mut ignored, &mut dynamic)?;
                }
                Some('(') => {
                    open += 1;
                    self.pos += 1;
                }
                Some(')') if open > 0 => {
                    open -= 1;
                    self.pos += 1;
                }
                Some(')') if self.peek_at(1) == Some(')') => {
                    self.pos += 2;
                    return Ok(());
                }
                Some(')') => return Err(Unparsed),
                Some(_) => self.pos += 1,
            }
        }
    }

    /// The inside of `${ ... }` after the opening: up to the first `}` that is not quoted or nested.
    fn parameter_body(&mut self) -> Res<()> {
        let mut ignored = String::new();
        let mut dynamic = false;
        loop {
            match self.peek() {
                None => return Err(Unparsed),
                Some('}') => {
                    self.pos += 1;
                    return Ok(());
                }
                Some('\\') => self.pos += 2,
                Some('\'') => {
                    self.pos += 1;
                    self.single_quoted(&mut ignored)?;
                }
                Some('"') => {
                    self.pos += 1;
                    self.double_quoted(Some('"'), &mut ignored, &mut dynamic)?;
                }
                Some('$') => self.dollar(&mut ignored, &mut dynamic)?,
                Some('`') => self.backquote(false)?,
                Some(_) => self.pos += 1,
            }
        }
    }

    /// A backquoted substitution at the cursor: one fork, besides the commands inside it.
    fn backquote(&mut self, in_double_quotes: bool) -> Res<()> {
        self.pos += 1;
        let mut inner = Vec::new();
        loop {
            match self.bump() {
                None => return Err(Unparsed),
                Some('`') => break,
                Some('\\') => match self.bump() {
                    Some(c @ ('`' | '\\' | '$')) => inner.push(c),
                    Some('"') if in_double_quotes => inner.push('"'),
                    Some(c) => {
                        inner.push('\\');
                        inner.push(c);
                    }
                    None => return Err(Unparsed),
                },
                Some(c) => inner.push(c),
            }
        }
        self.forks += 1;
        let mut sub = Parser::new(inner, self.depth);
        if sub.list(true)? != Closer::Eof {
            return Err(Unparsed);
        }
        self.forks += sub.forks;
        self.opaque.extend(sub.opaque);
        Ok(())
    }
}

/// Whether the unquoted start of a word is `NAME=`, which makes it an assignment.
struct AssignScan {
    name_ok: bool,
    found: bool,
}

impl Default for AssignScan {
    fn default() -> Self {
        Self {
            name_ok: true,
            found: false,
        }
    }
}

impl AssignScan {
    fn break_name(&mut self) {
        self.name_ok = false;
    }

    fn plain(&mut self, c: char, at_start: bool) {
        if !self.name_ok {
            return;
        }
        if c == '=' && !at_start {
            self.found = true;
            self.name_ok = false;
        } else if !is_name_char(c) || (at_start && c.is_ascii_digit()) {
            self.name_ok = false;
        }
    }
}

#[cfg(test)]
#[path = "selfplay_reward_forks_tests.rs"]
mod tests;
