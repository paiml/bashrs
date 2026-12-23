//! Where `$?` is not the same in bash and in sh.
//!
//! bash sets `$?` when a `$(...)` in the same command ends, and dash keeps the
//! status of the command before. Where one bash command becomes several in sh,
//! each of them sets `$?` for the next.

use super::{Editor, Res};
use crate::bash_parser::shell_ast::*;
use std::slice::from_ref;

const SUBSTITUTION: &str =
    "`$?` after a `$(...)` in the same command, where sh still has the older status";
const FIRST_TEST: &str =
    "`$?` after the first test of a `[[ ]]`, where sh has the status of that test";
const LOOP_TEST: &str =
    "`$?` that a `for ((...))` loop reads first, where sh has the status of its own test";

impl Editor {
    /// Refuse a command that reads another `$?` in sh than in bash.
    pub(super) fn status_in_sh(&self, node: &Node) -> Res<()> {
        if self.facts.is_sh {
            return Ok(());
        }
        let mut status = Status::default();
        status.first(from_ref(node));
        match status.changed {
            Some((span, what)) => self.refuse_at(span, what),
            None => Ok(()),
        }
    }

    /// The test of a `for ((...))` runs after a command that sh has and bash
    /// has not.
    pub(super) fn status_in_loop_test(&self, test: &str, header: Span) -> Res<()> {
        if ["$?", "${?"].iter().any(|status| test.contains(status)) {
            return self.refuse_at(header, LOOP_TEST);
        }
        Ok(())
    }
}

/// Follows one command in the order in which bash expands it.
#[derive(Default)]
struct Status {
    /// What has set `$?` since the command began, in one of the shells only
    set_by: Option<&'static str>,
    /// The first `$?` after that
    changed: Option<(Span, &'static str)>,
    /// There is a `$?` that has the status from before the command
    from_before: bool,
}

impl Status {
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
                        self.read(*span);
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
        let mut inside = Status::default();
        inside.first(body);
        if inside.from_before {
            self.read(span);
        }
        self.set_by = self.set_by.or(Some(SUBSTITUTION));
    }

    fn read(&mut self, span: Span) {
        match self.set_by {
            Some(what) => self.changed = self.changed.or(Some((span, what))),
            None => self.from_before = true,
        }
    }
}

/// `$?`, `${?}`, `${?:-a}` and `${#?}`
fn is_status(expansion: &str) -> bool {
    expansion
        .trim_start_matches(['$', '{'])
        .trim_start_matches('#')
        .starts_with('?')
}
