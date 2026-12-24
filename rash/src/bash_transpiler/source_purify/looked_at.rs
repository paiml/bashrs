//! Which commands have their result looked at, as in `mkdir lock || exit 1`.
//!
//! `mkdir -p` and `rm -f` succeed where `mkdir` and `rm` fail. That is what a second
//! run needs, but a script that looks at the result would take another way.

use super::status::reads_status;
use crate::bash_parser::shell_ast::*;
use crate::bash_parser::shell_parse::parse_script;
use std::collections::{HashMap, HashSet};
use std::slice::from_ref;

/// Stands for a command that a value names, as in `"$@" || exit 1`
const ANY: &str = "";

#[derive(Debug, Clone, Default)]
pub(super) struct LookedAt {
    /// Where the simple commands start whose result the script looks at
    places: HashSet<usize>,
    /// Words of such commands: each can be the name of a function
    names: HashSet<String>,
}

impl LookedAt {
    /// `is_looked_at` is about the last command of `program`. `readers` are the functions
    /// that use the `$?` from before the call.
    pub(super) fn of(program: &[Node], is_looked_at: bool, readers: &HashSet<String>) -> Self {
        Self::default().and(program, is_looked_at, readers)
    }

    /// The same for the code in a string or in backquotes. Its functions can be called
    /// from the script around it.
    pub(super) fn and(
        &self,
        program: &[Node],
        is_looked_at: bool,
        readers: &HashSet<String>,
    ) -> Self {
        let mut results = Results {
            readers,
            is_elsewhere: false,
            mentioned: HashSet::new(),
            functions: Vec::new(),
            by_name: HashMap::new(),
            looked_at: Self {
                places: HashSet::new(),
                names: self.names.clone(),
            },
        };
        let by = if is_looked_at { By::Script } else { By::Nobody };
        results.list(program, by);
        results.follow_functions()
    }

    pub(super) fn contains(&self, place: usize) -> bool {
        self.places.contains(&place)
    }
}

/// Who looks at the result of a command.
#[derive(Clone, Copy, PartialEq, Eq)]
enum By {
    Nobody,
    Script,
    /// It is the result of this function, or of what `wait` waits for
    CallerOf(usize),
}

struct Results<'a> {
    readers: &'a HashSet<String>,
    /// Inside a string or backquotes, where places count from another start
    is_elsewhere: bool,
    /// Words that can name a function without calling it
    mentioned: HashSet<String>,
    /// The commands that give each function its result
    functions: Vec<LookedAt>,
    by_name: HashMap<String, Vec<usize>>,
    looked_at: LookedAt,
}

