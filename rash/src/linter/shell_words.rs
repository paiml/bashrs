//! Word / command-position analysis shared by lint rules (GH-228, GH-229).
//!
//! Many rules need to answer two questions about a physical line that a raw
//! `line.contains("docker")` or a quote-parity heuristic cannot answer:
//!
//! 1. **Is this word in command position, or is it an argument?**
//!    `$sh_c 'docker version'` mentions `docker`, but `docker` is *argument text*;
//!    the command is the variable. (GH-229)
//! 2. **Is this `$` really unquoted?** A command substitution starts a *fresh*
//!    quoting context (POSIX 2.6.3), so in `out="$(curl "$url")"` the `$url` is
//!    quoted even though the outer word opened a double quote. (GH-228)
//!
//! This module answers both by scanning the line as a byte slice with an explicit
//! quoting state, splitting it into simple commands, and recursing into `$( … )`
//! and `` ` … ` `` as independent command contexts.
//!
//! ## Design constraints
//!
//! * **Total and panic-free.** A lint rule must never abort on malformed input, so
//!   there is no `Result`: unbalanced quotes / unterminated `$(` are scanned to end
//!   of line and yield whatever was recognised. Every byte read goes through
//!   `bytes.get()`, and every slice through `str::get(..)`.
//! * **Byte columns.** Every column is a 1-indexed *byte* offset into the physical
//!   line, because that is what the autofix splicer
//!   (`linter::autofix_apply::apply_single_fix`) and SC2086/SC2183 use. Char-indexed
//!   columns make `--fix` panic on non-ASCII lines.
//! * **Bounded recursion.** Nesting is capped at [`MAX_SUB_DEPTH`] so a pathological
//!   line cannot exhaust the stack.
//!
//! It deliberately does *not* reuse `bash_parser::lexer`: that lexer collapses
//! `'x'` and `"x"` into the same token (erasing the single-vs-double distinction
//! this analysis is built on) and returns `Err` on unterminated strings.

mod data_strings;
mod parts;
mod script;
pub use data_strings::{mask_data_strings, mask_text, Traps};
pub(crate) use parts::{parts, PartKind};
pub use script::{unquoted, Reach, Script, ScriptCommand};

/// Where a word sits inside its simple command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WordRole {
    /// A `NAME=value` prefix appearing before the command name.
    AssignPrefix,
    /// A shell reserved word, or a wrapper command and its own operands.
    Reserved,
    /// The command name itself.
    CommandName,
    /// Any word after the command name.
    Argument,
    /// The word immediately following a `<` or `>` operator.
    RedirectTarget,
}

/// What kind of `$`-construct an [`Expansion`] describes.
///
/// PMAT-250: command substitutions used to be invisible outside this module
/// (only their body byte-range was tracked, in the private `RawWord::subs`,
/// purely to drive [`collect`]'s recursion). A rule that needed the position
/// of the `$(`/backtick *marker itself* had no choice but to reimplement its
/// own quote-aware scan (see `rash/src/linter/rules/sc2046.rs`'s history).
/// This variant lifts that marker into the same `Expansion` type so a rule
/// can ask `shell_words` instead. It is carried on
/// [`ShellWord::substitutions`], a field kept separate from
/// [`ShellWord::expansions`] deliberately: `expansions` (variable
/// expansions only) is read by [`CmdState::role_for`] and
/// [`command_name_of`] to decide whether a word resolves to a literal name,
/// and several other rules (SC2047, SEC002) filter `expansions` expecting
/// only `$NAME`/`${NAME}` entries. Mixing command-substitution markers into
/// that same list would silently change those decisions for any word that
/// happens to contain both literal text and a substitution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExpansionKind {
    /// A `$NAME` or `${NAME}` variable expansion.
    Variable,
    /// A `$( … )` (`false`) or `` ` … ` `` (`true`) command substitution
    /// marker. Nested substitutions (`$(echo $(date))`) each get their own
    /// entry, at their own nesting level's quoted status.
    CommandSubstitution { backtick: bool },
}

/// One `$`-expansion inside a word.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expansion {
    /// 1-indexed **byte** column of the `$`, relative to the physical line.
    pub col: usize,
    /// 1-indexed byte column one past the end of the expansion text.
    /// `$URL` in `curl $URL` gives `col = 6`, `end_col = 10`.
    pub end_col: usize,
    /// The expansion exactly as written: `$URL`, `${URL}`, `${URL:-x}`,
    /// `$(cmd)`, `` `cmd` ``.
    /// Quoting this text is always a semantics-preserving fix.
    pub text: String,
    /// Variable name without `$`, braces or modifiers: `URL` for all three
    /// variable examples above. Empty for a `CommandSubstitution`.
    pub name: String,
    /// True for the `${NAME…}` form. Always false for a `CommandSubstitution`.
    pub braced: bool,
    /// True when the `$`/backtick sits inside `'…'` or `"…"` **at its own
    /// nesting level**. A command substitution resets quoting (POSIX 2.6.3),
    /// so the `$url` in `x="$(curl $url)"` is NOT quoted while the one in
    /// `x="$(curl "$url")"` is; likewise the `$(...)` in
    /// `echo "$(date)"` is itself quoted.
    pub quoted: bool,
    /// Which construct this entry describes.
    pub kind: ExpansionKind,
}

/// One shell word: a maximal run of characters between unquoted blanks.
#[derive(Debug, Clone)]
pub struct ShellWord {
    /// 1-indexed byte column of the word's first character.
    pub col: usize,
    /// The word exactly as written, quotes and all. Used for assignment-prefix
    /// detection, where a valid `NAME` cannot contain a quote or a `$`.
    pub raw: String,
    /// The word with quotes removed and backslash escapes resolved, and with
    /// expansions omitted. `'docker version'` -> `docker version`, `-d' '` -> `-d `.
    pub literal: String,
    /// The word's position within its simple command.
    pub role: WordRole,
    /// Variable (`$NAME`/`${NAME}`) expansions in this word, in ascending
    /// column order. Never contains a `CommandSubstitution` — see
    /// [`ShellWord::substitutions`] for those (PMAT-250).
    pub expansions: Vec<Expansion>,
    /// Command-substitution markers (`$( … )`, `` ` … ` ``) in this word, in
    /// ascending column order. Kept separate from [`ShellWord::expansions`]
    /// so existing consumers of that field (role resolution, SC2047, SEC002)
    /// are unaffected by PMAT-250.
    pub substitutions: Vec<Expansion>,
}

/// A simple command: the words between two control operators.
#[derive(Debug, Clone)]
pub struct SimpleCommand {
    /// `basename` of the command name, when that word is fully literal (no
    /// expansion). `None` when the name is `$var`, absent, or unresolvable —
    /// which is exactly the GH-229 dispatcher case.
    pub name: Option<String>,
    /// Every word of the command, in source order, each tagged with its role.
    pub words: Vec<ShellWord>,
}

/// Reserved words that never name an external command; the word after them is
/// still in command position.
const RESERVED_WORDS: &[&str] = &[
    "if", "then", "else", "elif", "fi", "while", "until", "do", "done", "case", "esac", "for",
    "select", "in", "function", "coproc", "!", "{", "}", "[[", "]]",
];

/// Reserved words that introduce a fresh command position (excluding `[[`/`]]`,
/// closers like `fi`/`done`/`esac`/`}`, and clause markers like `in`).
pub(super) const CMD_START_KEYWORDS: &[&str] = &[
    "if", "then", "else", "elif", "while", "until", "do", "!", "{", "coproc",
];

/// Reserved words that start a block
const BLOCK_STARTS: &[&str] = &["{", "[[", "if", "while", "until", "for", "select", "case"];

/// Words that delegate to another command; the real command name follows.
///
/// `eval` is on the list for the same reason `timestamp_flow::CMD_PREFIXES`
/// lists it: `eval curl $URL` runs `curl`, so `curl` — not `eval` — is the
/// command whose argument list the unquoted expansion lands in. The two lists
/// are deliberately different lengths, not contradictory: `CMD_PREFIXES` only
/// has to see through the prefixes that precede a *build* command, whereas this
/// one is the full delegation set every rule built on [`simple_commands`] needs.
pub(crate) const WRAPPER_COMMANDS: &[&str] = &[
    "sudo", "doas", "env", "command", "exec", "eval", "nohup", "nice", "ionice", "setsid",
    "stdbuf", "time", "timeout", "busybox", "xargs", "builtin",
];

/// `find` predicates whose operand is a fresh command line (terminated by `;`
/// or `+`). `find . -exec curl $URL {} \;` really does run `curl`, and the `\;`
/// reaches the lexer as an ordinary word, so nothing else would split it off.
const EXEC_PREDICATES: &[&str] = &["-exec", "-execdir", "-ok", "-okdir"];

/// Commands that accept [`EXEC_PREDICATES`].
const EXEC_HOSTS: &[&str] = &["find", "gfind"];

/// Shells whose `-c` operand is a *script string*, not a plain argument.
/// `busybox sh -c` resolves through the wrapper list to `sh`.
pub(crate) const SHELL_COMMANDS: &[&str] = &["sh", "bash", "dash", "ash", "ksh", "mksh", "zsh"];

/// Upper bound on words skipped while resolving through wrappers. Bounds the
/// false-positive surface; termination does not depend on it.
const MAX_WRAPPER_SKIP: u8 = 8;

/// Upper bound on `$( … )` / `` ` … ` `` nesting we descend into. Termination does
/// not depend on it (the lexer always advances), but the stack depth does.
pub const MAX_SUB_DEPTH: u8 = 32;

/// Split one physical line into simple commands, recursing into `$( … )` and
/// `` ` … ` `` as fresh command contexts.
///
/// Total and panic-free: malformed input (unbalanced quotes, unterminated `$(`)
/// is scanned to end of line and yields whatever words were recognised. All
/// columns are 1-indexed **byte** offsets into `line`, valid for nested words too.
///
/// # Examples
///
/// ```
/// use bashrs::linter::shell_words::{simple_commands, WordRole};
///
/// let cmds = simple_commands(r#"out="$(curl -sSfL $url)""#);
/// // The outer word is an assignment prefix, so the outer command has no name.
/// // The inner command substitution is analysed as its own command.
/// let curl = cmds.iter().find(|c| c.name.as_deref() == Some("curl")).unwrap();
///
/// // Select the word by what it IS, not by role: `-sSfL` is also an Argument
/// // and carries no expansions, so `find(role == Argument)` returns that one.
/// let url = curl.words.iter().find(|w| w.raw == "$url").unwrap();
/// assert_eq!(url.role, WordRole::Argument);
///
/// // GH-228: a command substitution opens a FRESH quoting context, so `$url`
/// // is unquoted even though the enclosing word opened a double quote.
/// assert_eq!(url.expansions[0].text, "$url");
/// assert!(!url.expansions[0].quoted);
/// ```
pub fn simple_commands(line: &str) -> Vec<SimpleCommand> {
    let mut out = Vec::new();
    collect(line, 0, 0, &mut out);
    out
}

