//! The whole file as the commands the shell runs (#1456).
//!
//! [`simple_commands`](super::simple_commands) reads one physical line. A rule that calls it
//! line by line sees line 3 of a quoted awk program as shell. This view resolves quoting,
//! comments, here-documents and `case` patterns for the file once, and only then splits it
//! into commands. Columns of its words are 1-based byte offsets into the source;
//! [`Script::position`] turns an offset into a line and a column.
//!
//! The view is total. A construct that never closes does not blind it: from the line that
//! opens it, each line is read on its own.

use super::{
    basename, build_commands, find_close, parts, Expansion, PartKind, ShellWord, SimpleCommand,
    Tok, WordLexer, WordRole, MAX_SUB_DEPTH, SHELL_COMMANDS,
};
use crate::linter::quoting::{HeredocLine, LineLayout, QuotedRegions};
use std::cell::RefCell;
use std::collections::{HashSet, VecDeque};
use std::rc::Rc;

/// How the shell gets to a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    /// It is code of this file.
    Code,
    /// It is in a string or a here-document that a shell is given to run.
    Given,
    /// It is in a string or a here-document that is kept or printed. Something may run it later.
    Stored,
}

/// A simple command and its place in the file.
#[derive(Debug, Clone)]
pub struct ScriptCommand {
    pub command: SimpleCommand,
    pub reach: Reach,
    /// The compound commands and branches around it, outermost first.
    pub blocks: Vec<u32>,
    /// It may be skipped, or runs in a subshell: next to `&&`, `||` or `|`, or before `&`.
    pub guarded: bool,
    /// The pipeline it is in, and its place there (0 is the first).
    pub pipeline: u32,
    pub stage: u32,
    /// Index of the command whose substitution it is in.
    pub parent: Option<usize>,
    /// Its redirections: `<` or `>`, and the byte offset.
    pub redirects: Vec<(u8, usize)>,
}

impl ScriptCommand {
    pub fn words(&self) -> &[ShellWord] {
        &self.command.words
    }

    /// The first word that names a command, before wrappers are seen through.
    pub fn is_named(&self, name: &str) -> bool {
        self.command.name.as_deref() == Some(name)
    }

    /// Byte offset of its first word.
    pub fn start(&self) -> usize {
        self.words().first().map_or(0, |w| w.col - 1)
    }
}

/// A run of lines that the shell can only read together.
struct Chunk {
    base: usize,
    text: String,
    /// 0-based numbers of the lines of here-documents that the shell expands.
    heredoc: Vec<usize>,
}

/// What the reader finds in one source.
struct Parsed {
    source: String,
    regions: QuotedRegions,
    line_starts: Vec<usize>,
    commands: Vec<ScriptCommand>,
    patterns: Vec<ShellWord>,
    cases: Vec<(usize, usize)>,
    functions: HashSet<String>,
}

impl Parsed {
    fn new(source: &str) -> Self {
        let regions = QuotedRegions::analyze(source);
        let mut line_starts = vec![0];
        line_starts.extend(source.match_indices('\n').map(|(i, _)| i + 1));
        let functions = functions_that_run_text(source);
        let mut reader = Reader::new(&functions);
        for chunk in chunks(source, &regions, &line_starts) {
            reader.read_chunk(source, &line_starts, &chunk);
        }
        let (commands, patterns) = (reader.commands, reader.patterns);
        let cases = reader.closed_cases;
        Self {
            source: source.to_string(),
            regions,
            line_starts,
            commands,
            patterns,
            cases,
            functions,
        }
    }

    /// A dozen rules read the same file one after the other, some of them a copy with masked
    /// strings. Each thread keeps the last two.
    fn recent(source: &str) -> Rc<Self> {
        thread_local! {
            static RECENT: RefCell<VecDeque<Rc<Parsed>>> = const { RefCell::new(VecDeque::new()) };
        }
        RECENT.with_borrow_mut(|recent| {
            if let Some(known) = recent.iter().find(|p| p.source == source) {
                return Rc::clone(known);
            }
            let parsed = Rc::new(Self::new(source));
            recent.truncate(1);
            recent.push_front(Rc::clone(&parsed));
            parsed
        })
    }
}

/// See the [module documentation](self).
pub struct Script<'a> {
    source: &'a str,
    parsed: Rc<Parsed>,
}

