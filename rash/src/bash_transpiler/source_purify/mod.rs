//! `bashrs purify`: turn a bash script into POSIX sh by editing its source.
//!
//! The script is parsed with the faithful parser (`shell_parse`), and only the
//! text that has to change is replaced. Everything else, such as quoting,
//! comments, redirects and layout, stays exactly as the author wrote it. What
//! POSIX sh cannot do is refused, naming the line and the feature.
//!
//! Contract: `purification-pipeline-v1`, F-PURIFY-012 to F-PURIFY-018.

use crate::bash_parser::shell_ast::*;
use crate::bash_parser::shell_parse::{parse_for_purify, BashOnly};
use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;
use thiserror::Error;

mod arith;
mod builtins;
mod certain;
mod commands;
mod conditions;
mod declarations;
mod facts;
mod handed_on;
mod kept_values;
mod looked_at;
mod loops;
mod operands;
mod own_text;
mod params;
mod quote_bytes;
mod redirects;
mod set_options;
mod sets;
mod status;
mod text;
mod values;
mod variables;
mod words;
mod wrappers;

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests;

#[cfg(test)]
#[allow(clippy::unwrap_used, non_snake_case)]
mod grammar_tests;

#[cfg(test)]
#[allow(clippy::unwrap_used, non_snake_case)]
pub(crate) mod grammar_generator;

#[cfg(test)]
#[allow(clippy::unwrap_used, non_snake_case)]
mod option_tests;

#[cfg(test)]
#[allow(clippy::unwrap_used, non_snake_case)]
mod argument_tests;

#[cfg(test)]
#[allow(clippy::unwrap_used, non_snake_case)]
mod error_tests;
#[cfg(test)]
#[allow(clippy::unwrap_used, non_snake_case)]
mod handed_on_tests;
#[cfg(test)]
#[allow(clippy::unwrap_used, non_snake_case)]
mod kept_values_tests;
#[cfg(test)]
#[allow(clippy::expect_used, non_snake_case)]
mod looked_at_tests;
#[cfg(test)]
#[allow(clippy::unwrap_used, non_snake_case)]
mod name_tests;

#[cfg(test)]
#[allow(non_snake_case)]
mod syntax_tests;

use certain::Certain;
use declarations::assigned_names;
use facts::Facts;
use looked_at::LookedAt;
use params::is_all_arguments;

/// Why a script was not purified.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SourceError {
    #[error("line {line}: cannot parse: {reason}")]
    Unparsed { line: usize, reason: String },
    /// Purifying would change what the script does
    #[error("No POSIX sh equivalent: line {line}: {what}")]
    Unsupported { line: usize, what: String },
    /// A defect in bashrs, caught before the wrong script is written
    #[error("line {line}: purifying the result again changes it; please report this script")]
    Unstable { line: usize },
}

type Res<T> = Result<T, SourceError>;

impl From<SourceError> for crate::models::Error {
    fn from(error: SourceError) -> Self {
        let message = error.to_string();
        match error {
            SourceError::Unsupported { .. } => Self::Unsupported(message),
            SourceError::Unparsed { .. } => Self::CommandFailed { message },
            SourceError::Unstable { .. } => Self::Internal(message),
        }
    }
}

/// Something the author should check, with its line in the original script.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Warning {
    pub line: usize,
    pub message: String,
}

/// Whole lines that purifying rewrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// First line in the original script
    pub line: usize,
    pub before: String,
    pub after: String,
    /// Why, in the order of the script; never empty
    pub reasons: Vec<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Purified {
    pub code: String,
    /// Every rewritten line, in order
    pub changes: Vec<Change>,
    pub warnings: Vec<Warning>,
}

/// Purify a whole script. The result starts with `#!/bin/sh`.
#[contract("purification-pipeline-v1", equation = "purification")]
pub fn purify_source(source: &str) -> Res<Purified> {
    purify_with_guards(source, &BTreeMap::new())
}

