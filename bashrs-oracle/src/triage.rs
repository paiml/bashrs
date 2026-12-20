//! Feature extraction for the lint-triage decision model (GH-1221, GH-1223).
//!
//! One lint diagnostic maps to one fixed-width vector. A tree model (later
//! phases) reads the vector and scores the diagnostic as true defect vs false
//! positive. The score is advisory: nothing here can change lint or purify
//! output.
//!
//! Contract: `contracts/lint-triage-v1.yaml`.
//! - Same input gives the same vector, bit for bit.
//! - Every value is finite and in `[0, 1]`.
//! - Extraction never panics, whatever the source text or span.
//!
//! This crate has no parser, so context is read lexically, one line at a time.
//! The scan is an approximation with known limits:
//! - state does not carry across lines: a string, `$( ... )` or `(( ... ))`
//!   that spans lines is seen as closed at each line start, and a heredoc body
//!   line is scanned as shell (use `IN_HEREDOC`);
//! - backtick substitution is not tracked; `((` at the start of a command is
//!   always read as arithmetic, so `((a); b)` is misread;
//! - quotes inside `${ ... }` toggle the surrounding quote state;
//! - only the first heredoc opened on a line is followed;
//! - inside `$( ... )` any unquoted `)` closes the substitution, so a one-line
//!   `$(case $a in x) ... ;; esac)` is seen as closed at the pattern;
//! - a `#` right after the `)` of a subshell is not read as a comment;
//! - a variable counts as "literal" from its last `name=value` line above the
//!   diagnostic (after `export`, `readonly`, `local`, `declare`); `read`, `for`,
//!   `typeset`, `name+=` and function-local rebinding are not seen.

/// Index of each feature in [`DiagnosticFeatures::features`].
pub mod idx {
    /// Rule family is `SC` (shellcheck-compatible).
    pub const FAMILY_SC: usize = 0;
    /// Rule family is `SEC`.
    pub const FAMILY_SEC: usize = 1;
    /// Rule family is `DET`.
    pub const FAMILY_DET: usize = 2;
    /// Rule family is `IDEM`.
    pub const FAMILY_IDEM: usize = 3;
    /// Rule family is `MAKE`.
    pub const FAMILY_MAKE: usize = 4;
    /// Rule family is `DOCKER`.
    pub const FAMILY_DOCKER: usize = 5;
    /// Any other rule family.
    pub const FAMILY_OTHER: usize = 6;
    /// Numeric part of the rule code, over 9999.
    pub const CODE_NUMBER: usize = 7;
    /// Severity ordinal (0 = lowest, 3 = highest), over 3.
    pub const SEVERITY: usize = 8;
    /// The file is a shell script.
    pub const KIND_SHELL: usize = 9;
    /// The file is a Makefile.
    pub const KIND_MAKEFILE: usize = 10;
    /// The file is a Dockerfile.
    pub const KIND_DOCKERFILE: usize = 11;
    /// Start line over total lines.
    pub const LINE_POSITION: usize = 12;
    /// Span width in columns, over 80; 1 for a multi-line span.
    pub const SPAN_WIDTH: usize = 13;
    /// The span covers more than one line.
    pub const MULTI_LINE: usize = 14;
    /// Length of the diagnostic's line in characters, over 200.
    pub const LINE_LENGTH: usize = 15;
    /// Leading whitespace of the line (tab = 4), over 32.
    pub const INDENT: usize = 16;
    /// The span starts inside double quotes.
    pub const IN_DOUBLE_QUOTES: usize = 17;
    /// The span starts inside single quotes.
    pub const IN_SINGLE_QUOTES: usize = 18;
    /// The span starts inside a comment.
    pub const IN_COMMENT: usize = 19;
    /// The span starts inside `$( ... )`.
    pub const IN_COMMAND_SUBST: usize = 20;
    /// The span starts inside `$(( ... ))`.
    pub const IN_ARITHMETIC: usize = 21;
    /// Unclosed `(`, `{`, `$(` and `$((` before the span on its line, over 8.
    pub const OPEN_DEPTH: usize = 22;
    /// The line has a `$` outside single quotes and comments.
    pub const HAS_VARIABLE: usize = 23;
    /// The line has an unquoted `|`.
    pub const HAS_PIPE: usize = 24;
    /// The line has an unquoted `<` or `>`.
    pub const HAS_REDIRECT: usize = 25;
    /// The line has an unquoted `*` or `?`.
    pub const HAS_GLOB: usize = 26;
    /// The line is inside a heredoc body.
    pub const IN_HEREDOC: usize = 27;
    /// Other diagnostics on the same line, over 8.
    pub const NEIGHBOUR_COUNT: usize = 28;
    /// Another diagnostic of the same rule family is on the same line.
    pub const NEIGHBOUR_SAME_FAMILY: usize = 29;
    /// A `disable=` directive anywhere in the file names this rule code.
    pub const DISABLE_DIRECTIVE: usize = 30;
    /// The first variable in the span was last assigned a literal value.
    pub const LITERAL_VARIABLE: usize = 31;
}