impl<'a> Script<'a> {
    pub fn new(source: &'a str) -> Self {
        Self {
            source,
            parsed: Parsed::recent(source),
        }
    }

    pub fn source(&self) -> &'a str {
        self.source
    }

    /// Every command, a command before the ones in its substitutions.
    pub fn commands(&self) -> &[ScriptCommand] {
        &self.parsed.commands
    }

    /// The commands that are code of this file or that a shell is given to run.
    pub fn commands_that_run(&self) -> impl Iterator<Item = &ScriptCommand> {
        self.parsed
            .commands
            .iter()
            .filter(|c| c.reach != Reach::Stored)
    }

    /// The commands that are code of this file.
    pub fn code(&self) -> impl Iterator<Item = &ScriptCommand> {
        self.parsed
            .commands
            .iter()
            .filter(|c| c.reach == Reach::Code)
    }

    /// Each `case … esac` in the code: the byte offsets of its start and its end.
    pub fn cases(&self) -> &[(usize, usize)] {
        &self.parsed.cases
    }

    /// The words of `case` patterns.
    pub fn case_patterns(&self) -> &[ShellWord] {
        &self.parsed.patterns
    }

    /// 1-based line and byte column of a byte offset.
    pub fn position(&self, offset: usize) -> (usize, usize) {
        let line = self
            .parsed
            .line_starts
            .partition_point(|start| *start <= offset);
        let start = self.parsed.line_starts.get(line.saturating_sub(1));
        (line, offset - start.copied().unwrap_or(0) + 1)
    }

    /// The text of a 1-based line.
    pub fn line(&self, number: usize) -> &'a str {
        let start = self
            .parsed
            .line_starts
            .get(number.saturating_sub(1))
            .copied();
        let rest = start.and_then(|s| self.source.get(s..)).unwrap_or("");
        rest.lines().next().unwrap_or("")
    }

    pub(crate) fn regions(&self) -> &QuotedRegions {
        &self.parsed.regions
    }

    pub(super) fn line_starts(&self) -> &[usize] {
        &self.parsed.line_starts
    }

    /// Does `command` run the text of its arguments as shell code?
    pub(super) fn runs_arguments(&self, command: &SimpleCommand) -> bool {
        runs_arguments(command, &self.parsed.functions)
    }
}

fn pad_chunk_line(
    chunk: &mut Chunk,
    line: &str,
    layout: LineLayout,
    start: usize,
    next: usize,
    source_len: usize,
) {
    let end = next - chunk.base;
    while chunk.text.len() + 1 < end {
        chunk.text.push(' ');
    }
    if chunk.base + chunk.text.len() < source_len {
        let is_joined = layout.continued && line.len() + 1 == next - start;
        if is_joined && chunk.text.pop().is_some() {
            // The lexer drops a `\` before a line break, which joins two halves of a word.
            chunk.text.push('\\');
        }
        let is_break = is_joined || !layout.continued;
        chunk.text.push(if is_break { '\n' } else { ' ' });
    }
}

/// Split the source where no construct is open. Comments and here-documents become blanks.
fn chunks(source: &str, regions: &QuotedRegions, line_starts: &[usize]) -> Vec<Chunk> {
    let mut out: Vec<Chunk> = Vec::new();
    for (n, line) in source.lines().enumerate() {
        let layout = regions.layout().get(n).copied().unwrap_or_default();
        if !layout.joins || out.is_empty() {
            out.push(Chunk {
                base: line_starts.get(n).copied().unwrap_or(0),
                text: String::new(),
                heredoc: Vec::new(),
            });
        }
        let Some(chunk) = out.last_mut() else {
            continue;
        };
        if layout.heredoc == HeredocLine::Expands {
            chunk.heredoc.push(n);
        }
        push_code(&mut chunk.text, line, layout);
        // `lines` drops the `\r` of a `\r\n`.
        let next = line_starts.get(n + 1).copied().unwrap_or(source.len());
        let start = line_starts.get(n).copied().unwrap_or(source.len());
        pad_chunk_line(chunk, line, layout, start, next, source.len());
    }
    out
}

fn push_code(text: &mut String, line: &str, layout: LineLayout) {
    let end = match (layout.heredoc, layout.comment) {
        (HeredocLine::None, Some(at)) => at,
        (HeredocLine::None, None) => line.len() - usize::from(layout.continued),
        _ => 0,
    };
    text.push_str(line.get(..end).unwrap_or(""));
    text.extend(std::iter::repeat_n(' ', line.len() - end));
}

