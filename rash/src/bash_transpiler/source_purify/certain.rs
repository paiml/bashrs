//! What is certain about a command when it runs: which functions exist, and whether
//! `set -e` ends the script if it fails.

use super::facts::sets_option;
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
}

impl Certain {
    /// Inside a function or a string: nobody knows from where it is called.
    pub(super) fn called(&self) -> Self {
        Self {
            in_order: false,
            is_looked_at: false,
            is_called: true,
            ..self.clone()
        }
    }

    pub(super) fn enter(&mut self, node: &Node, place: Place) {
        let in_order = matches!(
            node.kind,
            Kind::Simple(_) | Kind::Function { .. } | Kind::Group { .. } | Kind::Redirected { .. }
        );
        let negated = matches!(node.kind, Kind::Pipeline { negated: true, .. });
        self.in_order &= in_order;
        if let Kind::Simple(simple) = &node.kind {
            let is_set = simple.argv.first().is_some_and(|w| w.text == "set");
            let mut words = simple.argv.iter().skip(1);
            self.errexit |=
                is_set && self.in_order && words.any(|w| sets_option(w, 'e', "errexit"));
        }
        self.is_looked_at |= negated || matches!(place, Place::Condition | Place::Operand);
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
