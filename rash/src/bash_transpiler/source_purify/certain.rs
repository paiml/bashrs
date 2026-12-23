//! What is certain about a command when it runs: which functions exist, and whether
//! `set -e` ends the script if it fails.

use super::commands::can_fail;
use super::handed_on::after_command;
use super::set_options::SetOptions;
use super::{Editor, Place};
use crate::bash_parser::shell_ast::*;
use std::collections::HashSet;

#[derive(Debug, Clone, Default)]
pub(super) struct Certain {
    /// The command runs in the order of the text: it is in no branch, loop, function,
    /// pipeline or `( )`
    pub in_order: bool,
    /// The script looks at its status, as in `if` or before `||`
    pub is_looked_at: bool,
    /// The command is in a function or a string, which `if` or `||` may call
    is_called: bool,
    /// `set -e` has run
    pub errexit: bool,
    /// Functions that have been defined
    functions: HashSet<String>,
    /// Code that nobody can read here has run: it can turn `set -e` off and remove functions
    is_lost: bool,
    /// The same in a function, so a call of one can do it
    is_lost_by_calls: bool,
}

impl Certain {
    /// Inside a function or a string: nobody knows from where it is called.
    pub(super) fn called(&self) -> Self {
        Self {
            in_order: false,
            is_looked_at: false,
            is_called: true,
            is_lost: false,
            ..self.clone()
        }
    }

    pub(super) fn enter(&mut self, node: &Node, place: Place) {
        let in_order = match &node.kind {
            Kind::Simple(_) | Kind::Function { .. } | Kind::Group { .. } => true,
            Kind::Redirected { redirects, .. } => !redirects.iter().any(can_fail),
            _ => false,
        };
        let negated = matches!(node.kind, Kind::Pipeline { negated: true, .. });
        self.in_order &= in_order;
        if let Kind::Simple(simple) = &node.kind {
            if let Some((_, words)) = simple.argv.split_first().filter(|(w, _)| w.text == "set") {
                let is_sure = self.in_order && !simple.redirects.iter().any(can_fail);
                self.errexit |= is_sure && SetOptions::of(words).turns_on("e", "errexit");
            }
        }
        self.is_looked_at |= negated || matches!(place, Place::Condition | Place::Operand);
    }

    /// After a command that runs code from elsewhere, or a function that does
    pub(super) fn leave(&mut self, node: &Node, functions: &HashSet<String>) {
        let Kind::Simple(simple) = &node.kind else {
            return;
        };
        let Some(command) = after_command(&simple.argv).first() else {
            return;
        };
        let loses = match command.value().as_deref() {
            None | Some("eval" | "." | "source") => true,
            Some(name) => self.is_lost_by_calls && functions.contains(name),
        };
        if loses {
            self.is_lost = true;
            self.errexit = false;
            self.functions.clear();
        }
    }

    /// After the definition of a function; `body` is what was certain at its end.
    pub(super) fn after_body(self, body: &Self) -> Self {
        let is_lost_by_calls = self.is_lost_by_calls || body.is_lost || body.is_lost_by_calls;
        Self {
            is_lost_by_calls,
            ..self
        }
    }

    pub(super) fn define(&mut self, name: &str) {
        if self.in_order {
            self.functions.insert(name.to_string());
        }
    }
}

impl Editor {
    /// Whether the script ends if this command fails.
    pub(super) fn ends_on_failure(&self) -> bool {
        // bash turns `set -e` off in `$( )`
        let is_on = self.certain.errexit && !self.facts.unsets_errexit && !self.is_subshell;
        is_on && !self.certain.is_looked_at && !self.certain.is_called
    }

    /// Whether `set -e` can end the script here.
    pub(super) fn can_end_on_failure(&self) -> bool {
        self.facts.sets_errexit && !self.certain.is_looked_at
    }

    /// Whether this name is certainly a function here.
    pub(super) fn is_surely_function(&self, name: &str) -> bool {
        let is_removed = |name: &str| self.facts.removed.contains(name);
        self.certain.functions.contains(name) && !is_removed(name) && !is_removed("")
    }
}