/// Kind of file the diagnostic was raised on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    /// POSIX sh or bash script.
    Shell,
    /// Makefile.
    Makefile,
    /// Dockerfile.
    Dockerfile,
}

/// One lint diagnostic, described without any type from the `bashrs` crate.
#[derive(Debug, Clone, Copy)]
pub struct DiagnosticInput<'a> {
    /// Rule code, for example `SC2086` or `SEC001`.
    pub code: &'a str,
    /// Severity ordinal: 0 lowest, 3 highest. Larger values count as 3.
    pub severity: u8,
    /// First line of the span, 1-based.
    pub start_line: usize,
    /// First column of the span, 1-based, counted in characters.
    pub start_col: usize,
    /// Last line of the span, 1-based.
    pub end_line: usize,
    /// End column of the span, 1-based, counted in characters.
    pub end_col: usize,
    /// Full text of the file.
    pub source: &'a str,
    /// Kind of file.
    pub file_kind: FileKind,
    /// Rule codes of the other diagnostics on the same line.
    pub neighbour_codes: &'a [&'a str],
}

/// Fixed-width feature vector for one diagnostic.
#[derive(Debug, Clone, PartialEq)]
pub struct DiagnosticFeatures {
    /// One value per index in [`idx`], each in `[0, 1]`.
    pub features: [f32; DiagnosticFeatures::SIZE],
}

impl DiagnosticFeatures {
    /// Number of features.
    pub const SIZE: usize = 32;

    /// Extract the feature vector for one diagnostic.
    ///
    /// Total and deterministic: any source text and any span are accepted.
    #[must_use]
    #[contract("lint-triage-v1", equation = "feature_determinism")]
    pub fn extract(input: &DiagnosticInput<'_>) -> Self {
        let mut f = [0.0_f32; Self::SIZE];
        let line = line_text(input.source, input.start_line);
        rule_features(input, &mut f);
        geometry_features(input, line, &mut f);
        context_features(input, line, &mut f);
        history_features(input, line, &mut f);
        Self { features: f }
    }
}

type Vector = [f32; DiagnosticFeatures::SIZE];

fn put(f: &mut Vector, index: usize, value: f32) {
    if let Some(slot) = f.get_mut(index) {
        *slot = value;
    }
}

fn flag(f: &mut Vector, index: usize, on: bool) {
    put(f, index, if on { 1.0 } else { 0.0 });
}

/// `n / cap`, clamped to `[0, 1]`. `cap` of 0 gives 0.
fn ratio(n: usize, cap: usize) -> f32 {
    if cap == 0 {
        return 0.0;
    }
    n.min(cap) as f32 / cap as f32
}

/// Text of a 1-based line; empty when the line does not exist.
fn line_text(source: &str, line: usize) -> &str {
    match line.checked_sub(1) {
        Some(n) => source.lines().nth(n).unwrap_or(""),
        None => "",
    }
}

fn family(code: &str) -> usize {
    let prefix: String = code
        .chars()
        .take_while(char::is_ascii_alphabetic)
        .map(|c| c.to_ascii_uppercase())
        .collect();
    match prefix.as_str() {
        "SC" => idx::FAMILY_SC,
        "SEC" => idx::FAMILY_SEC,
        "DET" => idx::FAMILY_DET,
        "IDEM" => idx::FAMILY_IDEM,
        "MAKE" => idx::FAMILY_MAKE,
        "DOCKER" => idx::FAMILY_DOCKER,
        _ => idx::FAMILY_OTHER,
    }
}

