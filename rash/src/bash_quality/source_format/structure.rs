//! Reads from the syntax tree how each line of a script should be indented, and
//! which function headers and `then`/`do` lines to rewrite.

use super::super::formatter_config::FormatterConfig;
use crate::bash_parser::shell_ast::*;

/// How a line gets its indentation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Rule {
    Top,
    /// `extra` levels deeper than an earlier line. `closes` marks `fi`, `else`,
    /// `}` and the like: a comment above one belongs to the block it ends.
    Under {
        line: usize,
        extra: usize,
        closes: bool,
    },
    /// The line starts inside a quoted string or a word.
    Keep,
    /// The whole line stays as written, blanks at its end included.
    Verbatim,
}

pub(super) struct Structure {
    pub rules: Vec<Rule>,
    pub edits: Vec<(Span, String)>,
}

pub(super) fn read(chars: &[char], nodes: &[Node], config: &FormatterConfig) -> Structure {
    // The first pass finds the here-documents, whose text can look like keywords.
    let here_documents = Reader::new(chars, config, Vec::new())
        .read(nodes)
        .here_documents;
    let mut reader = Reader::new(chars, config, here_documents).read(nodes);
    for (first, last) in std::mem::take(&mut reader.here_documents) {
        reader.paint(first, last, Rule::Verbatim);
    }
    Structure {
        rules: reader.rules,
        edits: reader.edits,
    }
}

/// Offsets at which the lines start.
pub(super) fn line_starts(chars: &[char]) -> Vec<usize> {
    let after_newline = chars.iter().enumerate().filter(|(_, c)| **c == '\n');
    std::iter::once(0)
        .chain(after_newline.map(|(i, _)| i + 1))
        .collect()
}

pub(super) fn is_blank(c: char) -> bool {
    c == ' ' || c == '\t'
}

struct Reader<'a> {
    chars: &'a [char],
    config: &'a FormatterConfig,
    starts: Vec<usize>,
    rules: Vec<Rule>,
    edits: Vec<(Span, String)>,
    /// First and last line of each here-document found so far
    here_documents: Vec<(usize, usize)>,
    /// The here-documents of the whole script, if known
    known: Vec<(usize, usize)>,
    /// Inside a statement below `# bashrs-fmt-ignore`
    ignored: bool,
    /// `function f` must stay: in ksh the two forms differ, and where `f` is
    /// an alias, `f()` is a syntax error.
    keeps_headers: bool,
}

impl<'a> Reader<'a> {
    fn new(chars: &'a [char], config: &'a FormatterConfig, known: Vec<(usize, usize)>) -> Self {
        let starts = line_starts(chars);
        let first_line: String = chars.iter().take_while(|c| **c != '\n').collect();
        let is_ksh = first_line.starts_with("#!") && first_line.contains("ksh");
        let alias: Vec<char> = "alias".chars().collect();
        let has_aliases = chars.windows(alias.len()).any(|text| text == alias);
        Self {
            chars,
            config,
            rules: vec![Rule::Top; starts.len()],
            starts,
            edits: Vec::new(),
            here_documents: Vec::new(),
            known,
            ignored: false,
            keeps_headers: is_ksh || has_aliases,
        }
    }

    fn read(mut self, nodes: &[Node]) -> Self {
        self.list(nodes, Rule::Top);
        self
    }

    fn line_of(&self, at: usize) -> usize {
        self.starts.partition_point(|start| *start <= at) - 1
    }

    fn starts_line(&self, at: usize) -> bool {
        let start = self.starts[self.line_of(at)];
        self.chars[start..at].iter().all(|c| is_blank(*c))
    }

    fn paint(&mut self, first: usize, last: usize, rule: Rule) {
        for line in first..=last.min(self.rules.len() - 1) {
            self.rules[line] = rule;
        }
    }

    /// The lines after the one with `span.start`, up to the end of `span`
    fn paint_rest(&mut self, span: Span, rule: Rule) {
        let last = self.line_of(span.end.max(span.start + 1) - 1);
        self.paint(self.line_of(span.start) + 1, last, rule);
    }

    fn paint_token(&mut self, at: usize, rule: Rule) {
        if self.starts_line(at) {
            let line = self.line_of(at);
            // A rule never points at its own line.
            if !matches!(rule, Rule::Under { line: other, .. } if other >= line) {
                self.rules[line] = rule;
            }
        }
    }