/// Join backslash-continued physical lines into logical lines.
///
/// Returns `(first_physical_line_number, text)` per logical line; the number is
/// 1-based. A trailing `\` is dropped and the next line appended after a space.
#[contract("linter-logical-lines-v1", equation = "logical_head")]
pub fn logical_lines(source: &str) -> Vec<(usize, String)> {
    let mut out: Vec<(usize, String)> = Vec::new();
    let mut open = false;
    for (i, raw) in source.lines().enumerate() {
        let (body, cont) = match raw.strip_suffix('\\') {
            Some(b) => (b, true),
            None => (raw, false),
        };
        match out.last_mut() {
            Some(last) if open => {
                last.1.push(' ');
                last.1.push_str(body);
            }
            _ => out.push((i + 1, body.to_string())),
        }
        open = cont;
    }
    out
}

/// The word the shell reads first as the command: the first word that is not an
/// assignment prefix, a redirect target, or a reserved word (`if`, `!`, `{` ...).
/// Unlike [`SimpleCommand::name`] this does NOT see through wrappers, so
/// `nohup ssh h` has head `nohup`. `None` when that word has an expansion.
pub fn head_word(cmd: &SimpleCommand) -> Option<String> {
    let w = cmd.words.iter().find(|w| match w.role {
        WordRole::AssignPrefix | WordRole::RedirectTarget => false,
        _ => !(w.expansions.is_empty() && RESERVED_WORDS.contains(&w.literal.as_str())),
    })?;
    if w.expansions.is_empty() && w.substitutions.is_empty() {
        Some(basename(&w.literal).to_string())
    } else {
        None
    }
}

/// True when `name` is the command word of some simple command in `line`.
///
/// Make recipe prefixes (`@`, `-`, `+`) are stripped first, so `\t@# note` is a
/// comment and `\t@local x=1` still names `local`. Prose such as `echo local x`
/// or `: the local registry` is not in command position and returns false (GH-438).
pub fn has_command_word(line: &str, name: &str) -> bool {
    let body = line.trim_start().trim_start_matches(['@', '-', '+']);
    simple_commands(body)
        .iter()
        .any(|c| c.name.as_deref() == Some(name))
}

fn collect(text: &str, base: usize, depth: u8, out: &mut Vec<SimpleCommand>) {
    let toks = WordLexer::new(text, base).run();
    let first = out.len();
    build_commands(text, base, &toks, out);
    append_script_operands(out, first);
    if depth >= MAX_SUB_DEPTH {
        return;
    }
    for tok in &toks {
        if let Tok::Word(w) = tok {
            for &(s, e) in &w.subs {
                if let Some(inner) = text.get(s..e) {
                    collect(inner, base + s, depth + 1, out);
                }
            }
        }
    }
}

// ===================================================================
// Lexing
// ===================================================================

#[derive(Clone, Copy, PartialEq, Eq)]
enum Quote {
    Bare,
    Single,
    Double,
    /// `$'...'`, where `\'` does not close the string.
    Ansi,
}

#[derive(Default)]
struct RawWord {
    start: usize,
    end: usize,
    literal: Vec<u8>,
    expansions: Vec<Expansion>,
    /// Command-substitution marker `Expansion`s (PMAT-250), kept separate
    /// from `expansions` for the reasons on [`ExpansionKind`].
    substitutions: Vec<Expansion>,
    /// Byte ranges (into the lexer's `text`) of command-substitution bodies.
    subs: Vec<(usize, usize)>,
}

enum Tok {
    Word(RawWord),
    /// A control operator: `;`, `&`, `|`, newline, `(`, `)`, with its byte offset.
    Sep(u8, usize),
    /// A redirection operator: `<` or `>`, with its byte offset.
    Redir(u8, usize),
}

struct WordLexer<'a> {
    text: &'a str,
    bytes: &'a [u8],
    base: usize,
    i: usize,
    quote: Quote,
    cur: Option<RawWord>,
    toks: Vec<Tok>,
    done: bool,
}

impl<'a> WordLexer<'a> {
    fn new(text: &'a str, base: usize) -> Self {
        Self {
            text,
            bytes: text.as_bytes(),
            base,
            i: 0,
            quote: Quote::Bare,
            cur: None,
            toks: Vec::new(),
            done: false,
        }
    }

    fn run(mut self) -> Vec<Tok> {
        while self.i < self.bytes.len() && !self.done {
            self.step();
        }
        self.flush();
        self.toks
    }

    fn step(&mut self) {
        let b = match self.bytes.get(self.i) {
            Some(&b) => b,
            None => {
                self.i += 1;
                return;
            }
        };
        match self.quote {
            Quote::Bare => self.step_bare(b),
            Quote::Single => self.step_single(b),
            Quote::Double => self.step_double(b),
            Quote::Ansi => self.step_ansi(b),
        }
    }

    fn step_bare(&mut self, b: u8) {
        if self.bare_separator(b) || self.bare_quote(b) {
            return;
        }
        match b {
            // A `#` only starts a comment where a word could start.
            b'#' if self.cur.is_none() => self.done = true,
            b'\\' => self.escape_bare(),
            b'$' => self.read_dollar(),
            b'`' => self.read_backtick(),
            _ => {
                self.push_literal(b);
                self.i += 1;
            }
        }
    }

    fn bare_separator(&mut self, b: u8) -> bool {
        match b {
            b' ' | b'\t' | b'\r' => self.emit_sep(None),
            b';' | b'&' | b'|' | b'\n' | b'(' | b')' => self.emit_sep(Some(Tok::Sep(b, self.i))),
            b'<' | b'>' => self.redirection(b),
            _ => false,
        }
    }

    /// A redirection operator. Digits or a `{name}` right before it (`2>`, `{fd}>`)
    /// and the second character of `>&`, `<&` and `>|` belong to it: they are no
    /// word of the command and do not end it (GH-1382). So does the `-` of `<<- EOF`.
    fn redirection(&mut self, b: u8) -> bool {
        let word = self
            .cur
            .as_ref()
            .and_then(|w| self.bytes.get(w.start..self.i));
        if word.is_some_and(is_descriptor) {
            self.cur = None;
        }
        self.emit_sep(Some(Tok::Redir(b, self.i)));
        match self.bytes.get(self.i) {
            Some(b'&') => self.i += 1,
            Some(b'|') if b == b'>' => self.i += 1,
            Some(b'-') if self.is_heredoc_dash() => self.i += 1,
            _ => {}
        }
        true
    }

    /// Is this the `-` of `<<- EOF`? In `<<-EOF` it stays with the word, and `<<<-`
    /// gives the text `-`.
    fn is_heredoc_dash(&self) -> bool {
        let start = self.bytes.get(..self.i).unwrap_or_default();
        let rest = self.bytes.get(self.i..).unwrap_or_default();
        start.ends_with(b"<<")
            && !start.ends_with(b"<<<")
            && matches!(rest, [b'-', b' ' | b'\t', ..])
    }

    fn emit_sep(&mut self, tok: Option<Tok>) -> bool {
        self.flush();
        if let Some(t) = tok {
            self.toks.push(t);
        }
        self.i += 1;
        true
    }

    fn bare_quote(&mut self, b: u8) -> bool {
        let next = match b {
            b'\'' => Quote::Single,
            b'"' => Quote::Double,
            _ => return false,
        };
        self.start_word();
        self.quote = next;
        self.i += 1;
        true
    }

    fn step_single(&mut self, b: u8) {
        if b == b'\'' {
            self.quote = Quote::Bare;
        } else {
            self.push_literal(b);
        }
        self.i += 1;
    }

    fn step_ansi(&mut self, b: u8) {
        if b == b'\\' {
            self.push_literal(b);
            self.i += 1;
            if let Some(&next) = self.bytes.get(self.i) {
                self.push_literal(next);
            }
        } else if b == b'\'' {
            self.quote = Quote::Bare;
        } else {
            self.push_literal(b);
        }
        self.i += 1;
    }

    fn step_double(&mut self, b: u8) {
        match b {
            b'"' => {
                self.quote = Quote::Bare;
                self.i += 1;
            }
            b'\\' => self.escape_double(),
            b'$' => self.read_dollar(),
            b'`' => self.read_backtick(),
            _ => {
                self.push_literal(b);
                self.i += 1;
            }
        }
    }

    /// A `\` before a line break: the shell removes both (POSIX 2.2.1).
    fn joins_lines(&mut self) -> bool {
        let is_joined = self.bytes.get(self.i + 1) == Some(&b'\n');
        if is_joined {
            self.i += 2;
        }
        is_joined
    }

    fn escape_bare(&mut self) {
        if self.joins_lines() {
            return;
        }
        self.start_word();
        match self.bytes.get(self.i + 1) {
            Some(&nb) => {
                self.push_literal(nb);
                self.i += 2;
            }
            None => self.i += 1,
        }
    }

    fn escape_double(&mut self) {
        if self.joins_lines() {
            return;
        }
        // Inside `"…"` a backslash only escapes `$`, backtick, `"` and `\`.
        match self.bytes.get(self.i + 1) {
            Some(&nb) if matches!(nb, b'$' | b'`' | b'"' | b'\\') => {
                self.push_literal(nb);
                self.i += 2;
            }
            _ => {
                self.push_literal(b'\\');
                self.i += 1;
            }
        }
    }

