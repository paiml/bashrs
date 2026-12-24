//! Where `$?` is not the same in bash and in sh.
//!
//! bash sets `$?` when a `$(...)` in the same command ends, and dash keeps the
//! status of the command before. Where one bash command becomes several in sh,
//! each of them sets `$?` for the next. `exit`, `return` and the functions of the
//! script may use `$?` too, without a word of it in the command.

use super::{Editor, Res};
use crate::bash_parser::shell_ast::*;
use crate::bash_parser::shell_parse::parse_script;
use std::collections::HashSet;
use std::slice::from_ref;

const SUBSTITUTION: &str =
    "after a `$(...)` in the same command, where sh still has the older status";
const FIRST_TEST: &str = "after the first test of a `[[ ]]`, where sh has the status of that test";
const LOOP_TEST: &str =
    "at the start of a `for ((...))` loop, where sh has the status of the loop's own test";

const SET_E: &str =
    "at the start of a `$(...)` under `set -e`, where sh has the status of an added `set +e`";

impl Editor {
    /// Refuse a command that uses another `$?` in sh than in bash.
    pub(super) fn status_in_sh(&self, node: &Node) -> Res<()> {
        if self.facts.is_sh {
            return Ok(());
        }
        let mut status = self.status_now();
        status.first(from_ref(node));
        match status.changed {
            Some((span, what)) => self.refuse_at(span, what),
            None => Ok(()),
        }
    }

    /// The commands of a `$(...)` that gets a `set +e` in front.
    pub(super) fn status_after_set(&self, body: &[Node], span: Span) -> Res<()> {
        match self.status_now().start(body) {
            Some(what) => self.refuse_at(span, format!("{what} {SET_E}")),
            None => Ok(()),
        }
    }

    fn status_now(&self) -> Status<'_> {
        Status {
            readers: Some(&self.facts.status_readers),
            ..Status::default()
        }
    }

    /// The test of a `for ((...))` runs after a command that sh has and bash
    /// has not.
    pub(super) fn status_in_loop_test(&self, test: &str, header: Span) -> Res<()> {
        if names_status(test) {
            return self.refuse_at(header, format!("`$?` {LOOP_TEST}"));
        }
        Ok(())
    }
}

/// Whether the body of a function uses the `$?` from before the call, and which
/// commands it may run while `$?` is still that one.
pub(super) fn beginning(body: &Node) -> (bool, Vec<String>) {
    let mut status = Status::default();
    status.first(from_ref(body));
    (status.from_before.is_some(), status.early)
}

/// Whether the first of these commands uses the `$?` from before it.
pub(super) fn reads_status(commands: &[Node], readers: &HashSet<String>) -> bool {
    let mut status = Status {
        readers: Some(readers),
        ..Status::default()
    };
    status.first(commands);
    status.from_before.is_some()
}

/// Follows one command in the order in which bash expands it.
#[derive(Default)]
struct Status<'f> {
    /// The functions that use the `$?` from before the call
    readers: Option<&'f HashSet<String>>,
    /// What has set `$?` since the command began, in one of the shells only
    set_by: Option<&'static str>,
    /// The first use of `$?` after that
    changed: Option<(Span, String)>,
    /// What uses the `$?` from before the command
    from_before: Option<String>,
    /// The commands that start while `$?` is the one from before
    early: Vec<String>,
}