/// The byte ranges between `$(` and `)` or between backticks in the text of a here-document,
/// where quotes are ordinary characters.
fn heredoc_substitutions(bytes: &[u8]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        let close = match (b, bytes.get(i + 1), bytes.get(i + 2)) {
            (b'\\', ..) => {
                i += 2;
                continue;
            }
            (b'$', Some(b'('), Some(b'(')) => {
                i += 3;
                continue;
            }
            (b'$', Some(b'('), _) => {
                i += 1;
                find_close(bytes, i, b'(', b')')
            }
            (b'`', ..) => closing_backtick(bytes, i),
            _ => bytes.len(),
        };
        if close < bytes.len() {
            out.push((i + 1, close));
            i = close;
        }
        i += 1;
    }
    out
}

fn closing_backtick(bytes: &[u8], open: usize) -> usize {
    let mut i = open + 1;
    while let Some(&b) = bytes.get(i) {
        match b {
            b'`' => return i,
            b'\\' => i += 2,
            _ => i += 1,
        }
    }
    bytes.len()
}

// ===================================================================
// Commands that run text
// ===================================================================

/// Commands that run (some of) their arguments as shell code, now or later.
const RUNNERS: &[&str] = &[
    "adb",
    "alias",
    "at",
    "batch",
    "crontab",
    "eval",
    "expect",
    "nix-shell",
    "parallel",
    "runuser",
    "screen",
    "script",
    "set",
    "sg",
    "source",
    "ssh",
    "su",
    "tmux",
    "trap",
    "watch",
    "wsl",
];

/// `-c`, `-lc`, `-cx`: a cluster of short options with a `c`.
fn has_option_c(w: &ShellWord) -> bool {
    w.literal.starts_with('-') && !w.literal.starts_with("--") && w.literal.contains('c')
}

fn literal_name(w: &ShellWord) -> Option<&str> {
    (w.expansions.is_empty() && w.substitutions.is_empty()).then(|| basename(&w.literal))
}

fn is_shell(w: &ShellWord) -> bool {
    literal_name(w).is_some_and(|n| SHELL_COMMANDS.contains(&n))
}

fn is_runner(w: &ShellWord) -> bool {
    literal_name(w).is_some_and(|n| RUNNERS.contains(&n))
}

/// The command is a variable or a substitution, so it may be anything.
fn name_is_unknown(command: &SimpleCommand) -> bool {
    command
        .words
        .iter()
        .any(|w| w.role == WordRole::CommandName && literal_name(w).is_none())
}

fn is_word_list(command: &SimpleCommand) -> bool {
    matches!(command.words.first(), Some(w) if matches!(w.raw.as_str(), "for" | "select"))
}

fn runs_arguments(command: &SimpleCommand, functions: &HashSet<String>) -> bool {
    let after_shell = command.words.iter().skip_while(|w| !is_shell(w));
    name_is_unknown(command)
        || is_word_list(command)
        || command.words.iter().any(is_runner)
        || after_shell.skip(1).any(has_option_c)
        || command
            .name
            .as_ref()
            .is_some_and(|n| functions.contains(n.as_str()))
}

/// Does `command` run what it reads from its input?
pub(super) fn runs_input(command: &SimpleCommand) -> bool {
    name_is_unknown(command)
        || command
            .words
            .iter()
            .any(|w| is_shell(w) || is_runner(w) || w.raw == ".")
}

/// The functions of the file whose body runs text as shell code.
fn functions_that_run_text(source: &str) -> HashSet<String> {
    static HEADER: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r#"^\s*(?:function\s+([^\s(){}'"$]+)|([^\s(){}'"$;&|=]+)\s*\(\s*\))"#)
            .expect("valid regex")
    });
    static RUNS: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"\b(?:eval|ssh|su|trap|sh\s+(?:\S+\s+)*-\w*c)\b").expect("valid regex")
    });
    let lines: Vec<&str> = source.lines().collect();
    let mut out = HashSet::new();
    for (n, line) in lines.iter().enumerate() {
        let Some(cap) = HEADER.captures(line) else {
            continue;
        };
        let end = crate::linter::taint::function_end(&lines, n);
        let body = lines.get(n..=end).unwrap_or(&[]);
        if let (Some(name), true) = (
            cap.get(1).or(cap.get(2)),
            body.iter().any(|l| RUNS.is_match(l)),
        ) {
            out.insert(name.as_str().to_string());
        }
    }
    out
}