fn code_number(code: &str) -> usize {
    code.chars()
        .skip_while(char::is_ascii_alphabetic)
        .map_while(|c| c.to_digit(10))
        .fold(0_usize, |n, d| {
            n.saturating_mul(10).saturating_add(d as usize)
        })
}

fn rule_features(input: &DiagnosticInput<'_>, f: &mut Vector) {
    let fam = family(input.code);
    flag(f, fam, true);
    put(f, idx::CODE_NUMBER, ratio(code_number(input.code), 9999));
    put(f, idx::SEVERITY, ratio(usize::from(input.severity), 3));
    let kind = match input.file_kind {
        FileKind::Shell => idx::KIND_SHELL,
        FileKind::Makefile => idx::KIND_MAKEFILE,
        FileKind::Dockerfile => idx::KIND_DOCKERFILE,
    };
    flag(f, kind, true);
    put(
        f,
        idx::NEIGHBOUR_COUNT,
        ratio(input.neighbour_codes.len(), 8),
    );
    let same = input.neighbour_codes.iter().any(|c| family(c) == fam);
    flag(f, idx::NEIGHBOUR_SAME_FAMILY, same);
}

fn indent(line: &str) -> usize {
    line.chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .map(|c| if c == '\t' { 4 } else { 1 })
        .sum()
}

fn geometry_features(input: &DiagnosticInput<'_>, line: &str, f: &mut Vector) {
    let total = input.source.lines().count();
    let multi = input.end_line > input.start_line;
    let width = if multi {
        1.0
    } else {
        ratio(input.end_col.saturating_sub(input.start_col), 80)
    };
    put(f, idx::LINE_POSITION, ratio(input.start_line, total));
    put(f, idx::SPAN_WIDTH, width);
    flag(f, idx::MULTI_LINE, multi);
    put(f, idx::LINE_LENGTH, ratio(line.chars().count(), 200));
    put(f, idx::INDENT, ratio(indent(line), 32));
}

/// What kind of nesting a frame of the context stack is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// `$( ... )`
    Subst,
    /// `$(( ... ))` or a `(( ... ))` command
    Arith,
    /// `${ ... }`
    Param,
    /// `( ... )`
    Paren,
    /// `{ ... }`
    Brace,
}

/// One open nesting level and the quote state it interrupted.
#[derive(Debug, Clone, Copy)]
struct Frame {
    kind: Kind,
    outer_double: bool,
}

/// Lexical state at one point of a line.
///
/// `double` is the quote state of the innermost context: a `$( ... )` starts
/// unquoted and the outer string resumes when it closes.
#[derive(Debug, Clone, Default)]
struct LineState {
    single: bool,
    /// The open single-quoted string is `$'...'`, where a backslash escapes.
    ansi: bool,
    double: bool,
    comment: bool,
    stack: Vec<Frame>,
}

/// One character with its neighbours.
#[derive(Debug, Clone, Copy)]
struct Seen {
    i: usize,
    c: char,
    prev: Option<char>,
    next: Option<char>,
    next2: Option<char>,
}

/// Characters after which a `#` starts a comment.
fn is_comment_lead(p: char) -> bool {
    p.is_whitespace() || matches!(p, ';' | '&' | '|' | '(')
}

/// Characters after which `((` opens an arithmetic command.
fn is_command_lead(p: char) -> bool {
    p.is_whitespace() || matches!(p, ';' | '&' | '|')
}

impl LineState {
    fn top(&self) -> Option<Kind> {
        self.stack.last().map(|frame| frame.kind)
    }

    fn count(&self, kind: Kind) -> usize {
        self.stack.iter().filter(|f| f.kind == kind).count()
    }

    fn push(&mut self, kind: Kind) {
        self.stack.push(Frame {
            kind,
            outer_double: self.double,
        });
        if kind != Kind::Param {
            self.double = false;
        }
    }

    fn pop(&mut self) {
        if let Some(frame) = self.stack.pop() {
            if frame.kind != Kind::Param {
                self.double = frame.outer_double;
            }
        }
    }