    fn read_dollar(&mut self) {
        self.start_word();
        let d = self.i;
        match (self.bytes.get(d + 1), self.bytes.get(d + 2)) {
            // `$(( … ))` arithmetic: no word splitting, nothing to report,
            // but command substitutions inside still execute.
            (Some(b'('), Some(b'(')) => {
                let end = find_close(self.bytes, d + 1, b'(', b')');
                self.scan_arith_subs(d + 3, end.min(self.bytes.len()));
                self.i = end + 1;
            }
            (Some(b'('), _) => {
                let end = find_close(self.bytes, d + 1, b'(', b')');
                self.push_sub(d + 2, end);
                self.add_sub_expansion(d, end, false);
                self.i = end + 1;
            }
            (Some(b'{'), _) => {
                let end = find_close_brace(self.bytes, d + 1, self.quote == Quote::Double);
                self.push_brace(d, end);
                self.scan_brace_substitutions(d + 2, end.min(self.bytes.len()));
                self.i = end + 1;
            }
            // `$[ … ]`, the old spelling of `$(( … ))` in bash.
            (Some(b'['), _) if find_close(self.bytes, d + 1, b'[', b']') < self.bytes.len() => {
                let end = find_close(self.bytes, d + 1, b'[', b']');
                self.scan_arith_subs(d + 2, end);
                self.i = end + 1;
            }
            (Some(b'\''), _) if self.quote == Quote::Bare => {
                self.quote = Quote::Ansi;
                self.i += 2;
            }
            (Some(b'"'), _) if self.quote == Quote::Bare => {
                self.quote = Quote::Double;
                self.i += 2;
            }
            (Some(&c), _) if is_name_byte(c) => self.read_name(d),
            _ => {
                self.push_literal(b'$');
                self.i += 1;
            }
        }
    }

    fn read_backtick(&mut self) {
        self.start_word();
        let start = self.i;
        let mut j = start + 1;
        while let Some(&b) = self.bytes.get(j) {
            if b == b'\\' {
                j += 2;
                continue;
            }
            if b == b'`' {
                break;
            }
            j += 1;
        }
        let end = j.min(self.bytes.len());
        self.push_sub(start + 1, end);
        self.add_sub_expansion(start, end, true);
        self.i = end + 1;
    }

    /// Scan `$(( … ))` / `$[ … ]` arithmetic bodies for executed command substitutions.
    fn scan_arith_subs(&mut self, from: usize, to: usize) {
        let mut k = from;
        while k < to {
            let b = self.bytes[k];
            if b == b'\\' {
                k += 2;
                continue;
            }
            if b == b'$'
                && self.bytes.get(k + 1) == Some(&b'(')
                && self.bytes.get(k + 2) != Some(&b'(')
            {
                let end = find_close(self.bytes, k + 1, b'(', b')').min(to);
                self.push_sub(k + 2, end);
                k = end + 1;
                continue;
            }
            if b == b'`' {
                let end = self.scan_backtick_end(k + 1, to);
                self.push_sub(k + 1, end);
                k = end + 1;
                continue;
            }
            k += 1;
        }
    }

    fn scan_backtick_end(&self, from: usize, to: usize) -> usize {
        let mut j = from;
        while j < to && self.bytes[j] != b'`' {
            j += if self.bytes[j] == b'\\' { 2 } else { 1 };
        }
        j.min(to)
    }

    /// Record executed substitutions inside double-quoted sections of `${ … }`
    /// without adding unquoted SC2046 expansion markers.
    fn scan_quoted_brace_sub(&mut self, k: usize, to: usize) -> Option<usize> {
        let b = self.bytes[k];
        if b == b'$' && self.bytes.get(k + 1) == Some(&b'(') && self.bytes.get(k + 2) != Some(&b'(')
        {
            let end = find_close(self.bytes, k + 1, b'(', b')').min(to);
            self.push_sub(k + 2, end);
            return Some(end + 1);
        }
        if b == b'`' {
            let end = self.scan_backtick_end(k + 1, to);
            self.push_sub(k + 1, end);
            return Some(end + 1);
        }
        None
    }

    fn step_quoted_brace(&mut self, q: u8, k: usize, to: usize, quote: &mut Option<u8>) -> usize {
        if q == b'"' {
            if let Some(next) = self.scan_quoted_brace_sub(k, to) {
                return next;
            }
        }
        let b = self.bytes[k];
        if b == q {
            *quote = None;
        }
        k + if b == b'\\' && q == b'"' { 2 } else { 1 }
    }

    /// PMAT-250 review: a command substitution inside a `${ … }` body
    /// (`${var:-$(date)}`) is expanded and word-split with the word, and the
    /// scanner SC2046 used before this module owned substitutions saw it.
    /// Record it, skipping any quoted part of the body, where it is not split.
    fn scan_brace_substitutions(&mut self, from: usize, to: usize) {
        let mut k = from;
        let mut quote: Option<u8> = None;
        while k < to {
            if let Some(q) = quote {
                k = self.step_quoted_brace(q, k, to, &mut quote);
                continue;
            }
            let b = self.bytes[k];
            k = match b {
                b'\'' if self.quote != Quote::Double => {
                    quote = Some(b);
                    k + 1
                }
                b'"' => {
                    quote = Some(b);
                    k + 1
                }
                b'\\' => k + 2,
                b'$' => self.brace_dollar(k, to),
                b'`' => self.brace_backtick(k, to),
                _ => k + 1,
            };
        }
    }

    /// A `$( … )` (not `$(( … ))`) at `k` inside a brace body: record it and return the index after it.
    fn brace_dollar(&mut self, k: usize, to: usize) -> usize {
        if self.bytes.get(k + 1) == Some(&b'(') && self.bytes.get(k + 2) == Some(&b'(') {
            let end = find_close(self.bytes, k + 1, b'(', b')').min(to);
            self.scan_arith_subs(k + 3, end);
            return end + 1;
        }
        let is_sub = self.bytes.get(k + 1) == Some(&b'(') && self.bytes.get(k + 2) != Some(&b'(');
        if !is_sub {
            return k + 1;
        }
        let end = find_close(self.bytes, k + 1, b'(', b')').min(to);
        self.push_sub(k + 2, end);
        self.add_sub_expansion(k, end, false);
        end + 1
    }

    /// A backtick substitution at `k` inside a brace body: record it and return the index after it.
    fn brace_backtick(&mut self, k: usize, to: usize) -> usize {
        let end = self.scan_backtick_end(k + 1, to);
        self.push_sub(k + 1, end);
        self.add_sub_expansion(k, end, true);
        end + 1
    }

    fn read_name(&mut self, dollar: usize) {
        let mut j = dollar + 1;
        while self.bytes.get(j).is_some_and(|&c| is_name_byte(c)) {
            j += 1;
        }
        let name = self.text.get(dollar + 1..j).unwrap_or("").to_string();
        self.add_expansion(dollar, j, name, false);
        self.i = j;
    }

    fn push_brace(&mut self, dollar: usize, close: usize) {
        let body = self.text.get(dollar + 2..close).unwrap_or("");
        if let Some(name) = brace_var_name(body) {
            let name = name.to_string();
            // `close` is the index of `}`, or `bytes.len()` when unterminated.
            let end = if close < self.bytes.len() {
                close + 1
            } else {
                close
            };
            self.add_expansion(dollar, end, name, true);
        }
    }

    fn add_expansion(&mut self, dollar: usize, end: usize, name: String, braced: bool) {
        let quoted = self.quote == Quote::Double;
        let text = self.text.get(dollar..end).unwrap_or("").to_string();
        let (col, end_col) = (self.base + dollar + 1, self.base + end + 1);
        if let Some(w) = self.cur.as_mut() {
            w.expansions.push(Expansion {
                col,
                end_col,
                text,
                name,
                braced,
                quoted,
                kind: ExpansionKind::Variable,
            });
        }
    }

    fn push_sub(&mut self, start: usize, end: usize) {
        if start > end {
            return;
        }
        if let Some(w) = self.cur.as_mut() {
            w.subs.push((start, end));
        }
    }

    /// Record a command-substitution *marker* as an `Expansion` (PMAT-250).
    /// `marker_start` is the byte index of the opening `$`/backtick;
    /// `close` is the index of the matching `)`/backtick, or `bytes.len()`
    /// when unterminated (same convention as `push_brace`'s `close`).
    fn add_sub_expansion(&mut self, marker_start: usize, close: usize, backtick: bool) {
        let end = if close < self.bytes.len() {
            close + 1
        } else {
            close
        };
        let quoted = self.quote == Quote::Double;
        let text = self.text.get(marker_start..end).unwrap_or("").to_string();
        let (col, end_col) = (self.base + marker_start + 1, self.base + end + 1);
        if let Some(w) = self.cur.as_mut() {
            w.substitutions.push(Expansion {
                col,
                end_col,
                text,
                name: String::new(),
                braced: false,
                quoted,
                kind: ExpansionKind::CommandSubstitution { backtick },
            });
        }
    }

    fn start_word(&mut self) {
        if self.cur.is_none() {
            self.cur = Some(RawWord {
                start: self.i,
                ..RawWord::default()
            });
        }
    }

    fn push_literal(&mut self, b: u8) {
        self.start_word();
        if let Some(w) = self.cur.as_mut() {
            w.literal.push(b);
        }
    }

    fn flush(&mut self) {
        if let Some(mut w) = self.cur.take() {
            w.end = self.i;
            self.toks.push(Tok::Word(w));
        }
    }
}

// ===================================================================
// Byte-level helpers (all clamped, none can panic)
// ===================================================================

fn is_name_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn skip_find_close_quoted(bytes: &[u8], i: usize, b: u8) -> Option<usize> {
    if b == b'$' && bytes.get(i + 1) == Some(&b'\'') {
        return Some(skip_ansi(bytes, i + 1));
    }
    if b == b'$' && bytes.get(i + 1) == Some(&b'{') {
        return Some(find_close_brace(bytes, i + 1, false).saturating_add(1));
    }
    if b == b'`' {
        return Some(skip_backtick(bytes, i));
    }
    if b == b'\'' || b == b'"' {
        return Some(skip_quoted(bytes, i, b));
    }
    if b == b'\\' {
        return Some(i + 2);
    }
    None
}

fn is_paren_comment_before(b: u8) -> bool {
    b.is_ascii_whitespace() || matches!(b, b';' | b'&' | b'|' | b'(')
}

fn is_kw_delim_after(bytes: &[u8], end: usize) -> bool {
    bytes.get(end).is_none_or(|b| {
        b.is_ascii_whitespace()
            || matches!(b, b';' | b'&' | b'|' | b')' | b'(' | b'#' | b'>' | b'<')
    })
}

fn is_kw_delim_before(bytes: &[u8], start: usize, i: usize) -> bool {
    i == start + 1
        || bytes[i - 1].is_ascii_whitespace()
        || matches!(bytes[i - 1], b';' | b'&' | b'|' | b'(' | b')')
}

fn is_paren_ident(tok: &[u8]) -> bool {
    let Some(&first) = tok.first() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == b'_')
        && tok.iter().all(|&b| b.is_ascii_alphanumeric() || b == b'_')
}