    fn list(&mut self, nodes: &[Node], rule: Rule) {
        for node in nodes {
            self.paint_token(node.span.start, rule);
            if self.is_marked(node) {
                let outer = std::mem::replace(&mut self.ignored, true);
                self.node(node);
                self.ignored = outer;
                let (first, last) = (self.line_of(node.span.start), self.line_of(node.span.end));
                self.paint(first, last, Rule::Verbatim);
            } else {
                self.node(node);
            }
        }
    }

    /// Whether the line above says to leave this statement alone.
    fn is_marked(&self, node: &Node) -> bool {
        let line = self.line_of(node.span.start);
        if line == 0 || !self.starts_line(node.span.start) {
            return false;
        }
        let above = &self.chars[self.starts[line - 1]..self.starts[line]];
        let above: String = above.iter().collect();
        above.trim().starts_with("# bashrs-fmt-ignore")
    }

    fn node(&mut self, node: &Node) {
        let span = node.span;
        let line = self.line_of(span.start);
        self.paint_rest(span, deeper(line, 1));
        match &node.kind {
            Kind::Simple(simple) => self.simple(simple),
            Kind::Pipeline { stages, .. } => stages.iter().for_each(|n| self.part_of(n, span)),
            Kind::AndOr { left, right, .. } => {
                self.part_of(left, span);
                self.part_of(right, span);
            }
            Kind::Background { body } | Kind::Coproc { body, .. } => self.part_of(body, span),
            Kind::Redirected { body, redirects } => {
                self.part_of(body, span);
                redirects.iter().for_each(|r| self.redirect(r));
            }
            Kind::Function { body, header, .. } => self.function(body, *header, line),
            Kind::ArithCmd { .. } => self.paint_rest(span, Rule::Keep),
            Kind::Cond { words } => {
                words.iter().for_each(|w| self.word(w));
                self.closer(span, "]]", line);
            }
            _ => self.compound(node, line),
        }
    }

    /// A command that is a piece of the one at `whole`.
    fn part_of(&mut self, node: &Node, whole: Span) {
        if node.span.start != whole.start {
            self.paint_token(node.span.start, deeper(self.line_of(whole.start), 1));
        }
        self.node(node);
    }

    fn compound(&mut self, node: &Node, line: usize) {
        let span = node.span;
        match &node.kind {
            Kind::Subshell { body } => {
                self.list(body, deeper(line, 1));
                self.closer(span, ")", line);
            }
            Kind::Group { body } => {
                self.list(body, deeper(line, 1));
                self.closer(span, "}", line);
            }
            Kind::If {
                cond,
                then_body,
                elifs,
                else_body,
            } => {
                self.branch(cond, then_body, line);
                for elif in elifs {
                    self.branch(&elif.cond, &elif.body, line);
                }
                self.list(else_body.as_deref().unwrap_or_default(), deeper(line, 1));
                self.closer(span, "fi", line);
            }
            Kind::Loop { cond, body, .. } => {
                self.list(cond, deeper(line, 1));
                let end = cond.last().map(|n| n.span.end);
                self.loop_body(end, body, span, line);
            }
            Kind::For { items, body, .. } | Kind::Select { items, body, .. } => {
                let items = items.as_deref().unwrap_or_default();
                items.iter().for_each(|w| self.word(w));
                let end = items.last().map(|w| w.span.end);
                self.loop_body(end, body, span, line);
            }
            Kind::ArithFor { body, header, .. } => {
                self.paint_rest(*header, Rule::Keep);
                self.loop_body(Some(header.end), body, span, line);
            }
            Kind::Case { word, arms } => {
                self.word(word);
                arms.iter().for_each(|arm| self.arm(arm, line));
                self.closer(span, "esac", line);
            }
            _ => {}
        }
    }

    /// `cond`, `then`, `body`, and the `elif` or `else` after it
    fn branch(&mut self, cond: &[Node], body: &[Node], line: usize) {
        self.list(cond, deeper(line, 1));
        if let Some(last) = cond.last() {
            self.keyword(last.span.end, "then", line);
        }
        self.list(body, deeper(line, 1));
        if let Some(last) = body.last() {
            self.paint_keyword(last.span.end, &["elif", "else"], line);
        }
    }