/// Purify a whole script. After each top-level assignment to a name in `guards`, add its guard.
pub fn purify_with_guards(source: &str, guards: &BTreeMap<String, String>) -> Res<Purified> {
    let (body, first_line) = text::split_shebang(source)?;
    let (mut editor, program) = Editor::parse(body, first_line, text::is_sh(source))?;
    let facts = Rc::make_mut(&mut editor.facts);
    let errexit = text::starts_with_errexit(source);
    facts.sets_errexit |= errexit;
    editor.certain.errexit = errexit;
    editor.nodes(&program, Place::List)?;
    for node in &program {
        editor.guard_assignment(node, guards);
    }
    let shebang = source.lines().next().filter(|l| l.starts_with("#!"));
    let before = shebang.unwrap_or_default();
    let mut code = text::posix_shebang(source);
    let header = code.trim_end().to_string();
    let (purified, directive) = editor.with_directive(&program);
    code.push_str(&purified);
    if !code.ends_with(['\n', '\\']) {
        code.push('\n');
    }
    check_settled(&code)?;
    editor.warn_of_own_text(source, &code);
    let mut purified = editor.finish(code);
    if let Some(directive) = directive {
        purified.add_directive(directive);
    }
    if before != header {
        let change = Change {
            line: 1,
            before: before.to_string(),
            after: header,
            reasons: vec!["the script now runs with `sh`"],
        };
        purified.changes.insert(0, change);
    }
    Ok(purified)
}

impl Purified {
    /// `directive` is a line more above the first command, whose line may be changed too.
    fn add_directive(&mut self, directive: Change) {
        match self.changes.first_mut() {
            Some(first) if first.line == directive.line => {
                first.after = format!("{}\n{}", text::LOCAL_DIRECTIVE, first.after);
                first.reasons.splice(0..0, directive.reasons);
            }
            _ => self.changes.insert(0, directive),
        }
    }
}

/// Whether the script parses, before any of it is purified.
pub fn check_syntax(source: &str) -> Res<()> {
    let (body, first_line) = text::split_shebang(source)?;
    parse_at(body, first_line, text::is_sh(source)).map(|_| ())
}

/// Purified code must parse, be plain sh, and stay as it is when purified
/// again. A result that fails this is wrong, so it is never written.
fn check_settled(code: &str) -> Res<()> {
    let unstable = |line| SourceError::Unstable { line };
    let (body, first_line) = text::split_shebang(code)?;
    let again = Editor::parse(body, first_line, true).and_then(|(mut editor, program)| {
        editor.nodes(&program, Place::List)?;
        Ok(editor.render_all())
    });
    let again = again.map_err(|e| match e {
        SourceError::Unparsed { line, .. }
        | SourceError::Unsupported { line, .. }
        | SourceError::Unstable { line } => unstable(line),
    })?;
    let differs = body.lines().zip(again.lines()).position(|(a, b)| a != b);
    match differs {
        Some(at) => Err(unstable(at + first_line)),
        None if body.len() != again.len() => Err(unstable(first_line)),
        None => Ok(()),
    }
}

/// Purify a piece of a script, such as a REPL line. No `#!` line is added.
pub fn purify_fragment(source: &str) -> Res<Purified> {
    if source.starts_with("#!") {
        return purify_source(source);
    }
    let (mut editor, program) = Editor::parse(source, 1, false)?;
    editor.nodes(&program, Place::List)?;
    let code = editor.render_all();
    Ok(editor.finish(code))
}

/// Where a command stands, which decides how a test can be written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    /// On its own in a list; `set -e` stops the script if it fails
    List,
    /// In the condition of `if` or `while`
    Condition,
    /// The left side of `&&` or `||`, or anything inside a condition
    Operand,
    /// Anything else that must stay one command
    Single,
    /// The same, in a process of its own: a stage of a pipeline, or before `&`
    Process,
}