fn prev_paren_word(bytes: &[u8], start: usize, mut j: usize) -> Option<(usize, usize)> {
    while j > start + 1 && matches!(bytes[j - 1], b' ' | b'\t') {
        j -= 1;
    }
    if j == start + 1 || matches!(bytes[j - 1], b'\n' | b'\r' | b';' | b'&' | b'|' | b'(') {
        return None;
    }
    let end = j;
    while j > start + 1
        && !bytes[j - 1].is_ascii_whitespace()
        && !matches!(bytes[j - 1], b';' | b'&' | b'|' | b'(')
    {
        j -= 1;
    }
    Some((j, end))
}

fn ends_with_paren_func(bytes: &[u8], start: usize, end: usize) -> bool {
    if end < start + 3 || bytes[end - 1] != b')' {
        return false;
    }
    let mut k = end - 1;
    while k > start + 1 && matches!(bytes[k - 1], b' ' | b'\t') {
        k -= 1;
    }
    k > start + 1 && bytes[k - 1] == b'('
}

fn is_paren_cmd_start_word(
    bytes: &[u8],
    start: usize,
    ws: usize,
    we: usize,
    in_case: bool,
    allow_in: bool,
) -> bool {
    let tok = &bytes[ws..we];
    if tok == b"-p" {
        return prev_paren_word(bytes, start, ws).is_some_and(|(s, e)| &bytes[s..e] == b"time");
    }
    if tok == b"--" {
        return prev_paren_word(bytes, start, ws).is_some_and(|(s, e)| {
            &bytes[s..e] == b"time"
                || (&bytes[s..e] == b"-p"
                    && prev_paren_word(bytes, start, s)
                        .is_some_and(|(ps, pe)| &bytes[ps..pe] == b"time"))
        });
    }
    if (allow_in && in_case && tok == b"in")
        || matches!(
            tok,
            b"then"
                | b"else"
                | b"elif"
                | b"do"
                | b"if"
                | b"while"
                | b"until"
                | b"!"
                | b"time"
                | b"{"
                | b"function"
                | b"coproc"
        )
    {
        return true;
    }
    prev_paren_word(bytes, start, ws).is_some_and(|(s, e)| {
        &bytes[s..e] == b"function" || (&bytes[s..e] == b"coproc" && is_paren_ident(tok))
    })
}

fn is_paren_case_pat_end(bytes: &[u8], ws: usize, we: usize, in_case: bool) -> bool {
    in_case
        && bytes[we - 1] == b')'
        && !(we >= 2 && bytes[we - 2] == b'\\')
        && !bytes[ws..we].contains(&b'(')
}

fn is_cmd_start_at(
    bytes: &[u8],
    start: usize,
    i: usize,
    in_case: bool,
    mut allow_in: bool,
) -> bool {
    if !is_kw_delim_before(bytes, start, i) {
        return false;
    }
    let mut j = i;
    while let Some((ws, we)) = prev_paren_word(bytes, start, j) {
        if !is_paren_cmd_start_word(bytes, start, ws, we, in_case, allow_in) {
            return is_paren_case_pat_end(bytes, ws, we, in_case)
                || ends_with_paren_func(bytes, start, we);
        }
        allow_in = false;
        j = ws;
    }
    true
}

fn matches_paren_kw(
    bytes: &[u8],
    start: usize,
    i: usize,
    kw: &[u8],
    in_case: bool,
    allow_in: bool,
) -> bool {
    bytes[i..].starts_with(kw)
        && is_cmd_start_at(bytes, start, i, in_case, allow_in)
        && is_kw_delim_after(bytes, i + kw.len())
}

fn is_escaped_at(bytes: &[u8], idx: usize) -> bool {
    let mut k = idx;
    let mut count = 0usize;
    while k > 0 && bytes[k - 1] == b'\\' {
        count += 1;
        k -= 1;
    }
    count % 2 == 1
}

fn step_paren_bracket(bytes: &[u8], start: usize, i: usize, stack: &mut Vec<u8>) -> usize {
    let valid_prev = i > start + 1
        && !is_escaped_at(bytes, i - 1)
        && (bytes[i - 1].is_ascii_whitespace()
            || (bytes[i - 1] == b')' && !bytes[start..i].windows(2).any(|w| w == b"=~")));
    if bytes[i..].starts_with(b"]]") && valid_prev && is_kw_delim_after(bytes, i + 2) {
        stack.pop();
        return i + 2;
    }
    i + 1
}

fn step_paren_keyword(bytes: &[u8], start: usize, i: usize, stack: &mut Vec<u8>) -> Option<usize> {
    if stack.last() == Some(&b'[') {
        return Some(step_paren_bracket(bytes, start, i, stack));
    }
    let top = stack.last().copied();
    let in_case = matches!(top, Some(b'p' | b'c'));
    if in_case && matches_paren_kw(bytes, start, i, b"esac", true, true) {
        stack.pop();
        return Some(i + 4);
    }
    if matches!(top, Some(b'p' | b'q')) {
        return None;
    }
    if matches_paren_kw(bytes, start, i, b"[[", in_case, false) {
        stack.push(b'[');
        return Some(i + 2);
    }
    if matches_paren_kw(bytes, start, i, b"case", in_case, false) {
        stack.push(b'p');
        return Some(i + 4);
    }
    None
}

fn skip_paren_comment(bytes: &[u8], start: usize, i: usize) -> Option<usize> {
    if bytes[i] != b'#' || !(i == start + 1 || is_paren_comment_before(bytes[i - 1])) {
        return None;
    }
    let mut j = i + 1;
    while bytes.get(j).is_some_and(|&c| c != b'\n') {
        j += 1;
    }
    Some(j)
}

fn step_case_branch_end(bytes: &[u8], i: usize, stack: &mut [u8]) -> Option<usize> {
    if stack.last() != Some(&b'c') || bytes[i] != b';' {
        return None;
    }
    if matches!(bytes.get(i + 1), Some(b';' | b'&')) {
        if let Some(top) = stack.last_mut() {
            *top = b'p';
        }
        return Some(i + 2);
    }
    None
}

fn step_paren_delim(b: u8, stack: &mut Vec<u8>) -> bool {
    if b == b'(' {
        stack.push(if stack.last() == Some(&b'p') {
            b'q'
        } else {
            b'('
        });
        return false;
    }
    if b != b')' {
        return false;
    }
    if stack.last() == Some(&b'q') {
        stack.pop();
        if let Some(top @ b'p') = stack.last_mut() {
            *top = b'c';
        }
        return false;
    }
    if let Some(top @ b'p') = stack.last_mut() {
        *top = b'c';
        return false;
    }
    if stack.last() == Some(&b'c') {
        return false;
    }
    stack.pop();
    stack.is_empty()
}

const MAX_PAREN_DEPTH: u8 = 32;

fn find_close_paren_depth(bytes: &[u8], start: usize, depth: u8) -> usize {
    if depth >= MAX_PAREN_DEPTH {
        return bytes.len();
    }
    let mut stack = vec![b'('];
    let mut i = start + 1;
    while let Some(&b) = bytes.get(i) {
        if b == b'$' && bytes.get(i + 1) == Some(&b'(') {
            i = find_close_paren_depth(bytes, i + 1, depth + 1).saturating_add(1);
            continue;
        }
        if let Some(next) = skip_find_close_quoted(bytes, i, b)
            .or_else(|| skip_paren_comment(bytes, start, i))
            .or_else(|| step_case_branch_end(bytes, i, &mut stack))
            .or_else(|| step_paren_keyword(bytes, start, i, &mut stack))
        {
            i = next;
            continue;
        }
        if step_paren_delim(b, &mut stack) {
            return i;
        }
        i += 1;
    }
    bytes.len()
}

/// Byte index of the `)` matching the `(` at `start`, honouring quotes,
/// `#` comments, `[[ ... ]]`, and `case ... esac` patterns.
pub(super) fn find_close_paren(bytes: &[u8], start: usize) -> usize {
    find_close_paren_depth(bytes, start, 0)
}

/// Byte index of the `close` byte matching the `open` byte at `start`, honouring
/// quotes, backslash escapes, `$(...)`, and `#` comments (no top-level `case`/`[[`
/// keyword logic — safe for array literals).
pub(super) fn find_close_simple(bytes: &[u8], start: usize, open: u8, close: u8) -> usize {
    let mut depth = 1usize;
    let mut i = start + 1;
    while let Some(&b) = bytes.get(i) {
        if b == b'$' && bytes.get(i + 1) == Some(&b'(') {
            i = find_close_paren(bytes, i + 1).saturating_add(1);
            continue;
        }
        if let Some(next) =
            skip_find_close_quoted(bytes, i, b).or_else(|| skip_paren_comment(bytes, start, i))
        {
            i = next;
            continue;
        }
        if b == open {
            depth += 1;
        } else if b == close {
            depth -= 1;
            if depth == 0 {
                return i;
            }
        }
        i += 1;
    }
    bytes.len()
}

/// Byte index of the `close` byte matching the `open` byte at `start`, honouring
/// quotes and backslash escapes. Returns `bytes.len()` when unbalanced.
fn find_close(bytes: &[u8], start: usize, open: u8, close: u8) -> usize {
    if open == b'(' && close == b')' {
        return find_close_paren(bytes, start);
    }
    find_close_simple(bytes, start, open, close)
}

pub(super) fn skip_backtick_pub(bytes: &[u8], start: usize) -> usize {
    skip_backtick(bytes, start)
}

pub(super) fn find_close_brace_pub(bytes: &[u8], start: usize, in_double: bool) -> usize {
    find_close_brace(bytes, start, in_double)
}

fn skip_backtick(bytes: &[u8], start: usize) -> usize {
    let mut i = start + 1;
    while let Some(&b) = bytes.get(i) {
        if b == b'\\' {
            i += 2;
            continue;
        }
        if b == b'`' {
            return i + 1;
        }
        i += 1;
    }
    bytes.len()
}

fn step_brace_inner(bytes: &[u8], i: usize, in_double: bool) -> Option<usize> {
    let b = *bytes.get(i)?;
    match b {
        b'\\' => Some(i + 2),
        b'\'' if !in_double => Some(skip_quoted(bytes, i, b'\'')),
        b'"' => Some(skip_quoted(bytes, i, b'"')),
        b'$' if !in_double && bytes.get(i + 1) == Some(&b'\'') => Some(skip_ansi(bytes, i + 1)),
        b'$' if bytes.get(i + 1) == Some(&b'(') => {
            Some(find_close(bytes, i + 1, b'(', b')').saturating_add(1))
        }
        b'`' => Some(skip_backtick(bytes, i)),
        _ => None,
    }
}

