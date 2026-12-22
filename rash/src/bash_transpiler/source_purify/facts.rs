//! What is known about the whole script before any of it is edited.

use crate::bash_parser::shell_ast::*;
use std::collections::HashSet;

#[derive(Debug, Default)]
pub(super) struct Facts {
    pub functions: HashSet<String>,
    /// Variables the script sets itself
    pub assigned: HashSet<String>,
    /// Line of the first `a | b`
    pub first_pipeline: Option<usize>,
    pub uses_local: bool,
    /// A string in the script has `\e`, `\x` or `\u`, which `sh` does not know
    pub bash_escapes: bool,
    in_function: bool,
}

impl Facts {
    pub(super) fn of(program: &[Node]) -> Self {
        let mut facts = Self::default();
        facts.nodes(program);
        facts
    }

    fn nodes(&mut self, nodes: &[Node]) {
        nodes.iter().for_each(|n| self.node(n));
    }

    fn node(&mut self, node: &Node) {
        match &node.kind {
            Kind::Simple(simple) => self.simple(simple),
            Kind::Pipeline { stages, .. } => {
                if stages.len() > 1 {
                    self.first_pipeline.get_or_insert(node.line);
                }
                self.nodes(stages);
            }
            Kind::AndOr { left, right, .. } => {
                self.node(left);
                self.node(right);
            }
            Kind::Background { body } | Kind::Coproc { body, .. } => self.node(body),
            Kind::Function { name, body, .. } => {
                self.functions.insert(name.clone());
                let outer = std::mem::replace(&mut self.in_function, true);
                self.node(body);
                self.in_function = outer;
            }
            Kind::Redirected { body, redirects } => {
                self.node(body);
                self.redirects(redirects);
            }
            _ => self.compound(node),
        }
    }

    fn compound(&mut self, node: &Node) {
        match &node.kind {
            Kind::Subshell { body } | Kind::Group { body } => self.nodes(body),
            Kind::If {
                cond,
                then_body,
                elifs,
                else_body,
            } => {
                self.nodes(cond);
                self.nodes(then_body);
                for elif in elifs {
                    self.nodes(&elif.cond);
                    self.nodes(&elif.body);
                }
                self.nodes(else_body.as_deref().unwrap_or_default());
            }
            Kind::Loop { cond, body, .. } => {
                self.nodes(cond);
                self.nodes(body);
            }
            Kind::For { var, items, body } | Kind::Select { var, items, body } => {
                self.assigned.insert(var.clone());
                self.words(items.as_deref().unwrap_or_default());
                self.nodes(body);
            }
            Kind::Case { word, arms } => {
                self.words(std::slice::from_ref(word));
                for arm in arms {
                    self.words(&arm.patterns);
                    self.nodes(&arm.body);
                }
            }
            Kind::ArithFor { inner, body, .. } => {
                self.parts(inner);
                self.nodes(body);
            }
            Kind::ArithCmd { inner } => self.parts(inner),
            Kind::Cond { words } => self.words(words),
            _ => {}
        }
    }

    fn simple(&mut self, simple: &Simple) {
        for assign in &simple.assignments {
            self.assigned.insert(assign.name.clone());
            self.words(assign.value.as_slice());
        }
        self.words(&simple.argv);
        self.redirects(&simple.redirects);
        let name = simple.argv.first().and_then(Word::value);
        let name = name.unwrap_or_default();
        let declares = matches!(name.as_str(), "local" | "declare" | "typeset");
        self.uses_local |= name == "local" || (declares && self.in_function);
        if declares || matches!(name.as_str(), "export" | "readonly" | "read" | "getopts") {
            for word in &simple.argv[1..] {
                let name = word.text.split('=').next().unwrap_or_default();
                self.assigned.insert(name.to_string());
            }
        }
    }

    fn redirects(&mut self, redirects: &[Redirect]) {
        for redirect in redirects {
            self.words(redirect.target.as_slice());
            let body = redirect.heredoc.as_ref().map(|h| h.body.0.borrow());
            if let Some(Some(body)) = body.as_deref() {
                self.parts(&body.parts);
            }
        }
    }

    fn words(&mut self, words: &[Word]) {
        words.iter().for_each(|w| self.parts(&w.parts));
    }

    fn parts(&mut self, parts: &[Part]) {
        for part in parts {
            match part {
                Part::Lit { value, .. } | Part::Single { value, .. } => {
                    self.bash_escapes |= has_bash_escape(value);
                }
                Part::Double { parts, .. } => self.parts(parts),
                Part::Param { inner, .. } | Part::Arith { inner, .. } => self.parts(inner),
                Part::CmdSubst { body, .. } | Part::ProcSubst { body, .. } => self.nodes(body),
                Part::AnsiC { .. } => {}
            }
        }
    }
}

fn has_bash_escape(value: &str) -> bool {
    [r"\e", r"\E", r"\x", r"\u", r"\U"]
        .iter()
        .any(|escape| value.contains(escape))
}
