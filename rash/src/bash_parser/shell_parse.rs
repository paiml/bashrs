//! Recursive-descent parser for the command structure of POSIX/bash scripts.
//!
//! It models exactly what can run a command. Anything it recognises but does
//! not model (`((`, `{fd}>`, extglob, ...) is an `Unparsed` error, never a
//! silent skip: the caller must treat the whole input as unparsed.

use super::shell_ast::*;
use super::shell_wrap;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

mod cond;
#[cfg(test)]
mod cond_tests;
mod operand;
mod pattern;
mod split_token;
use operand::Text;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use pattern::parse_for_format;

pub type R<T> = Result<T, Unparsed>;

const CLOSERS: [&str; 7] = ["then", "else", "elif", "fi", "do", "done", "esac"];
const DECLS: [&str; 5] = ["declare", "local", "typeset", "readonly", "export"];
const COMPOUND_WORDS: [&str; 8] = [
    "if", "while", "until", "for", "select", "case", "[[", "function",
];

struct Pending {
    delim: String,
    strip: bool,
    expand: bool,
    slot: Shared<Option<HeredocBody>>,
}

/// Syntax the tree has no place for, which only bash runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BashOnly {
    pub line: usize,
    pub what: &'static str,
}

/// A `<<<` operator that has a place for its body.
struct Placed {
    at: Rc<Cell<BodyAt>>,
    /// The line of the backquotes around it. Their text is parsed again on its
    /// own, so a mark on the operator would be lost.
    backquotes: Option<usize>,
}

pub struct Parser {
    s: Vec<char>,
    i: usize,
    line: usize,
    pending: Vec<Pending>,
    /// `<<<` operators whose here-document body has no place yet
    here_strings: Vec<Rc<Cell<BodyAt>>>,
    /// The `<<<` operators that have a place for their body.
    placed: Vec<Placed>,
    bash_only: Vec<BashOnly>,
    /// Offset of `s` in the whole script, for here-document bodies
    base: usize,
    /// In the text of a here-document, where `$'...'` is not a string
    heredoc: bool,
    /// In the text of a string for `eval` or `sh -c`, where a name can hold a value
    in_string: bool,
    /// Where bash and sh read the same text differently, read it as sh does
    sh: bool,
    /// Read `@(a|b)` as a word, and not as an error
    patterns: bool,
    /// In a word of `[[ ]]`, where a pattern is read as several words, as
    /// `purify` expects
    in_test: bool,
    /// How many commands, `${...}` and arithmetic expressions we are inside
    nesting: usize,
    /// How many levels the tree has below the command being read
    height: usize,
    /// Where text that looks like arithmetic turned out to be a command. Without
    /// this, each `$((` inside another one would double the work.
    not_arith: HashSet<usize>,
}

/// More than any real script has, and few enough for a debug build on the 2 MB
/// stack of a test thread.
const MAX_NESTING: usize = 50;

/// The same for the tree, where each `&&` or `||` of a chain adds a level.
const MAX_HEIGHT: usize = 300;