/// Byte index of the `}` closing a `${...}` opening at `start`.
/// Matches `quoting.rs`: only `${` increments nesting depth (not bare `{`),
/// and inside double quotes (`in_double`), `'` is literal (POSIX 2.2.3/2.6.2).
fn find_close_brace(bytes: &[u8], start: usize, in_double: bool) -> usize {
    let mut depth = 1usize;
    let mut i = start + 1;
    while let Some(&b) = bytes.get(i) {
        if let Some(next) = step_brace_inner(bytes, i, in_double) {
            i = next;
            continue;
        }
        if b == b'$' && bytes.get(i + 1) == Some(&b'{') {
            depth += 1;
            i += 2;
            continue;
        }
        if b == b'}' {
            depth -= 1;
            if depth == 0 {
                return i;
            }
        }
        i += 1;
    }
    bytes.len()
}

fn step_double_quoted(bytes: &[u8], i: usize) -> Option<usize> {
    let b = *bytes.get(i)?;
    if b == b'\\' {
        return Some(i + 2);
    }
    if b == b'$' && bytes.get(i + 1) == Some(&b'(') {
        return Some(find_close(bytes, i + 1, b'(', b')').saturating_add(1));
    }
    if b == b'$' && bytes.get(i + 1) == Some(&b'{') {
        return Some(find_close_brace(bytes, i + 1, true).saturating_add(1));
    }
    if b == b'`' {
        return Some(skip_backtick(bytes, i));
    }
    None
}

/// Byte index just past the closing `quote` byte. `"` honours `\` escapes and
/// nested `$(...)`/`${...}`/backticks; `'` does not (POSIX).
fn skip_quoted(bytes: &[u8], start: usize, quote: u8) -> usize {
    let mut i = start + 1;
    while let Some(&b) = bytes.get(i) {
        if quote == b'"' {
            if let Some(next) = step_double_quoted(bytes, i) {
                i = next;
                continue;
            }
        }
        if b == quote {
            return i + 1;
        }
        i += 1;
    }
    bytes.len()
}

/// Byte index just past the `'` that closes the `$'...'` whose `'` is at `start`.
fn skip_ansi(bytes: &[u8], start: usize) -> usize {
    let mut i = start + 1;
    while let Some(&b) = bytes.get(i) {
        match b {
            b'\\' => i += 2,
            b'\'' => return i + 1,
            _ => i += 1,
        }
    }
    bytes.len()
}

/// Leading variable name inside a `${ … }` body, ignoring a leading `#` or `!`.
/// `URL` for `URL`, `URL:-x`, `#URL`; `None` for `!*` or an empty body.
fn brace_var_name(body: &str) -> Option<&str> {
    let s = body
        .strip_prefix('#')
        .or_else(|| body.strip_prefix('!'))
        .unwrap_or(body);
    let end = s
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(s.len());
    if end == 0 {
        None
    } else {
        s.get(..end)
    }
}

/// `2` or `{fd}`, the descriptor that a redirection right after it opens.
fn is_descriptor(word: &[u8]) -> bool {
    let name = word
        .strip_prefix(b"{")
        .and_then(|rest| rest.strip_suffix(b"}"));
    match name {
        Some(name) => !name.is_empty() && name.iter().all(|b| is_name_byte(*b)),
        None => word.iter().all(u8::is_ascii_digit),
    }
}

/// `NAME` when `raw` starts with an unquoted assignment prefix: `NAME=`, `NAME+=`,
/// `NAME[1]=` or `NAME[1]+=`. A valid NAME contains no quote and no `$`, so
/// matching on `raw` is exact: `FOO=$X` -> `Some("FOO")`,
/// `myapp=myapp:$V` -> `Some("myapp")`, `-d'='` -> `None`, `"docker"` -> `None`.
pub(crate) fn assignment_name(raw: &str) -> Option<&str> {
    let (name, rest) = split_name(raw)?;
    let rest = match rest.strip_prefix('[') {
        Some(subscript) => after_subscript(subscript)?,
        None => rest,
    };
    let rest = rest.strip_prefix('+').unwrap_or(rest);
    rest.starts_with('=').then_some(name)
}

/// The variable name at the start of `raw`, and what follows it.
fn split_name(raw: &str) -> Option<(&str, &str)> {
    let end = raw.bytes().position(|b| !is_name_byte(b))?;
    let is_name = end > 0 && !raw.starts_with(|c: char| c.is_ascii_digit());
    is_name.then(|| raw.split_at(end))
}

/// What follows the `]` that closes a subscript. `text` starts after its `[`.
fn after_subscript(text: &str) -> Option<&str> {
    let mut depth = 1;
    for (at, byte) in text.bytes().enumerate() {
        match byte {
            b'[' => depth += 1,
            b']' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return text.get(at + 1..);
        }
    }
    None
}

/// `a[i`, the first word of `a[i + 1]=x`.
fn opens_subscript(raw: &str) -> bool {
    let subscript = split_name(raw).and_then(|(_, rest)| rest.strip_prefix('['));
    subscript.is_some_and(|text| after_subscript(text).is_none())
}

/// A wrapper's own option or numeric operand: `-E`, `5`, `30s`, `1.5m`.
/// Must reject command names: `ssh` -> strip trailing `h` -> `ss` -> not numeric.
fn is_wrapper_operand(lit: &str) -> bool {
    if lit.starts_with('-') {
        return true;
    }
    let core = match lit.as_bytes().last() {
        // A bare duration suffix: `30s`, `1.5m`, `2h`, `1d`.
        Some(b's' | b'm' | b'h' | b'd') => lit.get(..lit.len() - 1).unwrap_or(""),
        _ => lit,
    };
    !core.is_empty() && core.bytes().all(|c| c.is_ascii_digit() || c == b'.')
}

/// `/usr/bin/curl` -> `curl`.
fn basename(s: &str) -> &str {
    match s.rfind('/') {
        Some(p) => s.get(p + 1..).unwrap_or(s),
        None => s,
    }
}

// ===================================================================
// Role assignment
// ===================================================================

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Prefix,
    Args,
}

struct CmdState {
    name: Option<String>,
    words: Vec<ShellWord>,
    stage: Stage,
    wrappers: u8,
    redirect: bool,
    /// Inside the `[i + 1]` of an assignment
    subscript: bool,
}

fn can_precede_reserved(words: &[ShellWord]) -> bool {
    let mut saw_time = false;
    let mut time_phase: u8 = 0;
    for prev in words {
        if prev.role != WordRole::Reserved || prev.raw.contains(['\'', '"']) {
            return false;
        }
        if prev.literal == "time" && !saw_time {
            saw_time = true;
            time_phase = 1;
        } else if prev.literal == "-p" && time_phase == 1 {
            time_phase = 2;
        } else if (prev.literal == "--" && matches!(time_phase, 1 | 2))
            || CMD_START_KEYWORDS.contains(&prev.literal.as_str())
        {
            time_phase = 0;
        } else {
            return false;
        }
    }
    true
}

impl CmdState {
    fn new() -> Self {
        Self {
            name: None,
            words: Vec::new(),
            stage: Stage::Prefix,
            wrappers: 0,
            redirect: false,
            subscript: false,
        }
    }

    fn role_for(&mut self, w: &ShellWord) -> WordRole {
        if self.redirect {
            self.redirect = false;
            return WordRole::RedirectTarget;
        }
        if self.stage == Stage::Args {
            return self.role_after_name(w);
        }
        if self.is_assignment(&w.raw) {
            return WordRole::AssignPrefix;
        }
        let is_time_dashdash = w.literal == "--"
            && self.words.last().is_some_and(|p| {
                p.role == WordRole::Reserved && matches!(p.literal.as_str(), "time" | "-p")
            });
        if can_precede_reserved(&self.words)
            && w.expansions.is_empty()
            && !w.raw.contains(['\'', '"'])
            && (RESERVED_WORDS.contains(&w.literal.as_str()) || is_time_dashdash)
        {
            return WordRole::Reserved;
        }
        // `$sh_c 'docker version'`: the name is a variable, so it is unresolvable.
        if !w.expansions.is_empty() {
            return WordRole::CommandName;
        }
        if self.consume_wrapper(&w.literal) {
            return WordRole::Reserved;
        }
        WordRole::CommandName
    }

    /// An assignment before the command, or a part of one: `a[i + 1]=x` is three words.
    fn is_assignment(&mut self, raw: &str) -> bool {
        if self.subscript || opens_subscript(raw) {
            self.subscript = !raw.contains("]=") && !raw.contains("]+=");
            return true;
        }
        assignment_name(raw).is_some()
    }

    /// The `{` of `function f {` and the `if` of `coproc c if` open a block: the next
    /// word is a command. Any other word after the name of the command is its argument.
    fn role_after_name(&mut self, w: &ShellWord) -> WordRole {
        let opens = |w: &ShellWord| BLOCK_STARTS.contains(&w.raw.as_str());
        let names_block = |w: &ShellWord| matches!(w.raw.as_str(), "function" | "coproc");
        let is_block = match self.words.as_slice() {
            [.., keyword, _] => {
                opens(w) && keyword.role == WordRole::Reserved && names_block(keyword)
            }
            _ => false,
        };
        if !is_block {
            return WordRole::Argument;
        }
        self.stage = Stage::Prefix;
        self.name = None;
        WordRole::Reserved
    }

    /// `wrappers > 0` gates the operand rule deliberately: without it a numbered
    /// documentation line (`  18 kubectl set image …`) would treat `18` as an
    /// operand and promote `kubectl` to the command name.
    fn consume_wrapper(&mut self, lit: &str) -> bool {
        if self.wrappers >= MAX_WRAPPER_SKIP {
            return false;
        }
        let hit = (self.wrappers > 0 && is_wrapper_operand(lit))
            || WRAPPER_COMMANDS.contains(&basename(lit));
        if hit {
            self.wrappers += 1;
        }
        hit
    }

    fn push_word(&mut self, mut w: ShellWord) {
        w.role = self.role_for(&w);
        if w.role == WordRole::CommandName {
            self.name = command_name_of(&w);
            self.stage = Stage::Args;
        } else if w.role == WordRole::Reserved && w.literal == "[[" {
            self.stage = Stage::Args;
        }
        self.words.push(w);
    }

    fn finish(&mut self, out: &mut Vec<SimpleCommand>) {
        if !self.words.is_empty() {
            out.push(SimpleCommand {
                name: self.name.take(),
                words: std::mem::take(&mut self.words),
            });
        }
        *self = CmdState::new();
    }
}