// ===================================================================
// Reading
// ===================================================================

/// Where a reader is in `case word in pattern) body ;; esac`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Case {
    Word,
    Pattern,
    Body,
}

/// The operator between two commands.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Link {
    Pipe,
    AndOr,
    Background,
    Other,
}

/// What the text being read is a part of.
#[derive(Clone, Copy)]
struct Place {
    reach: Reach,
    parent: Option<usize>,
    depth: u8,
    /// Read the substitutions in this text too.
    substitutions: bool,
}

struct Reader<'f> {
    functions: &'f HashSet<String>,
    commands: Vec<ScriptCommand>,
    patterns: Vec<ShellWord>,
    blocks: Vec<u32>,
    /// The open `case`s, and the byte offsets where they start.
    cases: Vec<(Case, usize)>,
    closed_cases: Vec<(usize, usize)>,
    last_block: u32,
    pipeline: u32,
    array_depth: u32,
    in_double_bracket: bool,
}

/// One text and its tokens.
struct Text<'t> {
    text: &'t str,
    base: usize,
    toks: &'t [Tok],
}

struct ReadState {
    start: usize,
    before: Link,
    stage: u32,
    started_in_array: bool,
    started_in_db: bool,
}

impl Default for ReadState {
    fn default() -> Self {
        Self {
            start: 0,
            before: Link::Other,
            stage: 0,
            started_in_array: false,
            started_in_db: false,
        }
    }
}

impl<'f> Reader<'f> {
    fn new(functions: &'f HashSet<String>) -> Self {
        Self {
            functions,
            commands: Vec::new(),
            patterns: Vec::new(),
            blocks: Vec::new(),
            cases: Vec::new(),
            closed_cases: Vec::new(),
            last_block: 0,
            pipeline: 0,
            array_depth: 0,
            in_double_bracket: false,
        }
    }

    fn in_case_head(&self) -> bool {
        matches!(
            self.cases.last().map(|(s, _)| *s),
            Some(Case::Pattern | Case::Word)
        )
    }

    fn read_chunk(&mut self, source: &str, line_starts: &[usize], chunk: &Chunk) {
        let first = self.commands.len();
        let place = Place {
            reach: Reach::Code,
            parent: None,
            depth: 0,
            substitutions: true,
        };
        self.read(&chunk.text, chunk.base, place);
        if self.array_depth > 0
            && !source
                .get(chunk.base + chunk.text.len()..)
                .is_some_and(|rest| rest.contains(')'))
        {
            self.array_depth = 0;
        }
        if self.in_double_bracket
            && !source
                .get(chunk.base + chunk.text.len()..)
                .is_some_and(|rest| rest.contains("]]"))
        {
            self.in_double_bracket = false;
        }
        let is_run = self
            .commands
            .iter()
            .skip(first)
            .any(|c| runs_input(&c.command));
        let reach = if is_run { Reach::Given } else { Reach::Stored };
        let line_end = |n: usize| line_starts.get(n + 1).copied().unwrap_or(source.len());
        for &n in &chunk.heredoc {
            let start = line_starts.get(n).copied().unwrap_or(0);
            let line = source.get(start..line_end(n)).unwrap_or("");
            let place = Place {
                reach,
                substitutions: false,
                ..place
            };
            self.read_apart(line.trim_end_matches(['\r', '\n']), start, place);
        }
        // This shell runs the substitutions before anyone gets the text.
        for lines in chunk.heredoc.chunk_by(|a, b| a + 1 == *b) {
            let (Some(first), Some(last)) = (lines.first(), lines.last()) else {
                continue;
            };
            let base = line_starts.get(*first).copied().unwrap_or(0);
            let body = source.get(base..line_end(*last)).unwrap_or("");
            for (from, to) in heredoc_substitutions(body.as_bytes()) {
                self.read_apart(body.get(from..to).unwrap_or(""), base + from, place);
            }
        }
    }