impl Status<'_> {
    /// The first command of a list, which sees the `$?` from before the list.
    fn first(&mut self, nodes: &[Node]) {
        let Some(node) = nodes.first() else { return };
        match &node.kind {
            Kind::Simple(simple) => self.simple(simple),
            Kind::Pipeline { stages, .. } => stages.iter().for_each(|s| self.stage(s)),
            Kind::AndOr { left: body, .. } | Kind::Background { body } => {
                self.first(from_ref(body))
            }
            Kind::Subshell { body }
            | Kind::Group { body }
            | Kind::If { cond: body, .. }
            | Kind::Loop { cond: body, .. } => self.first(body),
            Kind::For { items, body, .. } => {
                self.words(items.iter().flatten());
                self.first(body);
            }
            Kind::Case { word, arms } => self.case(word, arms),
            Kind::ArithCmd { inner } => self.parts(inner),
            Kind::ArithFor { inner, body, .. } => {
                self.parts(inner);
                self.set_by = Some(LOOP_TEST);
                self.first(body);
            }
            Kind::Cond { words } => self.condition(words),
            Kind::Redirected { body, redirects } => {
                self.redirects(redirects);
                self.first(from_ref(body));
            }
            Kind::Function { .. } | Kind::Select { .. } | Kind::Coproc { .. } => {}
        }
    }

    fn simple(&mut self, simple: &Simple) {
        self.words(&simple.argv);
        for assignment in &simple.assignments {
            self.words(&assignment.value);
            self.words(assignment.elements.iter().flatten());
        }
        self.redirects(&simple.redirects);
        if let Some((command, arguments)) = simple.argv.split_first() {
            self.command(command, arguments);
        }
    }

    /// A command may use `$?` without showing it.
    fn command(&mut self, command: &Word, arguments: &[Word]) {
        let name = command.value().unwrap_or_default();
        let uses_status = match name.as_str() {
            "exit" | "return" => arguments.is_empty(),
            "eval" => self.eval_uses_status(arguments),
            _ => self.readers.is_some_and(|readers| readers.contains(&name)),
        };
        if uses_status {
            self.read(command.span, &format!("`{name}`, which uses `$?`,"));
        } else if self.set_by.is_none() {
            self.early.push(name);
        }
    }

    /// The text of an `eval` starts with the `$?` of this moment.
    fn eval_uses_status(&mut self, arguments: &[Word]) -> bool {
        let text: Option<Vec<String>> = arguments.iter().map(Word::value).collect();
        if let Some(Ok(commands)) = text.map(|text| parse_script(&text.join(" "))) {
            return self.start(&commands).is_some();
        }
        // Text with a variable in it: any mention counts
        let is_reader = |word: &str| self.readers.is_some_and(|names| names.contains(word));
        arguments.iter().any(|argument| {
            let mut words = argument
                .text
                .split(|c: char| !(c.is_alphanumeric() || c == '_'));
            names_status(&argument.text) || words.any(is_reader)
        })
    }

    /// Each command of a pipeline starts with the `$?` from before it.
    fn stage(&mut self, stage: &Node) {
        let before = self.set_by;
        self.first(from_ref(stage));
        self.set_by = before;
    }

    fn case(&mut self, word: &Word, arms: &[Arm]) {
        self.parts(&word.parts);
        self.words(arms.iter().flat_map(|arm| &arm.patterns));
        let before = self.set_by;
        for arm in arms {
            self.first(&arm.body);
            self.set_by = before;
        }
    }

    fn condition(&mut self, words: &[Word]) {
        for word in words {
            self.parts(&word.parts);
            if ["&&", "||"].contains(&word.text.as_str()) {
                self.set_by = Some(FIRST_TEST);
            }
        }
    }

    fn redirects(&mut self, redirects: &[Redirect]) {
        for redirect in redirects {
            self.words(&redirect.target);
            if let Some(heredoc) = &redirect.heredoc {
                if let Some(body) = &*heredoc.body.0.borrow() {
                    self.parts(&body.parts);
                }
            }
        }
    }

    fn words<'w>(&mut self, words: impl IntoIterator<Item = &'w Word>) {
        words.into_iter().for_each(|word| self.parts(&word.parts));
    }

    fn parts(&mut self, parts: &[Part]) {
        for part in parts {
            match part {
                Part::Double { parts, .. } | Part::Arith { inner: parts, .. } => self.parts(parts),
                Part::Param { raw, inner, span } => {
                    if is_status(raw) {
                        self.read(*span, "`$?`");
                    }
                    self.parts(inner);
                }
                Part::CmdSubst { body, span, .. } => self.substitution(body, *span),
                Part::Lit { .. }
                | Part::Single { .. }
                | Part::AnsiC { .. }
                | Part::ProcSubst { .. } => {}
            }
        }
    }

    /// The commands in `$(...)` start with the `$?` of this moment.
    fn substitution(&mut self, body: &[Node], span: Span) {
        if let Some(what) = self.start(body) {
            self.read(span, &what);
        }
        self.set_by = self.set_by.or(Some(SUBSTITUTION));
    }

    /// Commands that start with the `$?` of this moment. Says what of them uses it.
    fn start(&mut self, commands: &[Node]) -> Option<String> {
        let mut inside = Status {
            readers: self.readers,
            ..Status::default()
        };
        inside.first(commands);
        if self.set_by.is_none() {
            self.early.append(&mut inside.early);
        }
        inside.from_before
    }

    fn read(&mut self, span: Span, what: &str) {
        match self.set_by {
            Some(when) => {
                let first = (span, format!("{what} {when}"));
                self.changed.get_or_insert(first);
            }
            None => self.from_before = Some(what.to_string()),
        }
    }
}

fn names_status(code: &str) -> bool {
    ["$?", "${?", "${#?"]
        .iter()
        .any(|status| code.contains(status))
}

/// `$?`, `${?}`, `${?:-a}` and `${#?}`
fn is_status(expansion: &str) -> bool {
    expansion
        .trim_start_matches(['$', '{'])
        .trim_start_matches('#')
        .starts_with('?')
}