struct Editor {
    src: Vec<char>,
    first_line: usize,
    /// Where each line starts
    line_starts: Vec<usize>,
    /// Replacements by their start and end, never overlapping
    edits: BTreeMap<(usize, usize), String>,
    /// Text added at a point
    inserts: BTreeMap<usize, String>,
    facts: Rc<Facts>,
    warnings: Vec<Warning>,
    /// Why the text at a point changes
    reasons: Vec<(usize, &'static str)>,
    in_function: bool,
    in_loop: bool,
    certain: Certain,
    /// Variables the current function has declared so far
    locals: HashSet<String>,
    /// The lines where the script reads its own text
    own_text: Vec<usize>,
    /// The current function; empty outside one
    function: String,
    /// Variables that the script has made readonly so far
    readonly: HashSet<String>,
    /// Lines of the pipelines around the current command
    inside_pipelines: Vec<usize>,
    joins: Joins,
    /// Inside a `"$( )"`, where bash versions read `${x:-$'a b'}` differently
    in_quoted_substitution: bool,
    /// Inside `( )`, `$( )` or backquotes
    is_subshell: bool,
    /// The code cannot be edited: only what sh does in another way counts, not
    /// quotes or `rm -f`
    as_written: bool,
    looked_at: LookedAt,
    /// Where the command or the text in backquotes starts that is read now
    place: usize,
    /// How many functions deep the command is that is looked at, and how many
    /// commands in functions were looked at for one call
    calls: (usize, usize),
    /// This code runs a command that a value names
    runs_a_value: bool,
}

/// What `"$@"` means where the current text is.
#[derive(Clone, Copy, PartialEq)]
enum Joins {
    /// One word for each argument
    No,
    /// One text: bash puts a space between the arguments
    Word,
    /// One text in a here-document, where bash also joins `$*` with a space
    HereDocument,
}

impl Editor {
    fn joining<T>(&mut self, joins: Joins, run: impl FnOnce(&mut Self) -> Res<T>) -> Res<T> {
        let around = std::mem::replace(&mut self.joins, joins);
        let result = run(self);
        self.joins = around;
        result
    }

    fn in_subshell<T>(&mut self, run: impl FnOnce(&mut Self) -> Res<T>) -> Res<T> {
        let around = std::mem::replace(&mut self.is_subshell, true);
        let result = run(self);
        self.is_subshell = around;
        result
    }

    fn quoting<T>(&mut self, quoted: bool, run: impl FnOnce(&mut Self) -> Res<T>) -> Res<T> {
        let around = self.in_quoted_substitution;
        self.in_quoted_substitution |= quoted;
        let result = run(self);
        self.in_quoted_substitution = around;
        result
    }

    fn parse(source: &str, first_line: usize, is_sh: bool) -> Res<(Self, Vec<Node>)> {
        let (program, bash_only) = parse_at(source, first_line, is_sh)?;
        let mut facts = Facts::of(&program, first_line);
        facts.is_sh = is_sh;
        let mut editor = Self::over(source, first_line, Rc::new(facts), false);
        editor.certain.in_order = true;
        editor.looked_at = LookedAt::of(&program, false, &editor.facts.status_readers);
        editor.refuse_noted(&bash_only)?;
        Ok((editor, program))
    }

    fn over(source: &str, first_line: usize, facts: Rc<Facts>, in_function: bool) -> Self {
        let src: Vec<char> = source.chars().collect();
        let newlines = src.iter().enumerate().filter(|(_, c)| **c == '\n');
        let after_newlines = newlines.map(|(at, _)| at + 1);
        Self {
            line_starts: std::iter::once(0).chain(after_newlines).collect(),
            src,
            first_line,
            edits: BTreeMap::new(),
            inserts: BTreeMap::new(),
            facts,
            warnings: Vec::new(),
            reasons: Vec::new(),
            in_function,
            in_loop: false,
            certain: Certain::default(),
            locals: HashSet::new(),
            own_text: Vec::new(),
            function: String::new(),
            readonly: HashSet::new(),
            inside_pipelines: Vec::new(),
            joins: Joins::No,
            in_quoted_substitution: false,
            is_subshell: false,
            as_written: false,
            looked_at: LookedAt::default(),
            place: 0,
            calls: (0, 0),
            runs_a_value: false,
        }
    }