fn is_name(s: &str) -> bool {
    let mut it = s.chars();
    matches!(it.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
        && it.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

impl Parser {
    pub fn new(src: &str, first_line: usize) -> Self {
        Parser {
            s: src.chars().collect(),
            i: 0,
            line: first_line,
            pending: Vec::new(),
            here_strings: Vec::new(),
            placed: Vec::new(),
            bash_only: Vec::new(),
            base: 0,
            heredoc: false,
            in_string: false,
            sh: false,
            patterns: false,
            in_test: false,
            nesting: 0,
            height: 0,
            not_arith: HashSet::new(),
        }
    }

    /// For the text of a string that holds code
    pub(super) fn of_string(text: &str, first_line: usize) -> Self {
        Parser {
            in_string: true,
            ..Self::new(text, first_line)
        }
    }

    fn span(&self, start: usize) -> Span {
        Span {
            start: self.base + start,
            end: self.base + self.i,
        }
    }

    /// Gives the `<<<` operators from number `from` on the place we are at.
    fn place_here_strings(&mut self, from: usize, needs_newline: bool) {
        let at = self.base + self.i;
        for slot in self.here_strings.drain(from..) {
            let split = slot.get().split;
            slot.set(BodyAt {
                at,
                needs_newline,
                split,
            });
            self.placed.push(Placed {
                at: slot,
                backquotes: None,
            });
        }
    }

    /// Marks the `<<<` operators whose body some shells would not find because
    /// of the `$( )` that ends here. `inside` are the ones in it, `breaks` says
    /// whether it has a line break.
    fn mark_split(&mut self, inside: Vec<Placed>, breaks: bool) {
        let mark = |slot: &Rc<Cell<BodyAt>>| {
            slot.set(BodyAt {
                split: true,
                ..slot.get()
            });
        };
        if !self.pending.is_empty() {
            inside.iter().for_each(|placed| mark(&placed.at));
            let lines = inside.iter().filter_map(|placed| placed.backquotes);
            self.bash_only.extend(lines.map(|line| BashOnly {
                line,
                what: "`<<<` in backquotes on one line with a `$( )` that gets a line break",
            }));
        }
        if breaks || !inside.is_empty() {
            self.here_strings.iter().for_each(mark);
        }
        self.placed.extend(inside);
    }

    // ---- cursor helpers -------------------------------------------------

    fn err<T>(&self, reason: impl Into<String>) -> R<T> {
        Err(Unparsed {
            line: self.line,
            reason: reason.into(),
            is_limit: false,
        })
    }

    /// What this parser does not model, though a shell may.
    fn limit<T>(&self, reason: impl Into<String>) -> R<T> {
        self.err(reason).map_err(|error| Unparsed {
            is_limit: true,
            ..error
        })
    }

    /// The text ends before the end of what starts on `line`.
    fn unterminated<T>(&self, line: usize, what: &str) -> R<T> {
        Err(Unparsed {
            line,
            reason: format!("unterminated {what}"),
            // bash ends it at the end of the text, with a warning.
            is_limit: what.starts_with("here-document"),
        })
    }

    fn peek(&self) -> Option<char> {
        self.s.get(self.i).copied()
    }

    fn at(&self, n: usize) -> Option<char> {
        self.s.get(self.i + n).copied()
    }

    fn eof(&self) -> bool {
        self.i >= self.s.len()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.i += 1;
        if c == '\n' {
            self.line += 1;
        }
        Some(c)
    }

    fn adv(&mut self, n: usize) {
        for _ in 0..n {
            self.bump();
        }
    }

    fn looking_at(&self, pat: &str) -> bool {
        pat.chars().enumerate().all(|(k, c)| self.at(k) == Some(c))
    }

    fn slice(&self, from: usize) -> String {
        self.s[from..self.i].iter().collect()
    }

    fn describe(&self) -> String {
        match self.peek() {
            None => "end of input".to_string(),
            Some(c) => format!("`{c}`"),
        }
    }

    fn expect_char(&mut self, c: char) -> R<()> {
        self.skip_blanks();
        if self.peek() == Some(c) {
            self.bump();
            Ok(())
        } else {
            self.err(format!("expected `{c}`, found {}", self.describe()))
        }
    }

    fn skip_blanks(&mut self) {
        loop {
            match self.peek() {
                Some(' ') | Some('\t') => {
                    self.bump();
                }
                Some('\\') if self.at(1) == Some('\n') => self.adv(2),
                Some('#') => {
                    while !matches!(self.peek(), None | Some('\n')) {
                        self.bump();
                    }
                }
                _ => return,
            }
        }
    }

    fn skip_blanks_and_newlines(&mut self) -> R<()> {
        loop {
            self.skip_blanks();
            if self.peek() == Some('\n') {
                self.bump();
                self.read_heredocs()?;
            } else {
                return Ok(());
            }
        }
    }

    /// The next token if it is a plain unquoted word, without consuming it.
    fn peek_word_text(&self) -> Option<String> {
        let mut out = String::new();
        let mut j = self.i;
        while let Some(&c) = self.s.get(j) {
            if matches!(
                c,
                ' ' | '\t' | '\n' | '|' | '&' | ';' | '(' | ')' | '<' | '>'
            ) {
                break;
            }
            if c == '\\' && self.continuation_ends_word(j - self.i) {
                break;
            }
            if matches!(c, '\'' | '"' | '`' | '$' | '\\') {
                return None;
            }
            out.push(c);
            j += 1;
        }
        if out.is_empty() {
            None
        } else {
            Some(out)
        }
    }

    fn is_closer_word(&self) -> bool {
        match self.peek_word_text() {
            Some(w) => CLOSERS.contains(&w.as_str()) || w == "}",
            None => false,
        }
    }

    fn expect_word(&mut self, w: &str) -> R<()> {
        self.skip_blanks();
        if self.peek_word_text().as_deref() == Some(w) {
            self.adv(w.chars().count());
            Ok(())
        } else {
            self.err(format!("expected `{w}`, found {}", self.describe_word()))
        }
    }

    /// The word `w` that belongs to the `opener` of line `line`.
    fn expect_part(&mut self, w: &str, opener: &str, line: usize) -> R<()> {
        self.expect_word(w).map_err(|error| Unparsed {
            reason: error.reason.replacen(
                "`,",
                &format!("` for the `{opener}` of line {line},"),
                1,
            ),
            ..error
        })
    }

    fn describe_word(&self) -> String {
        match self.peek_word_text() {
            Some(w) => format!("`{w}`"),
            None => self.describe(),
        }
    }

    // ---- entry ----------------------------------------------------------

    pub fn parse_program(&mut self) -> R<Vec<Node>> {
        let body = self.parse_list()?;
        self.skip_blanks();
        if !self.eof() {
            return self.err(format!("unexpected {}", self.describe_word()));
        }
        if !self.pending.is_empty() {
            return self.limit("here-document has no body");
        }
        self.place_here_strings(0, true);
        Ok(body)
    }

    // ---- lists ----------------------------------------------------------

    /// After a command in a list: consumes `;` or `&` and wraps `&`.
    fn list_terminator(&mut self, node: Node) -> Node {
        let start = node.span.start - self.base;
        self.skip_blanks();
        match self.peek() {
            Some(';') if !(self.looking_at(";;") || self.looking_at(";&")) => {
                self.bump();
                node
            }
            Some('&') if !self.looking_at("&&") => {
                self.note_split(1, |c| c == '>');
                self.bump();
                let (line, end_line) = (node.line, self.line);
                Node {
                    kind: Kind::Background {
                        body: Box::new(node),
                    },
                    line,
                    end_line,
                    span: self.span(start),
                }
            }
            _ => node,
        }
    }

    /// Whether the list ends here; consumes blank lines first.
    fn list_ends(&mut self) -> R<bool> {
        loop {
            self.skip_blanks();
            match self.peek() {
                None | Some(')') => return Ok(true),
                Some('\n') => {
                    self.bump();
                    self.read_heredocs()?;
                }
                Some(';') => {
                    if self.looking_at(";;") || self.looking_at(";&") {
                        return Ok(true);
                    }
                    return self.err("unexpected `;`");
                }
                _ => return Ok(self.is_closer_word()),
            }
        }
    }

    fn parse_list(&mut self) -> R<Vec<Node>> {
        let mut out = Vec::new();
        while !self.list_ends()? {
            let start = self.i;
            let node = self.parse_and_or()?;
            if self.i == start {
                return self.err(format!("unexpected {}", self.describe_word()));
            }
            out.push(self.list_terminator(node));
        }
        Ok(out)
    }

    /// The commands of a block such as `then ... fi`. A block has at least one.
    fn parse_body(&mut self) -> R<Vec<Node>> {
        let body = self.parse_list()?;
        if body.is_empty() {
            let found = self.describe_word();
            return self.err(format!("expected a command, found {found}"));
        }
        Ok(body)
    }

    fn parse_and_or(&mut self) -> R<Node> {
        let beside = std::mem::take(&mut self.height);
        let node = self.parse_chain()?;
        self.height = beside.max(self.height);
        Ok(node)
    }

    fn parse_chain(&mut self) -> R<Node> {
        let mut left = self.parse_pipeline()?;
        loop {
            self.skip_blanks();
            let op = if self.looking_at("&&") {
                "&&"
            } else if self.looking_at("||") {
                "||"
            } else {
                break;
            };
            self.adv(2);
            self.skip_blanks_and_newlines()?;
            let right = self.parse_pipeline()?;
            self.height += 1;
            if self.height > MAX_HEIGHT {
                return self.limit(format!("a chain of more than {MAX_HEIGHT} commands"));
            }
            let (line, start) = (left.line, left.span.start - self.base);
            left = Node {
                kind: Kind::AndOr {
                    op: op.to_string(),
                    left: Box::new(left),
                    right: Box::new(right),
                },
                line,
                end_line: self.line,
                span: self.span(start),
            };
        }
        Ok(left)
    }

    /// Leading `!` and `time [-p]`: `(negated, timed)`.
    fn pipeline_prefix(&mut self) -> (bool, bool) {
        let (mut negated, mut timed) = (false, false);
        let mut bangs = 0;
        loop {
            self.skip_blanks();
            match self.peek_word_text().as_deref() {
                Some("!") => {
                    negated = !negated;
                    self.adv(1);
                    bangs += 1;
                    if bangs == 2 {
                        self.bash_only.push(BashOnly {
                            line: self.line,
                            what: "a second `!`",
                        });
                    }
                }
                Some("time") => {
                    self.adv(4);
                    self.skip_blanks();
                    if self.peek_word_text().as_deref() == Some("-p") {
                        self.adv(2);
                    }
                    timed = true;
                }
                _ => return (negated, timed),
            }
        }
    }

    /// Consumes `|` or `|&` (not `||`), noting each `|&`.
    fn pipe_operator(&mut self, both: &mut Vec<Span>) -> bool {
        self.skip_blanks();
        if self.looking_at("||") {
            return false;
        }
        if self.looking_at("|&") {
            self.adv(2);
            both.push(self.span(self.i - 2));
            return true;
        }
        if self.peek() == Some('|') {
            self.adv(1);
            return true;
        }
        false
    }

    fn parse_pipeline(&mut self) -> R<Node> {
        self.skip_blanks();
        let line = self.line;
        let start = self.i;
        let (negated, timed) = self.pipeline_prefix();
        let mut stages = vec![self.parse_command()?];
        let mut both = Vec::new();
        while self.pipe_operator(&mut both) {
            self.skip_blanks_and_newlines()?;
            if self.peek_word_text().as_deref() == Some("!") {
                return self.limit("a `!` after a `|`, which bash and dash refuse");
            }
            stages.push(self.parse_command()?);
        }
        if stages.len() == 1 && !negated && !timed {
            if let Some(only) = stages.pop() {
                return Ok(only);
            }
        }
        Ok(Node {
            kind: Kind::Pipeline {
                negated,
                timed,
                stages,
                both,
            },
            line,
            end_line: self.line,
            span: self.span(start),
        })
    }

    // ---- commands -------------------------------------------------------

    /// Runs `parse` one level deeper. Deeper than the limit is an error, because
    /// each level needs stack space.
    fn nested<T>(&mut self, parse: impl FnOnce(&mut Self) -> R<T>) -> R<T> {
        if self.nesting == MAX_NESTING {
            return self.limit(format!("nested more than {MAX_NESTING} levels deep"));
        }
        self.nesting += 1;
        let beside = std::mem::take(&mut self.height);
        let result = parse(self);
        self.height = beside.max(self.height + 1);
        self.nesting -= 1;
        result
    }

    fn parse_command(&mut self) -> R<Node> {
        self.nested(Self::parse_command_here)
    }

    fn parse_command_here(&mut self) -> R<Node> {
        self.skip_blanks();
        let (line, start) = (self.line, self.i);
        let kind = if self.peek() == Some('(') {
            self.note_split(1, |c| c == '(');
            match if self.at(1) == Some('(') {
                self.scan_arith(2)
            } else {
                None
            } {
                Some(inner) => Kind::ArithCmd { inner },
                None => {
                    self.bump();
                    let body = self.parse_body()?;
                    self.expect_char(')')?;
                    Kind::Subshell { body }
                }
            }
        } else if self.peek() == Some('{')
            && matches!(self.at(1), None | Some(' ') | Some('\t') | Some('\n'))
        {
            let line = self.line;
            self.bump();
            let body = self.parse_body()?;
            self.expect_part("}", "{", line)?;
            Kind::Group { body }
        } else {
            match self.peek_word_text().as_deref() {
                Some("if") => self.parse_if()?,
                Some(w @ ("while" | "until")) => {
                    let (until, line) = (w == "until", self.line);
                    self.adv(w.len());
                    let cond = self.parse_body()?;
                    self.expect_part("do", w, line)?;
                    let body = self.parse_body()?;
                    self.expect_part("done", w, line)?;
                    Kind::Loop { until, cond, body }
                }
                Some("for") => self.parse_for(false)?,
                Some("select") => self.parse_for(true)?,
                Some("case") => self.parse_case()?,
                Some("function") => self.parse_function_kw()?,
                Some("coproc") => self.parse_coproc()?,
                Some("[[") => self.parse_cond()?,
                Some(w) if CLOSERS.contains(&w) || ["}", "in", "]]"].contains(&w) => {
                    return self.err(format!("unexpected `{w}`"));
                }
                _ => return self.parse_simple(),
            }
        };
        let body = Node {
            kind,
            line,
            end_line: self.line,
            span: self.span(start),
        };
        let node = self.wrap_redirects(body)?;
        self.expect_command_end(&node)?;
        Ok(node)
    }

    /// After `fi`, `}` or `)` the command ends, or a word such as `then` follows.
    /// After a redirection that word would be an argument, and after `]]` and `))`
    /// only bash 5.2 reads it.
    fn expect_command_end(&self, node: &Node) -> R<()> {
        let needs_end = matches!(
            node.kind,
            Kind::Redirected { .. } | Kind::Cond { .. } | Kind::ArithCmd { .. }
        );
        if self.at_simple_end() || (!needs_end && self.is_closer_word()) {
            return Ok(());
        }
        let found = self.describe_word();
        self.err(format!("expected `;` or a new line before {found}"))
    }

    fn wrap_redirects(&mut self, body: Node) -> R<Node> {
        let mut redirects = Vec::new();
        loop {
            self.skip_blanks();
            if self.is_redirect_start() {
                redirects.push(self.parse_redirect()?);
            } else {
                break;
            }
        }
        if redirects.is_empty() {
            return Ok(body);
        }
        let (line, start) = (body.line, body.span.start - self.base);
        Ok(Node {
            kind: Kind::Redirected {
                body: Box::new(body),
                redirects,
            },
            line,
            end_line: self.line,
            span: self.span(start),
        })
    }

    fn parse_if(&mut self) -> R<Kind> {
        let line = self.line;
        self.adv(2);
        let cond = self.parse_body()?;
        self.expect_part("then", "if", line)?;
        let then_body = self.parse_body()?;
        let mut elifs = Vec::new();
        let mut else_body = None;
        while else_body.is_none() {
            self.skip_blanks();
            match self.peek_word_text().as_deref() {
                Some("elif") => {
                    self.adv(4);
                    let cond = self.parse_body()?;
                    self.expect_part("then", "if", line)?;
                    let body = self.parse_body()?;
                    elifs.push(Elif { cond, body });
                }
                Some("else") => {
                    self.adv(4);
                    else_body = Some(self.parse_body()?);
                }
                _ => break,
            }
        }
        self.expect_part("fi", "if", line)?;
        Ok(Kind::If {
            cond,
            then_body,
            elifs,
            else_body,
        })
    }

    /// Skips `;` and newlines (reading any pending here-documents).
    fn skip_separators(&mut self) -> R<()> {
        loop {
            self.skip_blanks();
            match self.peek() {
                Some(';') => {
                    self.bump();
                }
                Some('\n') => {
                    self.bump();
                    self.read_heredocs()?;
                }
                _ => return Ok(()),
            }
        }
    }

    /// `do LIST done`, after the loop header.
    fn parse_do_done(&mut self, opener: &str, line: usize) -> R<Vec<Node>> {
        self.skip_separators()?;
        self.expect_part("do", opener, line)?;
        let body = self.parse_body()?;
        self.expect_part("done", opener, line)?;
        Ok(body)
    }

    /// Words after `in` up to `;` or a newline.
    fn read_item_words(&mut self) -> R<Vec<Word>> {
        let mut words = Vec::new();
        loop {
            self.skip_blanks();
            if matches!(self.peek(), None | Some('\n') | Some(';')) {
                return Ok(words);
            }
            let start = self.i;
            let w = self.read_word()?;
            if self.i == start {
                return self.err(format!("unexpected {}", self.describe()));
            }
            words.push(w);
        }
    }

    fn loop_variable(&mut self) -> R<String> {
        match self.peek_word_text() {
            Some(name) if is_name(&name) => {
                self.adv(name.chars().count());
                Ok(name)
            }
            // `eval "for $name in ..."`
            None if self.in_string => Ok(self.read_word()?.text),
            _ => self.err("expected a loop variable name"),
        }
    }

    fn parse_for(&mut self, select: bool) -> R<Kind> {
        let (start, line) = (self.i, self.line);
        let opener = if select { "select" } else { "for" };
        self.adv(opener.len());
        self.skip_blanks();
        if self.looking_at("((") && !select {
            let inner = match self.scan_arith(2) {
                Some(i) => i,
                None => return self.err("malformed `for ((` loop header"),
            };
            let header = self.span(start);
            let body = self.parse_do_done(opener, line)?;
            return Ok(Kind::ArithFor {
                inner,
                body,
                header,
            });
        }
        let var = self.loop_variable()?;
        self.skip_blanks_and_newlines()?;
        let mut items = None;
        if self.peek_word_text().as_deref() == Some("in") {
            self.adv(2);
            items = Some(self.read_item_words()?);
        }
        let body = self.parse_do_done(opener, line)?;
        Ok(if select {
            Kind::Select { var, items, body }
        } else {
            Kind::For { var, items, body }
        })
    }

    fn word_ends_pattern(&self, len: usize) -> bool {
        let mut j = self.i + len;
        while matches!(self.s.get(j), Some(' ') | Some('\t')) {
            j += 1;
        }
        matches!(self.s.get(j), Some(')') | Some('|'))
    }

    /// One arm's patterns: `[(] pat ( | pat )* )`.
    fn parse_case_patterns(&mut self) -> R<Vec<Word>> {
        if self.peek() == Some('(') {
            self.bump();
            self.skip_blanks();
        }
        let mut patterns = Vec::new();
        loop {
            self.skip_blanks();
            let s = self.i;
            let w = self.read_word()?;
            if self.i == s {
                return self.err(format!(
                    "expected a case pattern, found {}",
                    self.describe()
                ));
            }
            patterns.push(w);
            self.skip_blanks();
            if self.peek() != Some('|') {
                break;
            }
            self.bump();
        }
        self.expect_char(')')?;
        Ok(patterns)
    }

    /// `;;`, `;&` or `;;&`, if present.
    fn case_terminator(&mut self) -> Option<String> {
        self.skip_blanks();
        for t in [";;&", ";;", ";&"] {
            if self.looking_at(t) {
                self.adv(t.len());
                return Some(t.to_string());
            }
        }
        None
    }

    /// `esac` closes the `case` (a first-arm pattern `esac)` does not).
    fn at_esac(&self, first: bool) -> bool {
        self.peek_word_text().as_deref() == Some("esac") && !(first && self.word_ends_pattern(4))
    }

    fn parse_case(&mut self) -> R<Kind> {
        let first_line = self.line;
        self.adv(4);
        self.skip_blanks();
        let start = self.i;
        let word = self.read_word()?;
        if self.i == start {
            return self.err("expected a word after `case`");
        }
        self.skip_blanks_and_newlines()?;
        self.expect_word("in")?;
        let mut arms: Vec<Arm> = Vec::new();
        loop {
            self.skip_blanks_and_newlines()?;
            if self.eof() {
                return self.unterminated(first_line, "`case`");
            }
            if self.at_esac(arms.is_empty()) {
                self.adv(4);
                break;
            }
            if arms.last().is_some_and(|arm| arm.terminator.is_none()) {
                return self.err("expected `;;` or `esac` after a case arm");
            }
            let patterns = self.parse_case_patterns()?;
            let body = self.parse_list()?;
            let terminator = self.case_terminator();
            arms.push(Arm {
                patterns,
                body,
                terminator,
            });
        }
        Ok(Kind::Case { word, arms })
    }

    fn parse_function_kw(&mut self) -> R<Kind> {
        let start = self.i;
        self.adv(8);
        self.skip_blanks();
        let name = match self.peek_word_text() {
            Some(n) => n,
            None => return self.err("expected a function name"),
        };
        self.adv(name.chars().count());
        self.skip_blanks();
        // `function f ( list )` has a subshell as its body, not a `()`.
        let end = self.blanks_end(1);
        if self.peek() == Some('(') && self.at(end) == Some(')') {
            self.adv(end + 1);
        }
        self.function_body(name, start)
    }

    /// `start` is where the definition begins; the header ends here.
    fn function_body(&mut self, name: String, start: usize) -> R<Kind> {
        let header = self.span(start);
        self.skip_blanks_and_newlines()?;
        let body = self.parse_command()?;
        if matches!(body.kind, Kind::Simple(_)) {
            return self.err("a function body must be a compound command");
        }
        Ok(Kind::Function {
            name,
            body: Box::new(body),
            header,
        })
    }

    fn at_compound_start(&self) -> bool {
        match self.peek() {
            Some('(') => true,
            Some('{') => matches!(self.at(1), None | Some(' ') | Some('\t') | Some('\n')),
            _ => self
                .peek_word_text()
                .map(|w| COMPOUND_WORDS.contains(&w.as_str()))
                .unwrap_or(false),
        }
    }

    fn parse_coproc(&mut self) -> R<Kind> {
        self.adv(6);
        self.skip_blanks();
        let mut name = None;
        if !self.at_compound_start() {
            if let Some(w) = self.peek_word_text() {
                if is_name(&w) {
                    let save = (self.i, self.line, self.pending.len());
                    self.adv(w.chars().count());
                    self.skip_blanks();
                    if self.at_compound_start() {
                        name = Some(w);
                    } else {
                        self.i = save.0;
                        self.line = save.1;
                        self.pending.truncate(save.2);
                    }
                }
            }
        }
        let body = self.parse_command()?;
        Ok(Kind::Coproc {
            name,
            body: Box::new(body),
        })
    }

    /// One `[[ ... ]]` token that is not a plain word; `None` for a word.
    fn cond_operator(&mut self) -> Option<String> {
        match self.peek() {
            Some(c @ ('(' | ')')) => {
                self.bump();
                Some(c.to_string())
            }
            Some(c @ ('<' | '>')) if self.at(1) != Some('(') => {
                self.bump();
                Some(c.to_string())
            }
            Some(c @ ('&' | '|')) => {
                if self.at(1) == Some(c) {
                    self.adv(2);
                    Some(format!("{c}{c}"))
                } else {
                    self.bump();
                    Some(c.to_string())
                }
            }
            _ => None,
        }
    }

    /// A plain word inside `[[`; `None` at the closing `]]`.
    fn cond_word(&mut self) -> R<Option<Word>> {
        if self.peek_word_text().as_deref() == Some("]]") {
            self.adv(2);
            return Ok(None);
        }
        let s = self.i;
        let in_test = std::mem::replace(&mut self.in_test, true);
        let w = self.read_word();
        self.in_test = in_test;
        let w = w?;
        if self.i == s {
            return self.err(format!("unexpected {} inside `[[`", self.describe()));
        }
        Ok(Some(w))
    }

    fn parse_cond(&mut self) -> R<Kind> {
        let first_line = self.line;
        self.adv(2);
        let mut words = Vec::new();
        let mut nl_before = Vec::new();
        let mut pending_nl: Option<usize> = None;
        loop {
            self.skip_blanks();
            let (line, start) = (self.line, self.i);
            match self.peek() {
                None => return self.unterminated(first_line, "`[[`"),
                Some('\n') => {
                    pending_nl.get_or_insert(self.line);
                    self.bump();
                    self.read_heredocs()?;
                    continue;
                }
                Some(';') => return self.err("unexpected `;` inside `[[`"),
                _ => {}
            }
            if let Some(op) = self.cond_operator() {
                nl_before.push(pending_nl.take());
                words.push(Word {
                    text: op.clone(),
                    line,
                    parts: vec![Part::Lit {
                        value: op,
                        glob: false,
                        span: self.span(start),
                    }],
                    span: self.span(start),
                });
                continue;
            }
            match self.cond_word()? {
                Some(w) => {
                    nl_before.push(pending_nl.take());
                    words.push(w);
                }
                None => {
                    nl_before.push(pending_nl.take());
                    break;
                }
            }
        }
        cond::validate_cond(&words, &nl_before, &self.s, self.base, self.line)?;
        Ok(Kind::Cond { words })
    }

    fn at_function_parens(&self) -> bool {
        let mut j = self.i;
        while matches!(self.s.get(j), Some(' ') | Some('\t')) {
            j += 1;
        }
        if self.s.get(j) != Some(&'(') {
            return false;
        }
        j += 1;
        while matches!(self.s.get(j), Some(' ') | Some('\t')) {
            j += 1;
        }
        self.s.get(j) == Some(&')')
    }

    /// `name() body` once `name` has been read.
    fn parse_function_def(&mut self, w: &Word, line: usize) -> R<Node> {
        let name = match w.value() {
            Some(n) if !n.is_empty() => n,
            None if self.in_string => w.text.clone(),
            _ => return self.limit("function name must be a plain word"),
        };
        self.skip_blanks();
        self.bump();
        self.expect_char(')')?;
        let start = w.span.start - self.base;
        let kind = self.function_body(name, start)?;
        Ok(Node {
            kind,
            line,
            end_line: self.line,
            span: self.span(start),
        })
    }

    fn reject_fd_redirect(&self, w: &Word) -> R<()> {
        if matches!(self.peek(), Some('<') | Some('>'))
            && w.text.starts_with('{')
            && w.text.ends_with('}')
            && is_name(&w.text[1..w.text.len() - 1])
        {
            return self.limit("named file-descriptor redirect `{fd}>` is not modelled");
        }
        Ok(())
    }

    fn at_simple_end(&self) -> bool {
        matches!(
            self.peek(),
            None | Some('\n') | Some(';') | Some('&') | Some('|') | Some(')')
        )
    }

    /// One element of a simple command. `Ok(None)` continues, `Ok(Some(n))`
    /// ends the command (`n` is `Some` for a function definition).
    fn simple_step(&mut self, acc: &mut SimpleAcc, line: usize) -> R<Option<Option<Node>>> {
        self.skip_blanks();
        if self.is_redirect_start() {
            acc.redirects.push(self.parse_redirect()?);
            return Ok(None);
        }
        if self.at_simple_end() {
            return Ok(Some(None));
        }
        if acc.argv.is_empty() {
            if let Some(a) = self.try_assignment()? {
                acc.assigns.push(a);
                return Ok(None);
            }
        }
        let start = self.i;
        let w = self.read_word()?;
        if self.i == start {
            return self.err(format!("unexpected {}", self.describe()));
        }
        let w = self.decl_array_arg(&acc.argv, w)?;
        self.reject_fd_redirect(&w)?;
        let first = acc.argv.is_empty() && acc.assigns.is_empty() && acc.redirects.is_empty();
        if first && self.at_function_parens() {
            return Ok(Some(Some(self.parse_function_def(&w, line)?)));
        }
        acc.argv.push(w);
        Ok(None)
    }

    fn parse_simple(&mut self) -> R<Node> {
        let (line, start) = (self.line, self.i);
        let mut end = self.i;
        let mut acc = SimpleAcc::default();
        loop {
            match self.simple_step(&mut acc, line)? {
                None => end = self.i,
                Some(None) => break,
                Some(Some(func)) => return Ok(func),
            }
        }
        let SimpleAcc {
            argv,
            assigns,
            redirects,
        } = acc;
        if argv.is_empty() && assigns.is_empty() && redirects.is_empty() {
            return self.err(format!("empty command before {}", self.describe()));
        }
        if let Some(first) = argv.first() {
            self.note_split_keyword(first);
        }
        let analysis = shell_wrap::analyze(&argv)?;
        let simple = Simple {
            argv,
            assignments: assigns,
            redirects,
            wrappers: analysis.wrappers,
            exec_index: analysis.exec_index,
            embedded: analysis.embedded,
        };
        Ok(Node {
            kind: Kind::Simple(simple),
            line,
            end_line: self.line,
            span: Span {
                start: self.base + start,
                end: self.base + end,
            },
        })
    }

    /// At `(`: reads `( word ... )` of an array assignment.
    fn read_array_elements(&mut self) -> R<Vec<Word>> {
        let first_line = self.line;
        self.bump();
        let mut elements = Vec::new();
        loop {
            self.skip_blanks();
            match self.peek() {
                None => return self.unterminated(first_line, "array assignment"),
                Some('\n') => {
                    self.bump();
                    self.read_heredocs()?;
                }
                Some(')') => {
                    self.bump();
                    return Ok(elements);
                }
                _ => {
                    let s = self.i;
                    let w = self.read_word()?;
                    if self.i == s {
                        return self.err(format!(
                            "unexpected {} in array assignment",
                            self.describe()
                        ));
                    }
                    elements.push(w);
                }
            }
        }
    }

    /// `declare -a x=(...)`: the array argument of a declaration builtin.
    fn decl_array_arg(&mut self, argv: &[Word], w: Word) -> R<Word> {
        let decl = argv
            .first()
            .and_then(|a| a.value())
            .map(|n| DECLS.contains(&n.as_str()))
            .unwrap_or(false);
        let head = w.text.trim_end_matches('+');
        let assign_head = head.ends_with('=')
            && head.len() > 1
            && is_name(head[..head.len() - 1].split('[').next().unwrap_or(""));
        if !(decl && self.peek() == Some('(') && assign_head) {
            return Ok(w);
        }
        let start = self.i;
        let elements = self.read_array_elements()?;
        let mut inner = w.parts.clone();
        inner.retain(|p| !matches!(p, Part::Lit { .. }));
        for e in &elements {
            inner.extend(e.parts.iter().cloned());
        }
        let text = format!("{}{}", w.text, self.slice(start));
        let raw = text.clone();
        let span = self.span(w.span.start - self.base);
        Ok(Word {
            text,
            line: w.line,
            parts: vec![Part::Param { raw, inner, span }],
            span,
        })
    }

    /// After the name at `j`: skips a `[subscript]`. As in bash it goes on to its
    /// `]`, over blanks, quotes and lines: `a[i + 1]=x` is one word.
    fn assignment_subscript_end(&self, j: usize) -> R<usize> {
        if self.s.get(j) != Some(&'[') {
            return Ok(j);
        }
        let Some(end) = self.matching_bracket(j) else {
            return self.err("a `[` after a name has no `]`");
        };
        let sub: String = self.s[j..end].iter().collect();
        if sub.contains("$(") || sub.contains('`') {
            return self.limit("assignment subscript with a command substitution is not modelled");
        }
        let assigns = matches!(self.s.get(end), Some('=' | '+'));
        if !assigns && sub.contains(char::is_whitespace) {
            return self.limit("a command name with a blank in its `[...]`");
        }
        Ok(end)
    }

    /// Where the text after the `]` for the `[` at `open` starts.
    fn matching_bracket(&self, open: usize) -> Option<usize> {
        let (mut depth, mut quote, mut j) = (0, None, open);
        loop {
            let c = *self.s.get(j)?;
            match (quote, c) {
                (Some('\''), '\'') | (Some('"'), '"') => quote = None,
                (Some('"') | None, '\\') => j += 1,
                (None, '\'' | '"') => quote = Some(c),
                (None, '[') => depth += 1,
                (None, ']') => depth -= 1,
                _ => {}
            }
            j += 1;
            if depth == 0 {
                return Some(j);
            }
        }
    }

    fn try_assignment(&mut self) -> R<Option<Assign>> {
        let start = self.i;
        let mut j = start;
        match self.s.get(j) {
            Some(c) if c.is_ascii_alphabetic() || *c == '_' => {}
            _ => return Ok(None),
        }
        while matches!(self.s.get(j), Some(c) if c.is_ascii_alphanumeric() || *c == '_') {
            j += 1;
        }
        j = self.assignment_subscript_end(j)?;
        let name_end = j;
        let append = self.s.get(j) == Some(&'+');
        if append {
            j += 1;
        }
        if self.s.get(j) != Some(&'=') {
            return Ok(None);
        }
        let name: String = self.s[self.i..name_end].iter().collect();
        self.adv(j + 1 - self.i);
        if self.peek() == Some('(') {
            let elements = Some(self.read_array_elements()?);
            return Ok(Some(Assign {
                name,
                append,
                value: None,
                elements,
                span: self.span(start),
            }));
        }
        let value = Some(self.read_word()?);
        Ok(Some(Assign {
            name,
            append,
            value,
            elements: None,
            span: self.span(start),
        }))
    }

    // ---- redirects and here-documents ------------------------------------

    fn is_redirect_start(&self) -> bool {
        if self.peek() == Some('&') && self.at(1) == Some('>') {
            return true;
        }
        let mut j = self.i;
        while matches!(self.s.get(j), Some(c) if c.is_ascii_digit()) {
            j += 1;
        }
        match self.s.get(j) {
            Some('<') | Some('>') => !(j == self.i && self.s.get(j + 1) == Some(&'(')),
            _ => false,
        }
    }

    /// The delimiter text of a here-document word, quotes removed.
    fn heredoc_delimiter(word: &Word, quoted: bool) -> String {
        if !quoted {
            return word.text.clone();
        }
        let mut d = String::new();
        for p in &word.parts {
            match p {
                Part::Lit { value, .. } | Part::Single { value, .. } => d.push_str(value),
                Part::Double { parts, .. } => {
                    for q in parts {
                        if let Part::Lit { value, .. } = q {
                            d.push_str(value);
                        }
                    }
                }
                other => {
                    let w = Word {
                        text: String::new(),
                        line: 0,
                        parts: vec![other.clone()],
                        span: Span::default(),
                    };
                    d.push_str(&w.template());
                }
            }
        }
        d
    }

    fn heredoc_redirect(&mut self, fd: Option<String>, op: &str, word: &Word) -> Redirect {
        let quoted = word.text.contains(['\'', '"', '\\']);

        let delim = Self::heredoc_delimiter(word, quoted);
        let slot = Shared(Rc::new(RefCell::new(None)));
        let strip = op == "<<-";
        self.pending.push(Pending {
            delim: delim.clone(),
            strip,
            expand: !quoted,
            slot: slot.clone(),
        });
        let heredoc = Heredoc {
            delimiter: delim,
            expand: !quoted,
            strip_tabs: strip,
            body: slot,
        };
        Redirect {
            fd,
            op: op.to_string(),
            target: None,
            heredoc: Some(heredoc),
            span: Span::default(),
            body_at: Rc::default(),
        }
    }

    fn parse_redirect(&mut self) -> R<Redirect> {
        let first = self.i;
        let mut fd = String::new();
        while matches!(self.peek(), Some(c) if c.is_ascii_digit()) {
            fd.push(self.bump().unwrap_or('0'));
        }
        const OPS: [&str; 12] = [
            "<<<", "<<-", "<<", "<>", "<&", "<", "&>>", "&>", ">>", ">&", ">|", ">",
        ];
        let op = match OPS.iter().find(|o| self.looking_at(o)) {
            Some(o) => *o,
            None => return self.err("expected a redirection operator"),
        };
        self.adv(op.len());
        self.skip_blanks();
        let start = self.i;
        let word = self.read_word()?;
        if self.i == start {
            return self.err(format!("redirection `{op}` has no target"));
        }
        // In `> 2>x` the 2 belongs to the second redirection.
        let is_number = word.text.bytes().all(|b| b.is_ascii_digit()) && !op.ends_with('&');
        if is_number && matches!(self.peek(), Some('<' | '>')) {
            return self.limit(format!("redirection `{op}` has no target"));
        }
        let fd = if fd.is_empty() { None } else { Some(fd) };
        if op == "<<" || op == "<<-" {
            let mut redirect = self.heredoc_redirect(fd, op, &word);
            redirect.span = self.span(first);
            return Ok(redirect);
        }
        let body_at = Rc::default();
        if op == "<<<" {
            self.here_strings.push(Rc::clone(&body_at));
        }
        Ok(Redirect {
            fd,
            op: op.to_string(),
            target: Some(word),
            heredoc: None,
            span: self.span(first),
            body_at,
        })
    }

    fn read_raw_line(&mut self) -> String {
        let mut l = String::new();
        while let Some(c) = self.bump() {
            if c == '\n' {
                break;
            }
            l.push(c);
        }
        l
    }

    /// Called right after a newline was consumed: reads every pending body.
    fn read_heredocs(&mut self) -> R<()> {
        let pending = std::mem::take(&mut self.pending);
        let first_line = self.line.saturating_sub(1);
        for p in pending {
            let (start_line, start) = (self.line, self.i);
            let mut text = String::new();
            let mut lines = 0;
            loop {
                if self.eof() {
                    let what = format!("here-document `{}`", p.delim);
                    return self.unterminated(first_line, &what);
                }
                let l = self.read_raw_line();
                let cmp = if p.strip {
                    l.trim_start_matches('\t')
                } else {
                    l.as_str()
                };
                if cmp == p.delim {
                    break;
                }
                text.push_str(&l);
                text.push('\n');
                lines += 1;
            }
            let parts = if p.expand {
                let mut sub = Parser::new(&text, start_line);
                sub.base = self.base + start;
                sub.heredoc = true;
                sub.sh = self.sh;
                sub.patterns = self.patterns;
                sub.nesting = self.nesting;
                let parts = sub.read_dq(Text::HereDocument)?;
                self.height = self.height.max(sub.height);
                self.bash_only.append(&mut sub.bash_only);
                parts
            } else {
                Vec::new()
            };
            *p.slot.0.borrow_mut() = Some(HeredocBody {
                line: start_line,
                lines,
                parts,
            });
        }
        self.place_here_strings(0, false);
        Ok(())
    }

    // ---- words ----------------------------------------------------------

    /// One quoting or expansion construct at `c`; `None` is a lone `$`.
    fn word_expansion(&mut self, c: char) -> R<Option<Part>> {
        let (start, first_line) = (self.i, self.line);
        Ok(Some(match c {
            '<' | '>' => self.parse_procsub()?,
            '\'' => {
                self.bump();
                let mut value = String::new();
                loop {
                    match self.bump() {
                        None => return self.unterminated(first_line, "single quote"),
                        Some('\'') => break,
                        Some(ch) => value.push(ch),
                    }
                }
                Part::Single {
                    value,
                    span: self.span(start),
                }
            }
            '"' => {
                self.bump();
                let parts = self.read_dq(Text::Quoted)?;
                Part::Double {
                    parts,
                    span: self.span(start),
                }
            }
            '$' => return self.parse_dollar(false),
            _ => self.parse_backtick(false)?,
        }))
    }

    fn read_word(&mut self) -> R<Word> {
        let start = self.i;
        let line = self.line;
        let mut parts: Vec<Part> = Vec::new();
        let mut lit = String::new();
        let mut glob = false;
        let mut open_brace = false;
        // Where the literal being read began
        let mut lit_start = start;
        let mut joined = split_token::Joined::from(start);
        while let Some(c) = self.peek() {
            let ends = matches!(c, ' ' | '\t' | '\n' | '|' | '&' | ';' | '(' | ')');
            let ends = ends || self.continuation_ends_word(0);
            if ends || (matches!(c, '<' | '>') && self.at(1) != Some('(')) {
                break;
            }
            match c {
                '\\' if self.at(1) == Some('\n') => self.join_next_line(&mut joined),
                '\\' => {
                    self.bump();
                    lit.push(self.bump().unwrap_or('\\'));
                }
                '<' | '>' | '\'' | '"' | '$' | '`' => {
                    flush(&mut parts, &mut lit, &mut glob, self.span(lit_start));
                    lit_start = self.i;
                    match self.word_expansion(c)? {
                        Some(p) => {
                            parts.push(p);
                            lit_start = self.i;
                        }
                        None => lit.push('$'),
                    }
                }
                _ => {
                    let word_start = parts.is_empty() && lit.is_empty();
                    glob |= self.read_plain(c, word_start, &mut open_brace, &mut lit)?;
                }
            }
        }
        flush(&mut parts, &mut lit, &mut glob, self.span(lit_start));

        Ok(Word {
            text: self.joined_text(joined, start, line),
            line,
            parts,
            span: self.span(start),
        })
    }

    /// `src` is the text this parser was made for.
    fn parse_whole(&mut self, src: &str) -> R<Vec<Node>> {
        if src.contains('\0') {
            return Err(Unparsed {
                line: 1,
                reason: "input contains a NUL byte".to_string(),
                is_limit: true,
            });
        }
        self.parse_program()
    }

    /// A backslash inside double quotes (the backslash is not yet consumed).
    fn dq_escape(&mut self, heredoc: bool, lit: &mut String) {
        self.bump();
        match self.peek() {
            Some(c) if matches!(c, '$' | '`' | '\\') || (c == '"' && !heredoc) => {
                self.bump();
                lit.push(c);
            }
            Some('\n') => {
                self.bump();
            }
            _ => lit.push('\\'),
        }
    }

    /// Reads double-quoted content. The opening quote is already consumed; for
    /// a here-document body there is no closing quote and EOF ends the text.
    fn read_dq(&mut self, text: Text) -> R<Vec<Part>> {
        let heredoc = text == Text::HereDocument;
        let first_line = self.line;
        let mut parts = Vec::new();
        let mut lit = String::new();
        let mut lit_start = self.i;
        loop {
            match self.peek() {
                None if heredoc => break,
                None => return self.unterminated(first_line, "double quote"),
                Some('"') if !heredoc => {
                    push_lit(&mut parts, &mut lit, self.span(lit_start));
                    if text == Text::QuotedInside {
                        self.check_name_at_quote(self.i, self.i + 1);
                    }
                    self.bump();
                    break;
                }
                Some('\\') => self.dq_escape(heredoc, &mut lit),
                Some('$') => {
                    push_lit(&mut parts, &mut lit, self.span(lit_start));
                    lit_start = self.i;
                    match self.parse_dollar(true)? {
                        Some(p) => {
                            parts.push(p);
                            lit_start = self.i;
                        }
                        None => lit.push('$'),
                    }
                }
                Some('`') => {
                    push_lit(&mut parts, &mut lit, self.span(lit_start));
                    parts.push(self.backtick_in_quotes(text)?);
                    lit_start = self.i;
                }
                Some(c) => {
                    self.bump();
                    lit.push(c);
                }
            }
        }
        push_lit(&mut parts, &mut lit, self.span(lit_start));
        Ok(parts)
    }

    fn parse_ansi_c(&mut self, start: usize) -> R<Part> {
        let first_line = self.line;
        self.adv(2);
        loop {
            match self.bump() {
                None => return self.unterminated(first_line, "$'...' string"),
                Some('\\') => {
                    self.bump();
                }
                Some('\'') => break,
                Some(_) => {}
            }
        }
        Ok(Part::AnsiC {
            raw: self.slice(start),
            span: self.span(start),
        })
    }

    /// `$name` or `$<special>` (`consume` chars already positioned).
    fn parse_simple_param(&mut self, start: usize, name: bool) -> Part {
        if name {
            self.bump();
            while matches!(self.peek(), Some(c) if c.is_ascii_alphanumeric() || c == '_') {
                self.bump();
            }
            self.note_split(0, operand::is_name_char);
        } else {
            self.adv(2);
        }
        Part::Param {
            raw: self.slice(start),
            inner: Vec::new(),
            span: self.span(start),
        }
    }

    /// `$((...))` or `$(...)`.
    fn parse_dollar_paren(&mut self, start: usize) -> R<Part> {
        self.note_split(2, |c| c == '(');
        if self.at(2) == Some('(') {
            if let Some(arithmetic) = self.try_arith(start) {
                return Ok(arithmetic);
            }
        }
        self.adv(2);
        let body = self.parse_paren_body()?;
        Ok(Part::CmdSubst {
            raw: self.slice(start),
            backtick: false,
            command: String::new(),
            body,
            span: self.span(start),
        })
    }

    /// At `$`. `None` means a lone `$` (already consumed) that is a literal.
    fn parse_dollar(&mut self, in_dq: bool) -> R<Option<Part>> {
        let start = self.i;
        self.note_split_dollar(in_dq);
        match self.at(1) {
            Some('(') => Ok(Some(self.parse_dollar_paren(start)?)),
            Some('{') => {
                self.adv(2);
                let inner = self.scan_param_body(in_dq)?;
                Ok(Some(Part::Param {
                    raw: self.slice(start),
                    inner,
                    span: self.span(start),
                }))
            }
            Some('\'') if !in_dq => Ok(Some(self.parse_ansi_c(start)?)),
            Some('"') if !in_dq => {
                self.adv(2);
                let parts = self.read_dq(Text::Quoted)?;
                Ok(Some(Part::Double {
                    parts,
                    span: self.span(start),
                }))
            }
            Some(c) if c.is_ascii_alphabetic() || c == '_' => {
                Ok(Some(self.parse_simple_param(start, true)))
            }
            Some(c)
                if c.is_ascii_digit() || matches!(c, '@' | '*' | '#' | '?' | '-' | '$' | '!') =>
            {
                Ok(Some(self.parse_simple_param(start, false)))
            }
            next => {
                if next == Some('[') {
                    self.note(operand::OLD_ARITHMETIC);
                }
                self.bump();
                Ok(None)
            }
        }
    }

    /// `$((...))`. `None` (cursor restored) means it is really `$( (...) ...)`.
    fn try_arith(&mut self, start: usize) -> Option<Part> {
        let inner = self.scan_arith(3)?;
        Some(Part::Arith {
            raw: self.slice(start),
            inner,
            span: self.span(start),
        })
    }

    /// One arithmetic token. `Some(true)` closed, `Some(false)` malformed.
    fn arith_step(&mut self, depth: &mut usize, inner: &mut Vec<Part>) -> R<Option<bool>> {
        match self.peek() {
            None => return Ok(Some(false)),
            Some('(') => {
                *depth += 1;
                self.bump();
            }
            Some(')') if *depth == 0 => {
                if self.after_continuation(1) == Some(')') {
                    self.note(split_token::SPLIT);
                    while self.at(1) != Some(')') {
                        self.bump();
                    }
                }
                if self.at(1) == Some(')') {
                    self.adv(2);
                    return Ok(Some(true));
                }
                return Ok(Some(false));
            }
            Some(')') => {
                *depth -= 1;
                self.bump();
            }
            Some('$') => {
                if let Some(p) = self.parse_dollar(false)? {
                    inner.push(p);
                }
            }
            Some('`') => inner.push(self.parse_backtick(self.sh)?),
            Some('"') => {
                self.bump();
                let parts = self.read_dq(Text::Quoted)?;
                let expansions = parts.into_iter().filter(|p| !matches!(p, Part::Lit { .. }));
                inner.extend(expansions);
            }
            Some(_) => {
                self.bump();
            }
        }
        Ok(None)
    }

    /// Skips `open` opening chars, then reads to the matching `))`. On failure
    /// the cursor is restored and `None` is returned.
    fn scan_arith(&mut self, open: usize) -> Option<Vec<Part>> {
        if self.not_arith.contains(&self.i) {
            return None;
        }
        let save = (self.i, self.line, self.pending.len());
        let (strings, notes) = (self.here_strings.len(), self.bash_only.len());
        let placed = self.placed.len();
        self.adv(open);
        let mut depth = 0usize;
        let mut inner = Vec::new();
        let outcome = self.nested(|parser| loop {
            if let Some(done) = parser.arith_step(&mut depth, &mut inner)? {
                return Ok(done);
            }
        });
        match outcome {
            Ok(true) => Some(inner),
            _ => {
                self.i = save.0;
                self.line = save.1;
                self.pending.truncate(save.2);
                self.here_strings.truncate(strings);
                self.placed.truncate(placed);
                self.bash_only.truncate(notes);
                self.not_arith.insert(self.i);
                None
            }
        }
    }

    /// `quote_escaped`: whether the command gets a `\"` without the backslash.
    fn parse_backtick(&mut self, quote_escaped: bool) -> R<Part> {
        let start = self.i;
        let first_line = self.line;
        self.bump();
        let mut buf = String::new();
        loop {
            match self.bump() {
                None => return self.unterminated(first_line, "backtick command substitution"),
                Some('`') => break,
                Some('\\') => match self.peek() {
                    Some(c) if matches!(c, '`' | '\\' | '$') || (quote_escaped && c == '"') => {
                        self.bump();
                        buf.push(c);
                    }
                    _ => buf.push('\\'),
                },
                Some(c) => buf.push(c),
            }
        }
        if split_token::drops_text(&buf) {
            self.bash_only.push(BashOnly {
                line: first_line,
                what: split_token::DROPPED,
            });
        }
        let mut sub = Parser::new(&buf, first_line);
        sub.sh = self.sh;
        sub.patterns = self.patterns;
        sub.nesting = self.nesting;
        let body = sub.parse_program()?;
        self.height = self.height.max(sub.height);
        let inside = sub.placed.into_iter().map(|placed| Placed {
            at: placed.at,
            backquotes: Some(first_line),
        });
        self.mark_split(inside.collect(), buf.contains('\n'));
        Ok(Part::CmdSubst {
            raw: self.slice(start),
            backtick: true,
            command: buf,
            body,
            span: self.span(start),
        })
    }

    /// After the opening `(`: parses commands up to and including `)`.
    ///
    /// The body of a here-document from before the `(` starts after the line
    /// with the `)`, so the newlines in between do not begin it.
    fn parse_paren_body(&mut self) -> R<Vec<Node>> {
        let pending = std::mem::take(&mut self.pending);
        let here_strings = std::mem::take(&mut self.here_strings);
        let heredoc = std::mem::take(&mut self.heredoc);
        let placed = std::mem::take(&mut self.placed);
        let in_test = std::mem::take(&mut self.in_test);
        let line = self.line;
        let body = self.parse_to_paren();
        self.in_test = in_test;
        if !self.pending.is_empty() {
            let what =
                "a here-document in `$( )` with its text after the `)`: bash reads that text \
                        from version 5.2 on, other shells run it as commands";
            self.bash_only.push(BashOnly { line, what });
        }
        self.heredoc = heredoc;
        self.pending.splice(0..0, pending);
        self.here_strings.splice(0..0, here_strings);
        let inside = std::mem::replace(&mut self.placed, placed);
        self.mark_split(inside, self.line > line);
        body
    }

    fn parse_to_paren(&mut self) -> R<Vec<Node>> {
        let body = self.parse_list()?;
        self.skip_blanks();
        // A here-document in `$( )` has to end before the `)`
        self.place_here_strings(0, true);
        if self.peek() != Some(')') {
            return self.err(format!(
                "expected `)` to close `(`, found {}",
                self.describe_word()
            ));
        }
        self.bump();
        Ok(body)
    }

    fn parse_procsub(&mut self) -> R<Part> {
        let start = self.i;
        let dir = self.bump().unwrap_or('<').to_string();
        self.bump();
        let body = self.parse_paren_body()?;
        Ok(Part::ProcSubst {
            raw: self.slice(start),
            dir,
            body,
            span: self.span(start),
        })
    }
}

fn push_lit(parts: &mut Vec<Part>, lit: &mut String, span: Span) {
    if !lit.is_empty() {
        parts.push(Part::Lit {
            value: std::mem::take(lit),
            glob: false,
            span,
        });
    }
}

fn flush(parts: &mut Vec<Part>, lit: &mut String, glob: &mut bool, span: Span) {
    if !lit.is_empty() {
        let g = *glob && lit != "[" && lit != "]";
        parts.push(Part::Lit {
            value: std::mem::take(lit),
            glob: g,
            span,
        });
    }
    *glob = false;
}

/// Parses a whole script; any construct it cannot model is an `Unparsed` error.
#[contract("bash-parse-json-v1", equation = "fail_closed")]
pub fn parse_script(src: &str) -> R<Vec<Node>> {
    parse_for_purify(src, false).map(|(program, _)| program)
}

/// The same, plus the bash-only syntax that the tree leaves out. `sh` is for a
/// script that sh runs and not bash.
pub(crate) fn parse_for_purify(src: &str, sh: bool) -> R<(Vec<Node>, Vec<BashOnly>)> {
    let mut parser = Parser::new(src, 1);
    parser.sh = sh;
    let program = parser.parse_whole(src)?;
    Ok((program, parser.bash_only))
}

/// Why no shell can read `src`. `None` also stands for what this parser does not model.
pub(crate) fn syntax_error(src: &str) -> Option<Unparsed> {
    let mut parser = Parser::new(src, 1);
    // `shopt -s extglob` decides whether bash reads these.
    parser.patterns = true;
    let error = parser.parse_whole(src).err()?;
    (!error.is_limit).then_some(error)
}

/// Can a shell read the whole of `src`? In doubt the answer is no.
pub(crate) fn is_script(src: &str) -> bool {
    // The parser takes the arithmetic of `$[1 + 2]` for text.
    if src.contains("$[") {
        return false;
    }
    let mut parser = Parser::new(src, 1);
    parser.patterns = true;
    parser.parse_whole(src).is_ok()
}

/// Whether literal char `c` makes the word a glob or brace pattern.
fn is_glob_char(c: char, word_start: bool, open_brace: bool, lit: &str) -> bool {
    (c == '~' && word_start)
        || matches!(c, '*' | '?' | '[')
        || (open_brace && (c == ',' || (c == '.' && lit.ends_with('.'))))
}

#[derive(Default)]
struct SimpleAcc {
    argv: Vec<Word>,
    assigns: Vec<Assign>,
    redirects: Vec<Redirect>,
}