    /// Read a text whose compound commands are its own.
    fn read_apart(&mut self, text: &str, base: usize, place: Place) {
        if place.depth >= MAX_SUB_DEPTH {
            return;
        }
        let blocks = self.blocks.clone();
        let cases = std::mem::take(&mut self.cases);
        let array_depth = std::mem::take(&mut self.array_depth);
        let in_double_bracket = std::mem::take(&mut self.in_double_bracket);
        self.open_block();
        self.read(text, base, place);
        self.blocks = blocks;
        self.cases = cases;
        self.array_depth = array_depth;
        self.in_double_bracket = in_double_bracket;
    }

    fn is_array_open(text: &Text<'_>, k: usize, b: u8, pos: usize) -> bool {
        if b != b'(' || k == 0 {
            return false;
        }
        matches!(
            text.toks.get(k - 1),
            Some(Tok::Word(w)) if w.end == pos && text.text.get(w.start..w.end).is_some_and(|s| s.ends_with('='))
        )
    }

    fn step_array_sep(text: &Text<'_>, k: usize, b: u8, pos: usize, array_depth: &mut u32) -> bool {
        if *array_depth == 0 && Self::is_array_open(text, k, b, pos) {
            *array_depth = 1;
            return true;
        }
        if *array_depth == 0 {
            return false;
        }
        *array_depth = match b {
            b'(' => *array_depth + 1,
            b')' => *array_depth - 1,
            _ => *array_depth,
        };
        true
    }

    fn read(&mut self, text: &str, base: usize, place: Place) {
        let toks = without_both_redirects(WordLexer::new(text, base).run());
        let text = Text {
            text,
            base,
            toks: &toks,
        };
        let mut st = ReadState {
            started_in_array: self.array_depth > 0,
            started_in_db: self.in_double_bracket,
            ..ReadState::default()
        };
        self.pipeline += 1;
        for (k, tok) in toks.iter().enumerate() {
            match tok {
                Tok::Redir(..) => {}
                Tok::Word(w) => {
                    let raw = text.text.get(w.start..w.end).unwrap_or("");
                    self.step_word(&text, k, raw, place, &mut st);
                }
                // `a |` goes on after a line break, and after blank lines and comments.
                Tok::Sep(b'\n', _)
                    if st.start == k && matches!(st.before, Link::Pipe | Link::AndOr) =>
                {
                    st.start = k + 1;
                }
                Tok::Sep(b, pos) => self.step_sep(&text, k, *b, *pos, place, &mut st),
            }
        }
        if st.started_in_array || st.started_in_db {
            self.emit_as_args(&text, st.start..toks.len(), place);
        } else {
            self.emit(
                &text,
                st.start..toks.len(),
                place,
                (st.before, Link::Other, st.stage),
            );
        }
    }

    fn emit_as_args(&mut self, text: &Text<'_>, range: std::ops::Range<usize>, place: Place) {
        let toks = text.toks.get(range).unwrap_or(&[]);
        let words: Vec<ShellWord> = toks
            .iter()
            .filter_map(|t| match t {
                Tok::Word(w) => Some(super::to_shell_word(text.text, text.base, w)),
                _ => None,
            })
            .collect();
        if !words.is_empty() {
            self.commands.push(ScriptCommand {
                command: SimpleCommand { name: None, words },
                reach: place.reach,
                blocks: self.blocks.clone(),
                guarded: true,
                pipeline: self.pipeline,
                stage: 0,
                parent: place.parent,
                redirects: Vec::new(),
            });
        }
        self.read_substitutions(text, toks, place);
    }

    fn step_word(
        &mut self,
        text: &Text<'_>,
        k: usize,
        raw: &str,
        place: Place,
        st: &mut ReadState,
    ) {
        let uncont = raw.replace("\\\r\n", "").replace("\\\n", "");
        if self.in_double_bracket {
            if uncont == "]]" {
                self.in_double_bracket = false;
                if st.started_in_db {
                    self.emit_as_args(text, st.start..k + 1, place);
                    st.start = k + 1;
                    st.started_in_db = false;
                }
            }
            return;
        }
        if self.array_depth > 0 {
            return;
        }
        if !self.in_case_head() && uncont == "[[" && starts_command(text, st.start, k) {
            self.in_double_bracket = true;
        }
        let first = st.start;
        st.start = self.read_word(
            text,
            st.start..k,
            &uncont,
            raw.len(),
            place,
            (st.before, st.stage),
        );
        if st.start != first {
            (st.before, st.stage) = (Link::Other, 0);
        }
    }