    /// Consume `s.c`; return how many characters were consumed.
    fn step(&mut self, s: Seen) -> usize {
        if self.comment {
            return 1;
        }
        if self.single {
            return self.step_single(s.c);
        }
        match s.c {
            '\\' => 2,
            '\'' if !self.double => {
                self.single = true;
                1
            }
            '"' => {
                self.double = !self.double;
                1
            }
            '$' => self.dollar(s.next, s.next2),
            '(' if !self.double => self.open_paren(s.prev, s.next),
            '{' if !self.double => {
                self.push(Kind::Brace);
                1
            }
            ')' => self.close_paren(s.next),
            '}' => self.close_brace(),
            '#' if self.starts_comment(s.prev) => {
                self.comment = true;
                1
            }
            _ => 1,
        }
    }

    /// Inside single quotes: only the closing quote matters, plus `\x` in `$'...'`.
    fn step_single(&mut self, c: char) -> usize {
        if self.ansi && c == '\\' {
            return 2;
        }
        if c == '\'' {
            self.single = false;
            self.ansi = false;
        }
        1
    }

    fn dollar(&mut self, next: Option<char>, next2: Option<char>) -> usize {
        match (next, next2) {
            (Some('('), Some('(')) => {
                self.push(Kind::Arith);
                3
            }
            (Some('('), _) => {
                self.push(Kind::Subst);
                2
            }
            (Some('\''), _) if !self.double => {
                self.single = true;
                self.ansi = true;
                2
            }
            (Some('{'), _) => {
                self.push(Kind::Param);
                2
            }
            _ => 1,
        }
    }

    fn open_paren(&mut self, prev: Option<char>, next: Option<char>) -> usize {
        if next == Some('(') && prev.is_none_or(is_command_lead) {
            self.push(Kind::Arith);
            return 2;
        }
        self.push(Kind::Paren);
        1
    }

    /// A `)` closes only the innermost frame, and only outside a string.
    fn close_paren(&mut self, next: Option<char>) -> usize {
        if self.double {
            return 1;
        }
        match self.top() {
            Some(Kind::Arith) if next == Some(')') => {
                self.pop();
                2
            }
            Some(Kind::Subst | Kind::Paren) => {
                self.pop();
                1
            }
            _ => 1,
        }
    }

    fn close_brace(&mut self) -> usize {
        match self.top() {
            Some(Kind::Param) => self.pop(),
            Some(Kind::Brace) if !self.double => self.pop(),
            _ => {}
        }
        1
    }

    fn starts_comment(&self, prev: Option<char>) -> bool {
        !self.double
            && !matches!(self.top(), Some(Kind::Param | Kind::Arith))
            && prev.is_none_or(is_comment_lead)
    }

    /// Text here is live shell: not a comment and not inside single quotes.
    fn is_live(&self) -> bool {
        !self.comment && !self.single
    }

    /// An operator here is a shell operator: live, unquoted, not arithmetic.
    fn is_code(&self) -> bool {
        self.is_live() && !self.double && self.count(Kind::Arith) == 0
    }

    fn depth(&self) -> usize {
        self.stack.len().saturating_sub(self.count(Kind::Param))
    }
}

/// Walk `line`, showing `visit` each consumed character with the state before
/// it. Returns the final state and the character index of the comment `#`.
fn walk(line: &str, mut visit: impl FnMut(Seen, &LineState)) -> (LineState, Option<usize>) {
    let chars: Vec<char> = line.chars().collect();
    let mut st = LineState::default();
    let mut comment_at = None;
    let mut i = 0_usize;
    while let Some(c) = chars.get(i).copied() {
        let seen = Seen {
            i,
            c,
            prev: i.checked_sub(1).and_then(|p| chars.get(p)).copied(),
            next: chars.get(i.saturating_add(1)).copied(),
            next2: chars.get(i.saturating_add(2)).copied(),
        };
        visit(seen, &st);
        let was_comment = st.comment;
        let used = st.step(seen).max(1);
        if st.comment && !was_comment {
            comment_at = Some(i);
        }
        i = i.saturating_add(used);
    }
    (st, comment_at)
}