impl Results<'_> {
    /// The result of a function that is looked at is the result of these commands.
    fn follow_functions(mut self) -> LookedAt {
        let mut names: Vec<String> = self.looked_at.names.iter().cloned().collect();
        while let Some(name) = names.pop() {
            if name == ANY {
                names.extend(self.mentioned.drain());
            }
            for index in self.by_name.remove(&name).unwrap_or_default() {
                let function = std::mem::take(&mut self.functions[index]);
                self.looked_at.places.extend(function.places);
                self.looked_at.names.extend(function.names.iter().cloned());
                names.extend(function.names);
            }
        }
        self.looked_at
    }

    /// The result of a list is that of its last command. The others are looked at if
    /// the next command uses `$?`.
    fn list(&mut self, nodes: &[Node], by: By) {
        for (at, node) in nodes.iter().enumerate() {
            let next = &nodes[at + 1..];
            let is_read = reads_status(next, self.readers);
            let by = match next {
                _ if is_read => By::Script,
                [] => by,
                _ => By::Nobody,
            };
            self.node(node, by);
        }
    }

    fn node(&mut self, node: &Node, by: By) {
        match &node.kind {
            Kind::Simple(simple) => self.simple(simple, node.span.start, by),
            Kind::Pipeline { stages, .. } => {
                for (at, stage) in stages.iter().enumerate() {
                    let is_last = at + 1 == stages.len();
                    self.node(stage, if is_last { by } else { By::Nobody });
                }
            }
            Kind::AndOr { left, right, .. } => {
                self.node(left, By::Script);
                self.node(right, by);
            }
            Kind::Function { name, body, .. } => self.function(name, body),
            Kind::Background { body } => self.function("wait", body),
            Kind::Redirected { body, redirects } => {
                self.node(body, by);
                self.redirects(redirects);
            }
            _ => self.compound(node, by),
        }
    }

    fn function(&mut self, name: &str, body: &Node) {
        let index = self.functions.len();
        self.functions.push(LookedAt::default());
        self.by_name.entry(name.into()).or_default().push(index);
        self.list(from_ref(body), By::CallerOf(index));
    }

    fn compound(&mut self, node: &Node, by: By) {
        match &node.kind {
            Kind::If {
                cond,
                then_body,
                elifs,
                else_body,
            } => {
                self.list(cond, By::Script);
                self.list(then_body, by);
                for elif in elifs {
                    self.list(&elif.cond, By::Script);
                    self.list(&elif.body, by);
                }
                self.list(else_body.as_deref().unwrap_or_default(), by);
            }
            Kind::Loop { cond, body, .. } => {
                self.list(cond, By::Script);
                let is_read = reads_status(cond, self.readers);
                self.list(body, if is_read { By::Script } else { by });
            }
            Kind::Case { word, arms } => {
                self.words(from_ref(word));
                for arm in arms {
                    self.words(&arm.patterns);
                    self.list(&arm.body, by);
                }
            }
            Kind::For { items, body, .. } => {
                self.words(items.as_deref().unwrap_or_default());
                self.list(body, by);
            }
            Kind::Subshell { body } | Kind::Group { body } | Kind::ArithFor { body, .. } => {
                self.list(body, by);
            }
            Kind::Cond { words } => self.words(words),
            Kind::ArithCmd { inner } => self.parts(inner, By::Nobody),
            _ => {}
        }
    }

    fn simple(&mut self, simple: &Simple, place: usize, by: By) {
        let is_elsewhere = self.is_elsewhere;
        if let Some(looked_at) = self.looked_at_by(by) {
            if !is_elsewhere {
                looked_at.places.insert(place);
            }
            looked_at.names.extend(simple.argv.iter().flat_map(names));
            let command = simple.argv.get(simple.exec_index);
            if command.is_some_and(|word| word.value().is_none()) {
                looked_at.names.insert(ANY.to_string());
            }
        }
        // `x=$(mkdir d)` has the result of the `mkdir`, `echo $(mkdir d)` has that of `echo`
        let by_value = match simple.argv.is_empty() {
            true => by,
            false => By::Nobody,
        };
        for assignment in &simple.assignments {
            let elements = assignment.elements.iter().flatten();
            for word in assignment.value.iter().chain(elements) {
                self.mentioned.extend(names(word));
                self.parts(&word.parts, by_value);
            }
        }
        self.words(&simple.argv);
        self.redirects(&simple.redirects);
        self.strings(simple, by);
    }

    /// The code in the strings of `eval`, `sh -c` and `trap`.
    fn strings(&mut self, simple: &Simple, by: By) {
        let outer = std::mem::replace(&mut self.is_elsewhere, true);
        for embedded in &simple.embedded {
            self.list(&embedded.nodes, by);
        }
        if let [command, action, _, ..] = simple.argv.as_slice() {
            let code = action.value().filter(|_| command.text == "trap");
            if let Some(Ok(nodes)) = code.map(|code| parse_script(&code)) {
                self.list(&nodes, By::Nobody);
            }
        }
        self.is_elsewhere = outer;
    }

    fn looked_at_by(&mut self, by: By) -> Option<&mut LookedAt> {
        match by {
            By::Nobody => None,
            By::Script => Some(&mut self.looked_at),
            By::CallerOf(index) => self.functions.get_mut(index),
        }
    }

    fn redirects(&mut self, redirects: &[Redirect]) {
        for redirect in redirects {
            self.words(redirect.target.as_slice());
            let body = redirect.heredoc.as_ref().map(|h| h.body.0.borrow());
            if let Some(Some(body)) = body.as_deref() {
                self.parts(&body.parts, By::Nobody);
            }
        }
    }

    fn words(&mut self, words: &[Word]) {
        for word in words {
            self.mentioned.extend(names(word));
            self.parts(&word.parts, By::Nobody);
        }
    }

    fn parts(&mut self, parts: &[Part], by: By) {
        for part in parts {
            match part {
                Part::CmdSubst { body, backtick, .. } => {
                    let outer = self.is_elsewhere;
                    self.is_elsewhere |= *backtick;
                    self.list(body, by);
                    self.is_elsewhere = outer;
                }
                Part::Double { parts: inner, .. }
                | Part::Param { inner, .. }
                | Part::Arith { inner, .. } => self.parts(inner, by),
                _ => {}
            }
        }
    }
}

/// What in this word can be the name of a function.
fn names(word: &Word) -> Vec<String> {
    let literal = word.literal();
    let names = literal.split(|c: char| !(c.is_alphanumeric() || c == '_'));
    let names = names.filter(|name| !name.is_empty());
    names.map(str::to_string).collect()
}

/// Whether a folder with this name may be a lock.
pub(super) fn may_be_lock(name: &str) -> bool {
    let name = name
        .to_lowercase()
        .replace("block", "")
        .replace("clock", "");
    name.contains("lock")
}