    fn step_sep(
        &mut self,
        text: &Text<'_>,
        k: usize,
        b: u8,
        pos: usize,
        place: Place,
        st: &mut ReadState,
    ) {
        if self.in_double_bracket && b != b';' {
            return;
        }
        if self.in_double_bracket {
            self.in_double_bracket = false;
            if st.started_in_db {
                self.emit_as_args(text, st.start..k, place);
                st.start = k + 1;
                st.started_in_db = false;
                return;
            }
        }
        if !self.in_case_head() && Self::step_array_sep(text, k, b, pos, &mut self.array_depth) {
            if self.array_depth == 0 && st.started_in_array {
                self.emit_as_args(text, st.start..k + 1, place);
                st.start = k + 1;
                st.started_in_array = false;
            }
            return;
        }
        let link = link_at(text.toks, k);
        self.emit(text, st.start..k, place, (st.before, link, st.stage));
        self.pass_separator(text.toks, k, b);
        st.start = k + 1;
        // The second character of `||`, `&&` and `|&`.
        if is_second(text.toks, k) {
            return;
        }
        st.stage = if link == Link::Pipe { st.stage + 1 } else { 0 };
        self.pipeline += u32::from(link != Link::Pipe);
        st.before = link;
    }

    /// A word may belong to the frame of a `case`. Returns where the current command starts.
    fn read_word(
        &mut self,
        text: &Text<'_>,
        std::ops::Range { start, end: k }: std::ops::Range<usize>,
        uncont: &str,
        raw_len: usize,
        place: Place,
        (before, stage): (Link, u32),
    ) -> usize {
        let at = match text.toks.get(k) {
            Some(Tok::Word(w)) => text.base + w.start,
            _ => text.base,
        };
        match self.cases.last().map(|(state, _)| *state) {
            Some(Case::Pattern) if uncont == "esac" => {
                self.close_case(at + raw_len, place);
                k + 1
            }
            Some(Case::Pattern) => {
                self.emit_pattern(text, k, place);
                k + 1
            }
            Some(Case::Word) if uncont == "in" => {
                let ends = (before, Link::Other, stage);
                self.emit(text, start..k, place, ends);
                self.set_case(Case::Pattern);
                k + 1
            }
            Some(Case::Body) if uncont == "esac" && starts_command(text, start, k) => {
                self.close_case(at + raw_len, place);
                k + 1
            }
            _ => {
                if uncont == "case" && starts_command(text, start, k) {
                    self.cases.push((Case::Word, at));
                    self.open_block();
                }
                start
            }
        }
    }

    fn pass_separator(&mut self, toks: &[Tok], k: usize, b: u8) {
        match (self.cases.last().map(|(state, _)| state), b) {
            (Some(Case::Pattern), b')') => {
                self.set_case(Case::Body);
                self.next_branch();
            }
            (Some(Case::Pattern), _) => {}
            (Some(Case::Body), b';' | b'&') if ends_branch(toks, k) => self.set_case(Case::Pattern),
            (_, b'(') => self.open_block(),
            (_, b')') => {
                self.blocks.pop();
            }
            _ => {}
        }
    }

    fn set_case(&mut self, state: Case) {
        if let Some((case, _)) = self.cases.last_mut() {
            *case = state;
        }
    }

    fn close_case(&mut self, end: usize, place: Place) {
        let start = self.cases.pop().map(|(_, start)| start);
        let start = start.filter(|_| place.reach == Reach::Code);
        self.closed_cases.extend(start.map(|start| (start, end)));
        self.blocks.pop();
    }

    fn open_block(&mut self) {
        self.last_block += 1;
        self.blocks.push(self.last_block);
    }

    fn next_branch(&mut self) {
        self.blocks.pop();
        self.open_block();
    }

    fn emit_pattern(&mut self, text: &Text<'_>, k: usize, place: Place) {
        let mut found = Vec::new();
        let toks = text.toks.get(k..=k).unwrap_or(&[]);
        build_commands(text.text, text.base, toks, &mut found);
        if place.reach == Reach::Code {
            self.patterns
                .extend(found.into_iter().flat_map(|c| c.words));
        }
        self.read_substitutions(text, toks, place);
    }