    /// The whole purified text, with the comment that shellcheck needs for `local`. The
    /// comment stands after the header, whose lines a script may print by their numbers.
    fn with_directive(&self, program: &[Node]) -> (String, Option<Change>) {
        let code = self.render_all();
        let is_there = code.contains(text::LOCAL_DIRECTIVE);
        // A script that reads its own text could print the comment too
        if !self.facts.uses_local || !self.own_text.is_empty() || is_there {
            return (code, None);
        }
        let start = program.first().map_or(0, |node| node.span.start);
        let first = self.whole_lines(Span { start, end: start });
        // Nothing before the first command is changed, so `code` starts with the same header
        let end = first.start;
        let header = self.source(Span { start: 0, end });
        let commands = &code[header.len()..];
        let before = self.source(first);
        let change = Change {
            line: self.line_at(end),
            after: format!("{}\n{before}", text::LOCAL_DIRECTIVE),
            before,
            reasons: vec!["`local` is not in the POSIX standard, but every common sh has it"],
        };
        let code = format!("{header}{}\n{commands}", text::LOCAL_DIRECTIVE);
        (code, Some(change))
    }

    /// Purify code held in a string: backticks, `trap` and `eval` arguments.
    /// The string starts at `at`.
    fn nested(&mut self, code: &str, at: usize) -> Res<String> {
        let mut inner = self.inner(code, self.line_at(at))?;
        self.warnings.append(&mut inner.warnings);
        self.own_text.append(&mut inner.own_text);
        inner.reasons.sort_by_key(|(place, _)| *place);
        let reasons = inner.reasons.iter().map(|(_, why)| (at, *why));
        self.reasons.extend(reasons);
        Ok(inner.render_all())
    }

    fn finish(mut self, code: String) -> Purified {
        self.warnings.sort();
        self.warnings.dedup();
        self.reasons.sort_by_key(|(at, _)| *at);
        Purified {
            code,
            changes: self.changes(),
            warnings: self.warnings,
        }
    }

    /// The lines the edits touch, each group once, before and after.
    fn changes(&self) -> Vec<Change> {
        // A here-document body is added after the line that opens it.
        let added = self.inserts.keys().map(|at| at.saturating_sub(1));
        let added = added.map(|at| Span { start: at, end: at });
        let edited = self.edits.keys();
        let edited = edited.map(|&(start, end)| Span { start, end });
        let mut spans: Vec<Span> = edited.chain(added).map(|s| self.whole_lines(s)).collect();
        spans.sort_by_key(|s| s.start);
        let mut groups: Vec<Span> = Vec::new();
        for span in spans {
            match groups.last_mut() {
                Some(last) if span.start <= last.end => last.end = last.end.max(span.end),
                _ => groups.push(span),
            }
        }
        let changes = groups.into_iter().map(|span| {
            let mut after = self.render(span);
            after.push_str(self.added_after(span).trim_end_matches('\n'));
            Change {
                line: self.line_at(span.start),
                before: self.source(span),
                after,
                reasons: self.reasons_in(span),
            }
        });
        changes.filter(|c| c.before != c.after).collect()
    }

    /// Each reason once, in the order of the script. `finish` has sorted them, so a
    /// change does not read the reasons of all the others.
    fn reasons_in(&self, span: Span) -> Vec<&'static str> {
        let first = self.reasons.partition_point(|(at, _)| *at < span.start);
        let inside = self.reasons[first..].iter();
        let inside = inside.take_while(|(at, _)| *at <= span.end);
        let mut reasons = Vec::new();
        for (_, why) in inside {
            if !reasons.contains(why) {
                reasons.push(*why);
            }
        }
        reasons
    }

    /// The here-document bodies added after the whole lines of `span`. One line can
    /// open several.
    fn added_after(&self, span: Span) -> String {
        let mut added = self.inserts.get(&span.end).cloned().unwrap_or_default();
        if let Some(text) = self.inserts.get(&(span.end + 1)) {
            if added.is_empty() {
                added.push('\n');
            }
            added.push_str(text);
        }
        added
    }