/// Split a line into its code and its comment text (after the `#`).
fn split_comment(line: &str) -> (&str, Option<&str>) {
    let Some(at) = walk(line, |_, _| {}).1 else {
        return (line, None);
    };
    let Some((byte, _)) = line.char_indices().nth(at) else {
        return (line, None);
    };
    let (code, comment) = line.split_at(byte);
    (code, Some(comment.strip_prefix('#').unwrap_or(comment)))
}

/// What one pass over a line found.
#[derive(Debug, Clone, Default)]
struct LineFacts {
    /// State just before the span's first character.
    at: LineState,
    has_variable: bool,
    has_pipe: bool,
    has_redirect: bool,
    has_glob: bool,
}

impl LineFacts {
    fn note(&mut self, s: Seen, st: &LineState) {
        if !st.is_live() {
            return;
        }
        self.has_variable |= s.c == '$';
        if !st.is_code() {
            return;
        }
        // `||` is a logical operator, not a pipe.
        self.has_pipe |= s.c == '|' && s.prev != Some('|') && s.next != Some('|');
        self.has_redirect |= s.c == '<' || s.c == '>';
        // `${f%.*}` and `${x?msg}` hold pattern operators, not globs.
        let in_param = st.top() == Some(Kind::Param);
        self.has_glob |= (s.c == '*' || s.c == '?') && s.prev != Some('$') && !in_param;
    }
}

/// Scan `line`; `col0` is the 0-based character index where the span starts.
fn scan_line(line: &str, col0: usize) -> LineFacts {
    let mut facts = LineFacts::default();
    let mut at: Option<LineState> = None;
    let (end, _) = walk(line, |s, st| {
        if s.i >= col0 && at.is_none() {
            at = Some(st.clone());
        }
        facts.note(s, st);
    });
    facts.at = at.unwrap_or(end);
    facts
}

fn context_features(input: &DiagnosticInput<'_>, line: &str, f: &mut Vector) {
    let facts = scan_line(line, input.start_col.saturating_sub(1));
    flag(f, idx::IN_DOUBLE_QUOTES, facts.at.double);
    flag(f, idx::IN_SINGLE_QUOTES, facts.at.single);
    flag(f, idx::IN_COMMENT, facts.at.comment);
    flag(f, idx::IN_COMMAND_SUBST, facts.at.count(Kind::Subst) > 0);
    flag(f, idx::IN_ARITHMETIC, facts.at.count(Kind::Arith) > 0);
    put(f, idx::OPEN_DEPTH, ratio(facts.at.depth(), 8));
    flag(f, idx::HAS_VARIABLE, facts.has_variable);
    flag(f, idx::HAS_PIPE, facts.has_pipe);
    flag(f, idx::HAS_REDIRECT, facts.has_redirect);
    flag(f, idx::HAS_GLOB, facts.has_glob);
}

fn is_name_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_'
}

fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Whether `s` is the first `<` of a `<<` heredoc operator (not `<<<`).
fn is_heredoc_operator(s: Seen, st: &LineState) -> bool {
    s.c == '<' && s.prev != Some('<') && s.next == Some('<') && s.next2 != Some('<') && st.is_code()
}

/// Delimiter word of a heredoc opened on this line, if any.
fn heredoc_delimiter(line: &str) -> Option<String> {
    let mut found: Option<usize> = None;
    walk(line, |s, st| {
        if found.is_none() && is_heredoc_operator(s, st) {
            found = Some(s.i.saturating_add(2));
        }
    });
    let rest: String = line.chars().skip(found?).collect();
    let rest = rest.strip_prefix('-').unwrap_or(&rest).trim_start();
    let rest = rest.trim_start_matches(['\'', '"', '\\']);
    if !rest.starts_with(is_name_start) {
        return None;
    }
    Some(rest.chars().take_while(|c| is_name_char(*c)).collect())
}

/// Whether the 1-based `line` is inside a heredoc body.
fn in_heredoc(source: &str, line: usize) -> bool {
    let mut open: Option<String> = None;
    for text in source.lines().take(line.saturating_sub(1)) {
        open = match open {
            Some(delim) if text.trim() == delim => None,
            Some(delim) => Some(delim),
            None => heredoc_delimiter(text),
        };
    }
    open.is_some()
}