fn command_name_of(w: &ShellWord) -> Option<String> {
    if w.expansions.is_empty() {
        Some(basename(&w.literal).to_string())
    } else {
        None
    }
}

/// PMAT-257 / GH-309: `w.end` can run one byte past `text.len()`. An
/// unterminated `$( … )` / `${ … }` / `` ` … ` `` — which is exactly what a
/// *physical line* sees when the construct continues onto the next line —
/// makes `find_close` (or the backtick scanner) fall back to `bytes.len()`,
/// and the lexer's `self.i = end + 1` then overruns by one. Before this fix
/// `to_shell_word` sliced `text.get(w.start..w.end)` with that overrun
/// `w.end`, which is out of bounds for a `str` and silently produced `""` via
/// `unwrap_or("")` — so `raw` lost the `NAME=` prefix that
/// `assignment_name` needs, and the word fell through to `CommandName`
/// instead of `AssignPrefix`. Clamping to `text.len()` here (this module's
/// stated invariant: "every slice through `str::get(..)`") is the single
/// place that fixes every caller at once, without touching `find_close` or
/// the three lexer call sites that each independently choose to fall back to
/// `bytes.len()` on purpose (documented as total/panic-free above).
fn to_shell_word(text: &str, base: usize, w: &RawWord) -> ShellWord {
    let end = w.end.min(text.len());
    ShellWord {
        col: base + w.start + 1,
        raw: text.get(w.start..end).unwrap_or("").to_string(),
        literal: String::from_utf8_lossy(&w.literal).into_owned(),
        role: WordRole::Argument,
        expansions: w.expansions.clone(),
        substitutions: w.substitutions.clone(),
    }
}

/// True for a fully literal `-exec` / `-execdir` / `-ok` / `-okdir` predicate.
pub(crate) fn is_exec_predicate(w: &ShellWord) -> bool {
    w.expansions.is_empty() && EXEC_PREDICATES.contains(&w.literal.as_str())
}

/// True for a fully literal short-option cluster ending in `c`: `-c`, `-ec`, `-xc`.
fn is_dash_c(w: &ShellWord) -> bool {
    w.expansions.is_empty()
        && w.literal.starts_with('-')
        && !w.literal.starts_with("--")
        && w.literal.ends_with('c')
        && w.literal.len() >= 2
}

#[derive(Default)]
struct BuildFlags {
    in_double_bracket: bool,
    array_depth: u32,
}

fn is_array_open_tok(text: &str, toks: &[Tok], k: usize, b: u8, pos: usize) -> bool {
    b == b'('
        && k > 0
        && matches!(
            toks.get(k - 1),
            Some(Tok::Word(w)) if w.end == pos && text.get(w.start..w.end).is_some_and(|s| s.ends_with('='))
        )
}

fn step_build_sep(
    text: &str,
    toks: &[Tok],
    k: usize,
    (b, pos): (u8, usize),
    st: &mut CmdState,
    flags: &mut BuildFlags,
) -> bool {
    if flags.in_double_bracket && b != b';' {
        return true;
    }
    flags.in_double_bracket = false;
    if flags.array_depth == 0 && is_array_open_tok(text, toks, k, b, pos) {
        flags.array_depth = 1;
        st.stage = Stage::Args;
        return true;
    }
    if flags.array_depth > 0 {
        flags.array_depth = match b {
            b'(' => flags.array_depth + 1,
            b')' => flags.array_depth - 1,
            _ => flags.array_depth,
        };
        if flags.array_depth == 0 && st.name.is_none() {
            st.stage = Stage::Prefix;
        }
        return true;
    }
    false
}

fn step_build_word(
    word: ShellWord,
    st: &mut CmdState,
    flags: &mut BuildFlags,
    exec_host: &mut bool,
    out: &mut Vec<SimpleCommand>,
) {
    let uncont = word.raw.replace("\\\r\n", "").replace("\\\n", "");
    if flags.in_double_bracket {
        flags.in_double_bracket = uncont != "]]";
        st.push_word(word);
        return;
    }
    let split = flags.array_depth == 0 && *exec_host && is_exec_predicate(&word);
    let opens_db = flags.array_depth == 0 && uncont == "[[";
    st.push_word(word);
    if opens_db
        && st
            .words
            .last()
            .is_some_and(|lw| lw.role == WordRole::Reserved && lw.literal == "[[")
    {
        flags.in_double_bracket = true;
    }
    *exec_host |= st.name.as_deref().is_some_and(|n| EXEC_HOSTS.contains(&n));
    if split {
        // The predicate ends this command; the next word is a name.
        st.finish(out);
    }
}

fn build_commands(text: &str, base: usize, toks: &[Tok], out: &mut Vec<SimpleCommand>) {
    let mut st = CmdState::new();
    // Sticky for the whole pipeline stage so `-exec a \; -exec b \;` both split.
    let mut exec_host = false;
    let mut flags = BuildFlags::default();
    for (k, tok) in toks.iter().enumerate() {
        match tok {
            Tok::Sep(b, pos) => {
                if step_build_sep(text, toks, k, (*b, *pos), &mut st, &mut flags) {
                    continue;
                }
                st.finish(out);
                exec_host = false;
            }
            Tok::Redir(..) => st.redirect = true,
            Tok::Word(w) => {
                let word = to_shell_word(text, base, w);
                step_build_word(word, &mut st, &mut flags, &mut exec_host, out);
            }
        }
    }
    st.finish(out);
}

/// The command hiding in a `sh -c` script operand that glues literal text to an
/// unquoted expansion: `sh -c 'curl '$URL`. At run time the inner shell receives
/// `curl <value of $URL>` and word-splits *and re-parses* it, which is the whole
/// injection — so the literal names the command and the expansion is its
/// argument text.
///
/// Returns `None` for the two shapes that must stay silent:
/// * `sh -c 'docker version'` — nothing unquoted, so nothing to report;
/// * `sh -c "$SCRIPT"` / `sh -c $CMD` — no literal prefix, so the command name is
///   unresolvable, exactly the GH-229 dispatcher rule.
fn script_operand(cmd: &SimpleCommand) -> Option<SimpleCommand> {
    if !SHELL_COMMANDS.contains(&cmd.name.as_deref()?) {
        return None;
    }
    let mut rest = cmd.words.iter().skip_while(|w| !is_dash_c(w));
    rest.next()?;
    let operand = rest.next()?;
    if operand.expansions.iter().all(|e| e.quoted) {
        return None;
    }
    let name = basename(operand.literal.split_whitespace().next()?).to_string();
    Some(SimpleCommand {
        name: Some(name),
        words: vec![ShellWord {
            role: WordRole::Argument,
            ..operand.clone()
        }],
    })
}