    /// `span` widened to whole lines, without the last newline.
    fn whole_lines(&self, span: Span) -> Span {
        let next = self.line_starts.get(self.lines_until(span.end));
        Span {
            start: self.line_starts[self.lines_until(span.start) - 1],
            end: next.map_or(self.src.len(), |start| start - 1),
        }
    }

    /// The number of lines that start at `at` or before, so at least 1.
    fn lines_until(&self, at: usize) -> usize {
        self.line_starts.partition_point(|start| *start <= at)
    }

    // ---- reading and changing the text -----------------------------------

    fn source(&self, span: Span) -> String {
        self.src[span.start..span.end].iter().collect()
    }

    fn line_at(&self, at: usize) -> usize {
        self.first_line + self.lines_until(at) - 1
    }

    /// The text of `span` with the edits made so far.
    fn render(&self, span: Span) -> String {
        let added = self.inserts.range(places_within(span));
        let added = added.map(|(at, text)| (*at, *at, text.as_str()));
        let edited = self.edits_in(span);
        let mut points: Vec<(usize, usize, &str)> = added.chain(edited).collect();
        points.sort_by_key(|(start, _, _)| *start);
        let mut out = String::new();
        let mut at = span.start;
        for (start, end, text) in points {
            out.extend(&self.src[at..start]);
            out.push_str(text);
            at = end;
        }
        out.extend(&self.src[at..span.end]);
        out
    }

    /// The edits made so far inside `span`: start, end and the new text.
    fn edits_in(&self, span: Span) -> impl Iterator<Item = (usize, usize, &str)> {
        let from_here = self.edits.range((span.start, 0)..=(span.end, span.end));
        let edits = from_here.map(|((start, end), text)| (*start, *end, text.as_str()));
        edits.filter(move |(_, end, _)| *end <= span.end)
    }

    fn render_all(&self) -> String {
        let end = self.src.len();
        let mut out = self.render(Span { start: 0, end });
        for (at, text) in &self.inserts {
            if *at == end || *at == 0 {
                out.push_str(text);
            }
        }
        out
    }

    /// Replace `span`, and with it every edit already made inside it. The
    /// reasons for those edits stay, because `text` is made from them.
    fn replace(&mut self, span: Span, text: impl Into<String>, why: &'static str) {
        let text = text.into();
        if text != self.render(span) {
            self.reasons.push((span.start, why));
        }
        self.undo(span);
        self.edits.insert((span.start, span.end), text);
    }

    /// Drop the edits made inside `span`.
    fn undo(&mut self, span: Span) {
        let edits: Vec<_> = self
            .edits_in(span)
            .map(|(start, end, _)| (start, end))
            .collect();
        for edit in edits {
            self.edits.remove(&edit);
        }
        let added = self.inserts.range(places_within(span));
        for at in added.map(|(at, _)| *at).collect::<Vec<_>>() {
            self.inserts.remove(&at);
        }
    }

    /// Add the guard of each annotated variable that `node` assigns, after `node`.
    fn guard_assignment(&mut self, node: &Node, guards: &BTreeMap<String, String>) {
        let Kind::Simple(simple) = &node.kind else {
            return;
        };
        let found: Vec<&str> = assigned_names(simple)
            .into_iter()
            .filter_map(|name| guards.get(name))
            .map(|g| g.trim_end())
            .collect();
        if !found.is_empty() {
            let guarded = format!("{}\n{}", self.render(node.span), found.join("\n"));
            self.replace(
                node.span,
                guarded,
                "the comment above asks for a check of this value",
            );
        }
    }

    fn refuse<T>(&self, line: usize, what: impl Into<String>) -> Res<T> {
        Err(SourceError::Unsupported {
            line,
            what: what.into(),
        })
    }

    fn refuse_at<T>(&self, span: Span, what: impl Into<String>) -> Res<T> {
        self.refuse(self.line_at(span.start), what)
    }