/// Whether a `disable=` directive in this line's comment names `code`.
fn directive_names(line: &str, code: &str) -> bool {
    let Some(comment) = split_comment(line).1 else {
        return false;
    };
    let Some((_, rest)) = comment.split_once("disable=") else {
        return false;
    };
    let list = rest.split_whitespace().next().unwrap_or("");
    list.split(',').any(|rule| rule.eq_ignore_ascii_case(code))
}

/// Name of the variable after one `$`, given the text that follows the `$`.
fn variable_name(after_dollar: &str) -> Option<String> {
    let body = after_dollar.strip_prefix('{').unwrap_or(after_dollar);
    if !body.starts_with(is_name_start) {
        return None;
    }
    Some(body.chars().take_while(|c| is_name_char(*c)).collect())
}

/// First variable expanded in the span (or to end of line for an empty span).
/// A `$` that is escaped, in single quotes or in a comment is text.
fn span_variable(input: &DiagnosticInput<'_>, line: &str) -> Option<String> {
    let same_line = input.end_line == input.start_line;
    let width = input.end_col.saturating_sub(input.start_col);
    let start = input.start_col.saturating_sub(1);
    let end = if same_line && width > 0 {
        start.saturating_add(width)
    } else {
        usize::MAX
    };
    let mut dollars: Vec<usize> = Vec::new();
    walk(line, |s, st| {
        if s.c == '$' && s.i >= start && s.i < end && st.is_live() {
            dollars.push(s.i);
        }
    });
    dollars.into_iter().find_map(|at| {
        let from = at.saturating_add(1);
        let after: String = line
            .chars()
            .skip(from)
            .take(end.saturating_sub(from))
            .collect();
        variable_name(&after)
    })
}

/// Right-hand side of a `name=value` assignment on this line, without any
/// trailing comment. Declaration keywords and their `-x` flags are skipped.
fn assignment_value<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let mut text = split_comment(line).0.trim_start();
    let mut declared = false;
    for keyword in ["export ", "readonly ", "local ", "declare "] {
        if let Some(rest) = text.strip_prefix(keyword) {
            text = rest.trim_start();
            declared = true;
        }
    }
    while declared && text.starts_with('-') {
        text = text
            .split_once(char::is_whitespace)
            .map_or("", |(_, rest)| rest.trim_start());
    }
    text.strip_prefix(name)?.strip_prefix('=')
}

/// Whether the last assignment to `name` above the 1-based `line` is a literal.
fn last_assignment_is_literal(source: &str, line: usize, name: &str) -> bool {
    source
        .lines()
        .take(line.saturating_sub(1))
        .filter_map(|text| assignment_value(text, name))
        .last()
        .is_some_and(|value| !value.contains('$') && !value.contains('`'))
}

fn history_features(input: &DiagnosticInput<'_>, line: &str, f: &mut Vector) {
    flag(
        f,
        idx::IN_HEREDOC,
        in_heredoc(input.source, input.start_line),
    );
    let disabled = !input.code.is_empty()
        && input
            .source
            .lines()
            .any(|text| directive_names(text, input.code));
    flag(f, idx::DISABLE_DIRECTIVE, disabled);
    let literal = span_variable(input, line)
        .is_some_and(|name| last_assignment_is_literal(input.source, input.start_line, &name));
    flag(f, idx::LITERAL_VARIABLE, literal);
}

#[cfg(test)]
#[path = "triage_tests.rs"]
mod tests;

#[cfg(kani)]
mod kani_proofs {
    use super::*;

    /// lint-triage-v1 "Feature extraction is deterministic, bounded and total": every graded feature goes
    /// through `ratio` (the flags are 0.0 or 1.0), and `ratio` is finite and within [0, 1] for every count and
    /// every cap, a zero cap included, and it reaches 1 exactly when the count has reached the cap.
    #[kani::proof]
    fn verify_ratio_is_finite_and_in_unit_interval() {
        let n: usize = kani::any();
        let cap: usize = kani::any();
        kani::assume(n <= 1024 && cap <= 1024);
        let r = ratio(n, cap);
        assert!(r.is_finite());
        assert!(r >= 0.0);
        assert!(r <= 1.0);
        if cap == 0 {
            assert!(r == 0.0);
        }
        if cap > 0 && n >= cap {
            assert!(r == 1.0);
        }
    }
}