    /// `do` or `{`, `body`, and `done` or `}`. `end` is where the header ends;
    /// `for x` and `for x in` are left as they are.
    fn loop_body(&mut self, end: Option<usize>, body: &[Node], span: Span, line: usize) {
        if let Some(end) = end {
            self.keyword(end, "do", line);
        } else if let Some(at) = self.last_before(body, span, "do") {
            self.paint_token(at, closes(line));
        }
        self.list(body, deeper(line, 1));
        self.closer(span, "done", line);
        self.closer(span, "}", line);
    }

    /// The word right before the first command of `body`, if it is `word`
    fn last_before(&self, body: &[Node], span: Span, word: &str) -> Option<usize> {
        let mut end = body.first()?.span.start;
        while end > span.start && self.chars[end - 1].is_whitespace() {
            end -= 1;
        }
        let at = end.checked_sub(word.len())?;
        self.has(at, word).then_some(at)
    }

    fn arm(&mut self, arm: &Arm, line: usize) {
        let Some(last_pattern) = arm.patterns.last().map(|p| p.span.end) else {
            return;
        };
        let body_end = arm.body.last().map_or(last_pattern, |n| n.span.end);
        let terminator = arm.terminator.as_deref().and_then(|text| {
            let from = if arm.body.is_empty() {
                self.next_code(last_pattern)
                    .map_or(last_pattern, |at| at + 1)
            } else {
                body_end
            };
            self.next_code(from).filter(|at| self.has(*at, text))
        });
        // Comments between the pattern and `;;` belong to the arm.
        let to = terminator.unwrap_or(body_end);
        self.paint_rest(
            Span {
                start: last_pattern,
                end: to + 1,
            },
            deeper(line, 2),
        );
        arm.patterns.iter().for_each(|p| self.word(p));
        self.list(&arm.body, deeper(line, 2));
        if let Some(at) = terminator {
            self.paint_token(at, deeper(line, 2));
        }
    }

    fn function(&mut self, body: &Node, header: Span, line: usize) {
        self.paint_token(body.span.start, closes(line));
        self.node(body);
        let starts_with = self.chars.get(body.span.start);
        let braces = starts_with == Some(&'{');
        if !self.config.normalize_functions
            || self.keeps_headers
            || !(braces || starts_with == Some(&'('))
        {
            return;
        }
        let header = Span {
            start: header.start,
            end: body.span.start,
        };
        let written: String = self.chars[header.start..header.end].iter().collect();
        if let Some(name) = function_name(&written) {
            let gap = if self.config.space_before_brace || !braces {
                " "
            } else {
                ""
            };
            self.replace(header, format!("{name}(){gap}"));
        }
    }

    fn simple(&mut self, simple: &Simple) {
        for assign in &simple.assignments {
            self.assign(assign);
        }
        simple.argv.iter().for_each(|w| self.word(w));
        simple.redirects.iter().for_each(|r| self.redirect(r));
    }

    fn assign(&mut self, assign: &Assign) {
        if let Some(value) = &assign.value {
            self.word(value);
        }
        if let Some(elements) = &assign.elements {
            let line = self.line_of(assign.span.start);
            self.paint_rest(assign.span, deeper(line, 1));
            elements.iter().for_each(|w| self.word(w));
            self.closer(assign.span, ")", line);
        }
    }

    fn redirect(&mut self, redirect: &Redirect) {
        if let Some(target) = &redirect.target {
            self.word(target);
        }
        let Some(heredoc) = &redirect.heredoc else {
            return;
        };
        if let Some(body) = heredoc.body.0.borrow().as_ref() {
            let first = body.line.saturating_sub(1);
            // One more line for the delimiter
            self.here_documents.push((first, first + body.lines));
        }
    }

    fn word(&mut self, word: &Word) {
        self.paint_rest(word.span, Rule::Keep);
        self.parts(&word.parts);
    }

    fn parts(&mut self, parts: &[Part]) {
        for part in parts {
            match part {
                Part::Double { parts, .. } => self.parts(parts),
                Part::CmdSubst {
                    backtick: false,
                    body,
                    span,
                    ..
                }
                | Part::ProcSubst { body, span, .. } => {
                    let line = self.line_of(span.start);
                    self.paint_rest(*span, deeper(line, 1));
                    self.list(body, deeper(line, 1));
                    self.closer(*span, ")", line);
                }
                _ => {}
            }
        }
    }