/// Append the synthetic inner command of every `sh -c <script>` in `out[from..]`.
fn append_script_operands(out: &mut Vec<SimpleCommand>, from: usize) {
    let extra: Vec<SimpleCommand> = out
        .get(from..)
        .unwrap_or(&[])
        .iter()
        .filter_map(script_operand)
        .collect();
    out.extend(extra);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmd_names(line: &str) -> Vec<Option<String>> {
        simple_commands(line).into_iter().map(|c| c.name).collect()
    }

    fn all_expansions(line: &str) -> Vec<Expansion> {
        simple_commands(line)
            .into_iter()
            .flat_map(|c| c.words.into_iter().flat_map(|w| w.expansions))
            .collect()
    }

    fn head_of(line: &str) -> Option<String> {
        head_word(&simple_commands(line)[0])
    }

    #[test]
    fn test_SW_526_head_word_is_the_literal_first_word() {
        assert_eq!(head_of("ssh h"), Some("ssh".into()));
        assert_eq!(head_of("/usr/bin/ssh h"), Some("ssh".into()));
        assert_eq!(head_of("\tssh\th"), Some("ssh".into()));
        assert_eq!(head_of("'ssh'  h"), Some("ssh".into()));
    }

    #[test]
    fn test_SW_526_head_word_skips_prefix_reserved_and_redirect() {
        assert_eq!(head_of("A=1 B=2 ssh h"), Some("ssh".into()));
        assert_eq!(head_of("if ssh h"), Some("ssh".into()));
        assert_eq!(head_of("! ssh h"), Some("ssh".into()));
        assert_eq!(head_of("> out ssh h"), Some("ssh".into()));
    }

    #[test]
    fn test_SW_526_head_word_does_not_see_through_wrappers() {
        assert_eq!(head_of("nohup ssh h"), Some("nohup".into()));
        assert_eq!(head_of("env ssh h"), Some("env".into()));
    }

    #[test]
    fn test_SW_526_head_word_is_none_when_not_literal() {
        assert_eq!(head_of("$cmd h"), None);
        assert_eq!(head_of("${cmd}x h"), None);
        assert_eq!(head_of("$(which ssh) h"), None);
        assert_eq!(head_of("A=1"), None);
    }
    #[test]
    fn test_SW_001_words_and_columns() {
        let cmds = simple_commands("curl -sSfL $u");
        assert_eq!(cmds.len(), 1);
        let cols: Vec<usize> = cmds[0].words.iter().map(|w| w.col).collect();
        assert_eq!(cols, vec![1, 6, 12]);
        assert_eq!(cmds[0].name.as_deref(), Some("curl"));
    }

    #[test]
    fn test_SW_002_single_quotes_join_into_one_word() {
        let cmds = simple_commands("cut -d' ' -f1");
        assert_eq!(cmds[0].words.len(), 3);
        assert_eq!(cmds[0].words[1].literal, "-d ");
        assert_eq!(cmds[0].words[1].raw, "-d' '");
    }

    #[test]
    fn test_SW_003_adjacent_quoting_concatenates() {
        let cmds = simple_commands(r#"curl pre"$url"post"#);
        assert_eq!(cmds[0].words.len(), 2);
        let w = &cmds[0].words[1];
        assert_eq!(w.literal, "prepost");
        assert_eq!(w.expansions.len(), 1);
        assert!(w.expansions[0].quoted);
    }

    #[test]
    fn test_SW_004_cmdsub_yields_two_commands() {
        let names = cmd_names(r#"x="$(curl $u | cut -f1)""#);
        assert!(names.contains(&Some("curl".to_string())));
        assert!(names.contains(&Some("cut".to_string())));
    }

    #[test]
    fn test_SW_005_cmdsub_columns_are_absolute() {
        let e = all_expansions(r#"x="$(curl $u)""#);
        assert_eq!(e.len(), 1);
        assert_eq!((e[0].col, e[0].end_col), (11, 13));
        assert_eq!(e[0].text, "$u");
    }

    #[test]
    fn test_SW_006_cmdsub_resets_quoting() {
        let quoted = all_expansions(r#"x="$(curl "$u")""#);
        assert_eq!(quoted.len(), 1);
        assert!(quoted[0].quoted, "inner \"$u\" is quoted at its own level");

        let bare = all_expansions(r#"x="$(curl $u)""#);
        assert_eq!(bare.len(), 1);
        assert!(!bare[0].quoted, "outer quote must not leak into the sub");
    }

    #[test]
    fn test_SW_007_nested_cmdsub() {
        let names = cmd_names("a=$(echo $(curl $u))");
        assert!(names.contains(&Some("echo".to_string())));
        assert!(names.contains(&Some("curl".to_string())));
    }

    #[test]
    fn test_SW_008_roles_assignment_name_argument() {
        let cmds = simple_commands("FOO=1 curl -s $U");
        assert_eq!(cmds.len(), 1);
        let roles: Vec<WordRole> = cmds[0].words.iter().map(|w| w.role).collect();
        assert_eq!(
            roles,
            vec![
                WordRole::AssignPrefix,
                WordRole::CommandName,
                WordRole::Argument,
                WordRole::Argument
            ]
        );
        assert_eq!(cmds[0].name.as_deref(), Some("curl"));
    }

    #[test]
    fn test_SW_009_wrapper_chain_sudo_env_timeout() {
        assert_eq!(
            simple_commands("sudo env timeout 30s curl $U")[0]
                .name
                .as_deref(),
            Some("curl")
        );
        // Beyond MAX_WRAPPER_SKIP the chain stops resolving rather than looping.
        let many = "sudo -a -b -c -d -e -f -g -h -i curl $U";
        assert_ne!(simple_commands(many)[0].name.as_deref(), Some("curl"));
    }

    #[test]
    fn test_SW_010_redirect_target_role() {
        let cmds = simple_commands("curl $A > $B");
        let roles: Vec<WordRole> = cmds[0].words.iter().map(|w| w.role).collect();
        assert_eq!(
            roles,
            vec![
                WordRole::CommandName,
                WordRole::Argument,
                WordRole::RedirectTarget
            ]
        );
    }

    /// GH-1382: the parts of a redirection operator are no words, and a command
    /// goes on after them.
    #[test]
    fn test_SW_1382_redirection_operators_end_no_command() {
        for (line, words) in [
            (">&2 echo a", "echo a"),
            ("2>&1 cat f", "cat f"),
            ("2>/dev/null rm f", "rm f"),
            ("cat f 2>&1 g", "cat f g"),
            ("cat <&3 g", "cat g"),
            ("cat 3<&- g", "cat g"),
            ("echo a >|f b", "echo a b"),
            ("echo a>f b", "echo a b"),
            ("echo 2 >f b", "echo 2 b"),
            ("echo a2>f b", "echo a2 b"),
            ("cat <<- E f", "cat f"),
            ("cat <<-\tE f", "cat f"),
            ("<<- E cat f", "cat f"),
            ("cat <<-E f", "cat f"),
            ("cat <<<- f", "cat f"),
            ("cat <<< - f", "cat f"),
            ("cat <<E - f", "cat - f"),
        ] {
            let cmds = simple_commands(line);
            assert_eq!(cmds.len(), 1, "{line}");
            let found: Vec<&str> = cmds[0]
                .words
                .iter()
                .filter(|w| w.role != WordRole::RedirectTarget)
                .map(|w| w.raw.as_str())
                .collect();
            assert_eq!(found.join(" "), words, "{line}");
        }
        assert_eq!(cmd_names("a & b"), cmd_names("a | b"));
        assert_eq!(simple_commands("cat <(break) >(sort) x").len(), 4);
    }

    /// GH-1382: every form of an assignment before a command, and `{fd}>`, leave
    /// the next word the name of the command. A block can have a name before it.
    #[test]
    fn test_SW_1382_the_command_after_a_prefix_has_the_name() {
        for line in [
            "x=1 rm f",
            "x+=1 rm f",
            "a[0]=1 rm f",
            "a[$i]+=1 rm f",
            "a[b[1]]=1 rm f",
            "a[i + 1]=1 rm f",
            "a[$i - 1]+=1 x=2 rm f",
            "a[\"x y\"]=1 rm f",
            "{fd}>/dev/null rm f",
            "{fd}<&- rm f",
            "builtin rm f",
            "\\builtin rm f",
            "builtin -- rm f",
            "function f { rm f",
            "coproc c { rm f",
            "coproc c if rm f",
            "coproc c while rm f",
            "function f if rm f",
        ] {
            let cmds = simple_commands(line);
            assert_eq!(cmds.len(), 1, "{line}");
            assert_eq!(cmds[0].name.as_deref(), Some("rm"), "{line}");
            let last = cmds[0].words.last().map(|w| w.role);
            assert_eq!(last, Some(WordRole::Argument), "{line}");
        }
        for (line, name) in [
            ("a[0] rm", "a[0]"),
            ("echo a[i + 1]=1 rm", "echo"),
            ("echo {fd}>f rm", "echo"),
            ("echo { rm f", "echo"),
            ("echo if rm f", "echo"),
            ("coproc c rm f", "c"),
            ("coproc c a if rm f", "c"),
            ("echo function f { rm f", "echo"),
            ("x{fd}>f rm", "x{fd}"),
            ("{}>f rm", "{}"),
            ("1a+=1 rm", "1a+=1"),
        ] {
            let cmds = simple_commands(line);
            assert_eq!(cmds[0].name.as_deref(), Some(name), "{line}");
        }
    }

    #[test]
    fn test_SW_011_unbalanced_paren_returns_end_of_line() {
        let b = b"$(abc";
        assert_eq!(find_close(b, 1, b'(', b')'), b.len());
        // And the whole scan still terminates and finds the inner command.
        assert!(cmd_names("x=$(curl $u").contains(&Some("curl".to_string())));
    }

    #[test]
    fn test_SW_012_find_close_ignores_parens_inside_quotes() {
        let b = b"$(echo \"(\")";
        assert_eq!(find_close(b, 1, b'(', b')'), b.len() - 1);
    }

    #[test]
    fn test_SW_013_brace_var_name_strips_hash_and_modifiers() {
        assert_eq!(brace_var_name("a"), Some("a"));
        assert_eq!(brace_var_name("#a"), Some("a"));
        assert_eq!(brace_var_name("a:-b"), Some("a"));
        assert_eq!(brace_var_name("a##*/"), Some("a"));
        assert_eq!(brace_var_name(""), None);
        assert_eq!(brace_var_name("!*"), None);
    }

    #[test]
    fn test_SW_014_assignment_name_rejects_quoted_and_dashed() {
        assert_eq!(assignment_name("FOO=$X"), Some("FOO"));
        assert_eq!(assignment_name("myapp=myapp:$V"), Some("myapp"));
        assert_eq!(assignment_name("_x=1"), Some("_x"));
        assert_eq!(assignment_name("-d'='"), None);
        assert_eq!(assignment_name("\"docker\""), None);
        assert_eq!(assignment_name("18"), None);
        assert_eq!(assignment_name("curl"), None);
    }

    #[test]
    fn test_SW_015_is_wrapper_operand_rejects_command_names() {
        assert!(is_wrapper_operand("-E"));
        assert!(is_wrapper_operand("5"));
        assert!(is_wrapper_operand("30s"));
        assert!(is_wrapper_operand("1.5m"));
        for name in ["ssh", "scp", "sh", "dd", "curl", "git"] {
            assert!(!is_wrapper_operand(name), "{} must not be an operand", name);
        }
    }

    #[test]
    fn test_SW_016_multibyte_columns_are_byte_offsets() {
        let line = "curl é$U";
        let e = all_expansions(line);
        assert_eq!(e.len(), 1);
        // 'é' is 2 bytes, so `$` is at byte column 8, not char column 7.
        assert_eq!(e[0].col, 8);
        assert!(line.is_char_boundary(e[0].col - 1));
        assert!(line.is_char_boundary(e[0].end_col - 1));
    }

    #[test]
    fn test_SW_017_comment_stops_the_scan() {
        let names = cmd_names("curl $a # docker run $b");
        assert_eq!(names, vec![Some("curl".to_string())]);
    }

    #[test]
    fn test_SW_018_braced_expansion_text_is_verbatim() {
        let e = all_expansions("curl ${URL:-https://d}");
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].text, "${URL:-https://d}");
        assert_eq!(e[0].name, "URL");
        assert!(e[0].braced);
    }

    #[test]
    fn test_SW_019_deep_nesting_is_bounded_and_terminates() {
        let s = format!("curl {}$u{}", "$(".repeat(200), ")".repeat(200));
        let cmds = simple_commands(&s);
        assert!(cmds.len() <= MAX_SUB_DEPTH as usize + 2);
    }

    #[test]
    fn test_SW_020_arithmetic_is_not_an_expansion() {
        assert!(all_expansions("curl $(( x + $y ))").is_empty());
    }

    // ================================================================
    // GH-228 adversarial review: commands reached through `eval`,
    // `find -exec` and `sh -c` must still resolve to a command name.
    // ================================================================

    /// Helper: the role of the word carrying `$name` in the command called `cmd`.
    fn role_of(line: &str, cmd: &str, name: &str) -> Option<WordRole> {
        simple_commands(line)
            .into_iter()
            .filter(|c| c.name.as_deref() == Some(cmd))
            .flat_map(|c| c.words)
            .find(|w| w.expansions.iter().any(|e| e.name == name))
            .map(|w| w.role)
    }

    #[test]
    fn test_GH228_eval_is_a_wrapper_like_every_other_prefix() {
        assert_eq!(cmd_names("eval curl $URL")[0].as_deref(), Some("curl"));
        assert_eq!(
            cmd_names("eval ssh $HOST uptime")[0].as_deref(),
            Some("ssh")
        );
        // Chained with the other wrappers.
        assert_eq!(
            cmd_names("sudo eval timeout 5 curl $U")[0].as_deref(),
            Some("curl")
        );
        assert_eq!(
            role_of("eval curl $URL", "curl", "URL"),
            Some(WordRole::Argument)
        );
    }

    #[test]
    fn test_GH228_eval_of_a_variable_stays_unresolvable() {
        // GH-229 invariant: `eval "$cmd"` has no literal command name.
        assert_eq!(cmd_names(r#"eval "$cmd""#), vec![None]);
        assert_eq!(cmd_names("eval $CMD"), vec![None]);
    }

    #[test]
    fn test_GH228_find_exec_starts_a_new_command() {
        let names = cmd_names(r"find . -exec curl $URL {} \;");
        assert_eq!(names[0].as_deref(), Some("find"));
        assert!(names.contains(&Some("curl".to_string())));
        assert_eq!(
            role_of(r"find . -exec curl $URL {} \;", "curl", "URL"),
            Some(WordRole::Argument)
        );
    }

    #[test]
    fn test_GH228_find_exec_repeats_and_variants() {
        for pred in ["-exec", "-execdir", "-ok", "-okdir"] {
            let line = format!(r"find . {} wget $U {{}} \;", pred);
            assert!(
                cmd_names(&line).contains(&Some("wget".to_string())),
                "{} must start a command",
                pred
            );
        }
        // The second `-exec` still splits even though the open command is `grep`.
        let two = r"find . -exec grep -l x {} \; -exec curl $U {} \;";
        assert!(cmd_names(two).contains(&Some("curl".to_string())));
    }

    #[test]
    fn test_GH228_exec_predicate_only_splits_under_find() {
        // `-exec` is not a find predicate here, so `curl` stays an argument.
        let names = cmd_names("mytool -exec curl $U");
        assert_eq!(names, vec![Some("mytool".to_string())]);
    }

    #[test]
    fn test_GH228_shell_dash_c_script_operand_resolves() {
        let names = cmd_names("sh -c 'curl '$URL");
        assert_eq!(names[0].as_deref(), Some("sh"));
        assert!(names.contains(&Some("curl".to_string())));
        assert_eq!(
            role_of("sh -c 'curl '$URL", "curl", "URL"),
            Some(WordRole::Argument)
        );
        // Option clusters and other shells.
        assert!(cmd_names("bash -ec 'ssh '$H").contains(&Some("ssh".to_string())));
        assert!(cmd_names("busybox sh -c 'wget '$U").contains(&Some("wget".to_string())));
    }

    #[test]
    fn test_GH228_shell_dash_c_without_unquoted_expansion_is_silent() {
        // GH-229's dispatcher shape: nothing unquoted, so no synthetic command.
        assert_eq!(cmd_names("sh -c 'docker version'"), vec![Some("sh".into())]);
        // Quoted expansion inside the script: nothing splits, nothing to report.
        assert_eq!(cmd_names(r#"sh -c "curl $URL""#), vec![Some("sh".into())]);
        // No literal prefix -> unresolvable command name, same as `$sh_c …`.
        assert_eq!(cmd_names(r#"sh -c "$SCRIPT""#), vec![Some("sh".into())]);
        assert_eq!(cmd_names("sh -c $CMD"), vec![Some("sh".into())]);
    }

    #[test]
    fn test_GH228_shell_dash_c_operand_columns_are_absolute() {
        let e = all_expansions("sh -c 'curl '$URL");
        // The operand's expansion is reported once per command it belongs to,
        // but every copy keeps the same absolute byte column.
        assert!(!e.is_empty());
        for x in &e {
            assert_eq!((x.col, x.end_col), (14, 18));
        }
    }

    #[test]
    fn test_wrapper_command_does_not_classify_reserved_brace() {
        for src in [
            "{\n  command -v } >/dev/null || true\n  echo ok\n} | sh\n",
            "{\n  time command -v } >/dev/null 2>&1 || true\n  echo ok\n} | sh\n",
            "{\n  A=1 } 2>/dev/null || true\n  echo ok\n} | sh\n",
            "{\n  [[ } ]]\n  echo ok\n} | sh\n",
            "{\n  [[ 1 && } ]]\n  echo ok\n} | sh\n",
            "{\n  [[ ( } ) ]]\n  echo ok\n} | sh\n",
            "{\n  a=( } )\n  echo ok\n} | sh\n",
            "{\n  function f case a in\n  a) :;;\n  esac\n  echo ok\n} | sh\n",
            "{\n  'time' } 2>/dev/null || true\n  echo ok\n} | sh\n",
            "{\n  time -p -p } 2>/dev/null || true\n  echo ok\n} | sh\n",
            "{\n  time case a in a) :;; esac\n  echo ok\n} | sh\n",
        ] {
            let script = Script::new(src);
            let echo = script
                .code()
                .find(|c| c.is_named("echo"))
                .expect("echo command present");
            assert!(
                !echo.blocks.is_empty(),
                "must not pop enclosing {{ block in:\n{src}"
            );
        }
        let cond = Script::new("if [[ \"$x\" == foo ]]; then echo ok; fi\n");
        let cond_cmd = cond.code().next().expect("cond command present");
        assert!(
            cond_cmd
                .words()
                .iter()
                .find(|w| w.raw == "\"$x\"")
                .is_some_and(|w| w.role == WordRole::Argument),
            "words inside [[ ... ]] must be Argument, not CommandName"
        );
        for src in ["time {\n  echo ok\n}\n", "time -p {\n  echo ok\n}\n"] {
            let script = Script::new(src);
            let echo = script
                .code()
                .find(|c| c.is_named("echo"))
                .expect("echo command present");
            assert!(
                !echo.blocks.is_empty(),
                "time {{ ... }} must still open a block in:\n{src}"
            );
        }
        let locale = simple_commands("$\"exec\" $\"-v\" $\"set\"");
        assert_eq!(locale[0].words[0].literal, "exec");
        assert_eq!(locale[0].words[1].literal, "-v");
        assert_eq!(locale[0].words[2].literal, "set");
    }
}

/// PMAT-250 (contracts/linter-lexer-context-v1.yaml F-SW-PMAT250-*): command
/// substitutions ($( ), nested $( $( ) ), backticks, including inside double
/// quotes) become their own `Expansion` kind on `ShellWord::substitutions`,
/// so a rule needing their position no longer needs a private scanner.
#[cfg(test)]
mod tests_pmat250 {
    use super::*;

    fn subs(line: &str) -> Vec<Expansion> {
        simple_commands(line)
            .into_iter()
            .flat_map(|c| c.words.into_iter().flat_map(|w| w.substitutions))
            .collect()
    }

    #[test]
    fn test_PMAT255_pmat250_command_substitution_is_an_expansion() {
        // Plain `$(...)`.
        let e = subs("echo $(date)");
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].text, "$(date)");
        assert!(!e[0].quoted);
        assert_eq!(
            e[0].kind,
            ExpansionKind::CommandSubstitution { backtick: false }
        );

        // Backtick form.
        let e = subs("echo `date`");
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].text, "`date`");
        assert_eq!(
            e[0].kind,
            ExpansionKind::CommandSubstitution { backtick: true }
        );
    }

    #[test]
    fn test_PMAT255_pmat250_nested_command_substitution_each_get_an_entry() {
        // The outer word carries the outer marker; `simple_commands` also
        // recurses into the body as its own command, whose own word carries
        // the inner marker - so collecting over every command's words finds
        // both, exactly mirroring how SC2046 already expected two offences.
        let e = subs("echo $(echo $(date))");
        assert_eq!(e.len(), 2);
        assert!(e.iter().any(|x| x.text == "$(echo $(date))"));
        assert!(e.iter().any(|x| x.text == "$(date)"));
    }

    #[test]
    fn test_PMAT255_pmat250_quoted_inside_double_quotes() {
        let e = subs(r#"echo "$(date)""#);
        assert_eq!(e.len(), 1);
        assert!(e[0].quoted, "a $(...) inside \"...\" is itself quoted");

        // The unquoted twin stays unquoted.
        let e = subs("echo $(date)");
        assert!(!e[0].quoted);
    }

    #[test]
    fn test_PMAT255_pmat250_arithmetic_expansion_is_not_a_substitution() {
        // $(( ... )) must stay excluded, same as the pre-existing $NAME rule.
        assert!(subs("echo $((x + 1))").is_empty());
    }

    #[test]
    fn test_PMAT255_pmat250_variable_expansions_are_unaffected() {
        // The pre-existing `expansions` field must still carry only $NAME /
        // ${NAME}, never a command-substitution marker.
        let cmds = simple_commands("echo $(date) $USER");
        let word = &cmds[0].words[1];
        assert_eq!(word.substitutions.len(), 1);
        assert_eq!(word.expansions.len(), 0);
        let user_word = &cmds[0].words[2];
        assert_eq!(user_word.expansions.len(), 1);
        assert_eq!(user_word.expansions[0].name, "USER");
        assert_eq!(user_word.substitutions.len(), 0);
    }
}

#[cfg(kani)]
mod kani_proofs {
    use super::*;

    /// linter-lexer-context-v1 "the quoting scanner is total - it never panics on arbitrary input up to the
    /// bound": for every byte string of up to 6 bytes, every start inside it and every quote/bracket choice,
    /// `skip_quoted` and `find_close` return a position past `start` and no further than the end of the input
    /// (`find_close` returns the end when unbalanced, otherwise the index of the closing byte).
    #[kani::proof]
    #[kani::unwind(9)]
    fn verify_quote_scanners_stay_inside_the_input() {
        let buf: [u8; 6] = kani::any();
        let len: usize = kani::any();
        kani::assume(len <= buf.len());
        let bytes = &buf[..len];
        let start: usize = kani::any();
        kani::assume(start < len);
        let quote: u8 = kani::any();
        kani::assume(quote == b'\'' || quote == b'"');

        let after = skip_quoted(bytes, start, quote);
        assert!(after > start && after <= len);

        let close = find_close(bytes, start, b'(', b')');
        assert!(close > start && close <= len);
        if close < len {
            assert!(bytes[close] == b')');
        }
    }

    /// linter-lexer-context-v1 "an escaped special inside double quotes is classified literal": in
    /// `"\""` the backslash protects the inner quote, so the scanner steps over it and stops after the final
    /// quote; in `'\'` a backslash is an ordinary byte and the second quote closes the string.
    #[kani::proof]
    fn verify_escaped_quote_in_double_quotes_is_literal() {
        let dq = *b"\"\\\"\"";
        assert!(skip_quoted(&dq, 0, b'"') == 4);
        let sq = *b"'\\'";
        assert!(skip_quoted(&sq, 0, b'\'') == 3);
        let other: u8 = kani::any();
        kani::assume(other != b'"' && other != b'\\');
        let body = [b'"', b'\\', other, b'"'];
        assert!(skip_quoted(&body, 0, b'"') == 4);
    }
}