    fn emit(
        &mut self,
        text: &Text<'_>,
        range: std::ops::Range<usize>,
        place: Place,
        (before, after, stage): (Link, Link, u32),
    ) {
        let toks = text.toks.get(range).unwrap_or(&[]);
        let mut found = Vec::new();
        build_commands(text.text, text.base, toks, &mut found);
        let redirects = toks.iter().filter_map(|t| match t {
            Tok::Redir(b, at) => Some((*b, text.base + *at)),
            _ => None,
        });
        let redirects: Vec<_> = redirects.collect();
        let first = self.commands.len();
        for command in found {
            self.pass_reserved_words(&command);
            self.commands.push(ScriptCommand {
                command,
                reach: place.reach,
                blocks: self.blocks.clone(),
                guarded: before != Link::Other && before != Link::Background
                    || matches!(after, Link::Pipe | Link::Background),
                pipeline: self.pipeline,
                stage,
                parent: place.parent,
                redirects: redirects.clone(),
            });
        }
        let parent = (first < self.commands.len()).then_some(first);
        let place = Place { parent, ..place };
        self.read_substitutions(text, toks, place);
        for at in first..self.commands.len() {
            self.read_strings(at, place);
        }
    }

    fn pass_reserved_words(&mut self, command: &SimpleCommand) {
        for w in &command.words {
            if w.role != WordRole::Reserved {
                continue;
            }
            match w.raw.as_str() {
                "if" | "while" | "until" | "for" | "select" | "{" => self.open_block(),
                "then" | "do" | "else" | "elif" => self.next_branch(),
                "fi" | "done" | "}" => {
                    self.blocks.pop();
                }
                _ => {}
            }
        }
    }

    fn read_substitutions(&mut self, text: &Text<'_>, toks: &[Tok], place: Place) {
        if !place.substitutions {
            return;
        }
        let place = Place {
            depth: place.depth + 1,
            ..place
        };
        for tok in toks {
            let Tok::Word(w) = tok else { continue };
            for &(s, e) in &w.subs {
                self.read_apart(text.text.get(s..e).unwrap_or(""), text.base + s, place);
            }
        }
    }

    /// Read the strings of a command that a shell runs, or that a variable keeps.
    fn read_strings(&mut self, at: usize, place: Place) {
        let command = self.commands.get(at).map(|c| c.command.clone());
        let Some(command) = command else { return };
        let runs = runs_arguments(&command, self.functions);
        // `eval` is a prefix for the lexer, so the text it runs has the role of a command name.
        let mut evals = false;
        for w in &command.words {
            let is_kept = super::assignment_name(&w.raw).is_some();
            let is_given = evals || (runs && w.role == WordRole::Argument);
            evals |= w.role == WordRole::Reserved && w.literal == "eval";
            if !(is_kept || is_given) {
                continue;
            }
            let reach = match (is_given, place.reach) {
                (true, Reach::Code) => Reach::Given,
                (true, reach) => reach,
                (false, _) => Reach::Stored,
            };
            for (from, string, is_single) in strings(w) {
                let place = Place {
                    reach,
                    parent: Some(at),
                    depth: place.depth + 1,
                    // The substitutions in `"..."` belong to the script and are read already.
                    substitutions: is_single,
                };
                self.read_apart(string, w.col - 1 + from, place);
            }
        }
    }
}

/// The quoted strings of several words in `w`: where the content starts, the content, and
/// whether it stands in single quotes. `'a b'$x'c d'` has two.
fn strings(w: &ShellWord) -> impl Iterator<Item = (usize, &str, bool)> {
    let strings = parts(w).into_iter().filter_map(|part| {
        let quote = match part.kind {
            PartKind::Single | PartKind::Double => 1,
            PartKind::Ansi => 2,
            PartKind::Literal | PartKind::Other => return None,
        };
        let from = part.from + quote;
        let text = w.raw.get(from..part.to.checked_sub(1)?)?;
        Some((from, text, part.kind != PartKind::Double))
    });
    strings.filter(|(_, text, _)| text.contains(char::is_whitespace))
}

struct CmdStartState {
    saw_time: bool,
    time_phase: u8,
    expect_name: bool,
    saw_coproc: bool,
}