    fn refuse_noted(&self, bash_only: &[BashOnly]) -> Res<()> {
        match bash_only.first() {
            Some(note) => self.refuse(note.line + self.first_line - 1, note.what),
            None => Ok(()),
        }
    }

    fn warn_at(&mut self, span: Span, message: impl Into<String>) {
        self.warnings.push(Warning {
            line: self.line_at(span.start),
            message: message.into(),
        });
    }

    /// In a script for sh: `what` is something that not every sh knows, and no
    /// error where it is not known.
    fn warn_of_bash_syntax(&mut self, span: Span, what: &str) {
        if self.facts.is_sh {
            let message = format!(
                "{what} in a script for sh: shells read it in different ways, this is what \
                 bash does"
            );
            self.warn_at(span, message);
        }
    }

    // ---- commands --------------------------------------------------------

    fn nodes(&mut self, nodes: &[Node], place: Place) -> Res<()> {
        nodes.iter().try_for_each(|n| self.node(n, place))
    }

    fn node(&mut self, node: &Node, place: Place) -> Res<()> {
        self.status_in_sh(node)?;
        self.place = node.span.start;
        let outer = self.in_loop;
        self.in_loop = outer || node.is_loop();
        let Certain {
            in_order,
            is_looked_at,
            ..
        } = self.certain;
        self.certain.enter(node, place);
        let done = self.command(node, place);
        self.certain.leave(node, &self.facts.functions);
        self.certain.in_order = in_order;
        self.certain.is_looked_at = is_looked_at;
        self.in_loop = outer;
        done
    }

    fn command(&mut self, node: &Node, place: Place) -> Res<()> {
        if place != Place::Process {
            self.kept_values(node)?;
        }
        match &node.kind {
            Kind::Simple(simple) => self.simple(simple, node.span),
            Kind::Pipeline { .. } | Kind::AndOr { .. } | Kind::Background { .. } => {
                self.joined(node, place)
            }
            Kind::Subshell { body } => self.in_subshell(|e| e.nodes(body, Place::List)),
            Kind::Group { body } => self.nodes(body, Place::List),
            Kind::If { .. } | Kind::Case { .. } => self.branch(node),
            Kind::Loop { cond, body, .. } => {
                self.nodes(cond, Place::Condition)?;
                self.nodes(body, Place::List)
            }
            Kind::For { var, items, body } => {
                self.check_change(var, node.span);
                self.loop_items(items.as_deref().unwrap_or_default())?;
                self.nodes(body, Place::List)
            }
            Kind::ArithFor {
                inner,
                body,
                header,
            } => self.arith_for(node.span, *header, inner, body, place),
            Kind::ArithCmd { inner } => self.arith_command(node.span, inner),
            Kind::Cond { words } => self.condition(node.span, words, place),
            Kind::Function { name, body, header } => self.function(name, body, *header),
            Kind::Redirected { body, redirects } => {
                self.node(body, place)?;
                self.warn_of_trap_output(body, redirects);
                redirects.iter().try_for_each(|r| self.redirect(r))
            }
            Kind::Select { .. } => self.refuse_at(node.span, "a `select` loop"),
            Kind::Coproc { .. } => self.refuse_at(node.span, "`coproc`"),
        }
    }

    /// Commands joined by `|`, `&&`, `||` or ended by `&`.
    fn joined(&mut self, node: &Node, place: Place) -> Res<()> {
        let in_condition = matches!(place, Place::Condition | Place::Operand);
        match &node.kind {
            Kind::AndOr { left, right, .. } => {
                self.node(left, Place::Operand)?;
                let right_place = if in_condition {
                    Place::Operand
                } else {
                    Place::Single
                };
                self.node(right, right_place)
            }
            Kind::Pipeline {
                timed,
                stages,
                both,
                ..
            } => {
                if *timed {
                    return self.refuse_at(node.span, "the `time` keyword");
                }
                for pipe in both {
                    self.replace(*pipe, "2>&1 |", "sh has no `|&`");
                }
                if stages.len() > 1 {
                    self.inside_pipelines.push(self.first_line + node.line - 1);
                }
                let place = if stages.len() > 1 {
                    Place::Process
                } else {
                    Place::Single
                };
                stages.iter().try_for_each(|s| self.node(s, place))?;
                if stages.len() > 1 {
                    self.inside_pipelines.pop();
                }
                Ok(())
            }
            Kind::Background { body } => {
                let is_negated = matches!(body.kind, Kind::Pipeline { negated: true, .. });
                if is_negated && !self.facts.is_sh {
                    let what = "`!` before a command that ends with `&`, which bash ignores";
                    return self.refuse_at(body.span, what);
                }
                self.kept_values_before_and(body)?;
                self.node(body, Place::Process)
            }
            _ => Ok(()),
        }
    }