    /// Paint the last word of `span` if it is `text`.
    fn closer(&mut self, span: Span, text: &str, line: usize) {
        if let Some(at) = span.end.checked_sub(text.len()) {
            if at > span.start && self.has(at, text) {
                self.paint_token(at, closes(line));
            }
        }
    }

    /// `then` or `do` after a header that ends at `end`: moved up to the line of
    /// the header if only blanks and one `;` are between them.
    fn keyword(&mut self, end: usize, word: &str, line: usize) {
        let Some(at) = self.paint_keyword(end, &[word], line) else {
            return;
        };
        let gap = &self.chars[end..at];
        let only_space = gap.iter().all(|c| is_blank(*c) || matches!(c, '\n' | ';'));
        let semicolons = gap.iter().filter(|c| **c == ';').count();
        if self.config.inline_then && only_space && semicolons <= 1 && gap.contains(&'\n') {
            let runs_behind = self.chars[end - 1] == '&' && semicolons == 0;
            let separator = if runs_behind { " " } else { "; " };
            self.replace(
                Span {
                    start: end,
                    end: at,
                },
                separator.to_string(),
            );
        }
    }

    /// Paint the next word after `from` if it is one of `words`.
    fn paint_keyword(&mut self, from: usize, words: &[&str], line: usize) -> Option<usize> {
        let at = self.next_code(from)?;
        words.iter().find(|word| self.has(at, word))?;
        self.paint_token(at, closes(line));
        Some(at)
    }

    /// The next character that is not a blank, a comment, a `;` or `&` between
    /// commands, or part of a here-document
    fn next_code(&self, from: usize) -> Option<usize> {
        let mut at = from;
        while let Some(c) = self.chars.get(at) {
            let line = self.line_of(at);
            let here = self.known.iter().find(|(a, b)| (*a..=*b).contains(&line));
            at = match c {
                _ if here.is_some() => self.after_line(here.map_or(line, |(_, last)| *last)),
                '#' => self.after_line(line),
                ';' if self.has(at, ";;") || self.has(at, ";&") => return Some(at),
                ' ' | '\t' | '\n' | '\r' | '\\' | ';' | '&' => at + 1,
                _ => return Some(at),
            };
        }
        None
    }

    fn after_line(&self, line: usize) -> usize {
        self.starts
            .get(line + 1)
            .copied()
            .unwrap_or(self.chars.len())
    }

    fn has(&self, at: usize, text: &str) -> bool {
        let rest = self.chars.get(at..).unwrap_or_default();
        rest.iter().take(text.len()).copied().eq(text.chars())
    }

    fn replace(&mut self, span: Span, text: String) {
        let same = text
            .chars()
            .eq(self.chars[span.start..span.end].iter().copied());
        if !same && !self.ignored {
            self.edits.push((span, text));
        }
    }
}

fn deeper(line: usize, extra: usize) -> Rule {
    Rule::Under {
        line,
        extra,
        closes: false,
    }
}

fn closes(line: usize) -> Rule {
    Rule::Under {
        line,
        extra: 0,
        closes: true,
    }
}

/// The name in `function name`, `function name ()` or `name ()`, if there is
/// nothing else in the header and `name()` is a header too.
fn function_name(header: &str) -> Option<&str> {
    let header = header.trim();
    let after_keyword = header
        .strip_prefix("function")
        .filter(|rest| rest.starts_with(char::is_whitespace));
    let rest = after_keyword.unwrap_or(header).trim_start();
    let end = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || "_-.:".contains(c)))
        .unwrap_or(rest.len());
    let (name, parentheses) = rest.split_at(end);
    let parentheses: String = parentheses.split_whitespace().collect();
    let has_name = name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_');
    let is_header = parentheses == "()" || (parentheses.is_empty() && after_keyword.is_some());
    (has_name && is_header && !RESERVED.contains(&name)).then_some(name)
}

/// Words that start something else when they come first in a command
const RESERVED: &[&str] = &[
    "case", "coproc", "do", "done", "elif", "else", "esac", "fi", "for", "function", "if", "in",
    "select", "then", "time", "until", "while",
];