fn step_time_raw(raw: &str, st: &mut CmdStartState) -> bool {
    if raw == "time" && !st.saw_time {
        st.saw_time = true;
        st.time_phase = 1;
        st.saw_coproc = false;
        return true;
    }
    if raw == "-p" && st.time_phase == 1 {
        st.time_phase = 2;
        return true;
    }
    if raw == "--" && matches!(st.time_phase, 1 | 2) {
        st.time_phase = 0;
        return true;
    }
    false
}

fn is_valid_ident(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes
        .first()
        .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'_')
}

fn step_cmd_start_raw(raw: &str, st: &mut CmdStartState) -> bool {
    if st.expect_name {
        st.expect_name = false;
        return !raw.is_empty();
    }
    if step_time_raw(raw, st) {
        return true;
    }
    st.time_phase = 0;
    if raw == "function" {
        st.saw_coproc = false;
        st.expect_name = true;
        return true;
    }
    if raw == "coproc" && !st.saw_coproc {
        st.saw_coproc = true;
        return true;
    }
    if super::CMD_START_KEYWORDS.contains(&raw) {
        st.saw_coproc = false;
        return true;
    }
    let had_coproc = std::mem::replace(&mut st.saw_coproc, false);
    had_coproc && is_valid_ident(raw)
}

/// Are all words from `start` to `k` such that a command still has to follow?
fn starts_command(text: &Text<'_>, start: usize, k: usize) -> bool {
    let words = text.toks.get(start..k).unwrap_or(&[]);
    let mut st = CmdStartState {
        saw_time: false,
        time_phase: 0,
        expect_name: false,
        saw_coproc: false,
    };
    words.iter().all(|t| match t {
        Tok::Word(w) => {
            let raw = text.text.get(w.start..w.end).unwrap_or("");
            let uncont = raw.replace("\\\r\n", "").replace("\\\n", "");
            step_cmd_start_raw(&uncont, &mut st)
        }
        _ => false,
    })
}

/// The lexer takes the `&` of `cmd &> f` for an operator. For bash it is a redirection.
fn without_both_redirects(toks: Vec<Tok>) -> Vec<Tok> {
    let is_both = |a: &Tok, b: Option<&Tok>| match (a, b) {
        (Tok::Sep(b'&', a), Some(Tok::Redir(b'>', b))) => a + 1 == *b,
        _ => false,
    };
    let keep: Vec<bool> = (0..toks.len())
        .map(|k| toks.get(k).is_none_or(|t| !is_both(t, toks.get(k + 1))))
        .collect();
    let kept = toks.into_iter().zip(keep);
    kept.filter(|(_, keep)| *keep).map(|(t, _)| t).collect()
}

fn separator(toks: &[Tok], k: usize) -> Option<(u8, usize)> {
    match toks.get(k) {
        Some(Tok::Sep(b, at)) => Some((*b, *at)),
        _ => None,
    }
}

/// The separators at `k` and `k + 1`, if they touch.
fn pair(toks: &[Tok], k: usize) -> Option<(u8, u8)> {
    let (a, at) = separator(toks, k)?;
    let (b, next) = separator(toks, k + 1)?;
    (at + 1 == next).then_some((a, b))
}

fn is_second(toks: &[Tok], k: usize) -> bool {
    let two = k.checked_sub(1).and_then(|k| pair(toks, k));
    matches!(two, Some((b'|', b'|') | (b'&', b'&') | (b'|', b'&')))
}

/// `;;`, `;&` or `;;&` ends the branch of a `case` with its second character.
fn ends_branch(toks: &[Tok], k: usize) -> bool {
    let two = k.checked_sub(1).and_then(|k| pair(toks, k));
    matches!(two, Some((b';', b';' | b'&')))
}

fn link_at(toks: &[Tok], k: usize) -> Link {
    match (pair(toks, k), separator(toks, k)) {
        (Some((b'|', b'|') | (b'&', b'&')), _) => Link::AndOr,
        (_, Some((b'|', _))) => Link::Pipe,
        (_, Some((b'&', _))) => Link::Background,
        _ => Link::Other,
    }
}

/// The expansions of a word that the shell splits: not in double quotes.
pub fn unquoted(word: &ShellWord) -> impl Iterator<Item = &Expansion> {
    word.expansions.iter().filter(|e| !e.quoted)
}

#[cfg(test)]
#[path = "script_tests.rs"]
mod tests;