    fn branch(&mut self, node: &Node) -> Res<()> {
        match &node.kind {
            Kind::If {
                cond,
                then_body,
                elifs,
                else_body,
            } => {
                self.nodes(cond, Place::Condition)?;
                self.nodes(then_body, Place::List)?;
                for elif in elifs {
                    self.nodes(&elif.cond, Place::Condition)?;
                    self.nodes(&elif.body, Place::List)?;
                }
                self.nodes(else_body.as_deref().unwrap_or_default(), Place::List)
            }
            Kind::Case { word, arms } => {
                // `case $- in *i*)` gives the same answer in both shells
                if word.text.trim_matches('"') != "$-" {
                    self.unsplit_word(word)?;
                }
                arms.iter().try_for_each(|arm| self.arm(arm))
            }
            _ => Ok(()),
        }
    }

    fn arm(&mut self, arm: &Arm) -> Res<()> {
        for pattern in &arm.patterns {
            // bash compares with one of the arguments, not with all of them
            let quotes_all = |part: &Part| matches!(part, Part::Double { parts, .. } if parts.iter().any(is_all_arguments));
            if pattern.parts.iter().any(quotes_all) {
                return self.refuse_at(pattern.span, format!("the pattern `{}`", pattern.text));
            }
            self.pattern_word(pattern)?;
        }
        self.nodes(&arm.body, Place::List)?;
        match arm.terminator.as_deref() {
            Some(end @ (";&" | ";;&")) => {
                let line = arm
                    .patterns
                    .first()
                    .map_or(1, |p| self.line_at(p.span.start));
                self.refuse(line, format!("a `case` arm that ends in `{end}`"))
            }
            _ => Ok(()),
        }
    }

    fn function(&mut self, name: &str, body: &Node, header: Span) -> Res<()> {
        if !text::is_name(name) {
            return self.refuse_at(header, format!("the function name `{name}`"));
        }
        let written = self.source(header);
        if written.starts_with("function") && !written.starts_with(&format!("{name}(")) {
            let gap = if written.ends_with([' ', '\t']) {
                " "
            } else {
                ""
            };
            self.replace(
                header,
                format!("{name}(){gap}"),
                "sh has no `function` keyword",
            );
        }
        self.certain.define(name);
        let in_body = self.certain.called();
        let outside = std::mem::replace(&mut self.certain, in_body);
        let outer = std::mem::replace(&mut self.in_function, true);
        let outer_loop = std::mem::replace(&mut self.in_loop, false);
        let outer_locals = std::mem::take(&mut self.locals);
        let outer_name = std::mem::replace(&mut self.function, name.to_string());
        let done = self.node(body, Place::Single);
        self.certain = outside.after_body(&self.certain);
        self.function = outer_name;
        self.in_function = outer;
        self.in_loop = outer_loop;
        self.locals = outer_locals;
        done
    }
}

/// The places after the start of `span` and before its end
fn places_within(span: Span) -> std::ops::Range<usize> {
    let start = span.start + 1;
    start..span.end.max(start)
}

fn parse_at(source: &str, first_line: usize, sh: bool) -> Res<(Vec<Node>, Vec<BashOnly>)> {
    parse_for_purify(source, sh).map_err(|e| SourceError::Unparsed {
        line: e.line + first_line - 1,
        reason: e.reason,
    })
}
