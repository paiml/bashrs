//! What is known about the whole script before any of it is edited.

use crate::bash_parser::shell_ast::*;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Default)]
pub(super) struct Facts {
    pub functions: HashSet<String>,
    /// Variables the script sets itself
    pub assigned: HashSet<String>,
    /// Line of each `a | b`
    pipelines: Vec<usize>,
    /// `set -o pipefail` is in the script
    sets_pipefail: bool,
    pub uses_local: bool,
    /// A string in the script has `\e`, `\x` or `\u`, which `sh` does not know
    pub bash_escapes: bool,
    /// The script gives `IFS` a value, not only for one command
    pub sets_ifs: bool,
    /// Variables given a value that has a backslash or that nobody can know
    doubtful: HashSet<String>,
    /// The variables in the values the script gives to each variable
    made_from: HashMap<String, Vec<String>>,
    /// `source` and `eval` can set any variable
    runs_other_code: bool,
    /// `set -e` is in the script
    pub sets_errexit: bool,
    /// The script calls `exit`
    calls_exit: bool,
    /// `trap '...' EXIT`, with an action that may print
    prints_at_exit: bool,
    /// The script is run by `sh`, so it already lives with what `sh` does
    pub is_sh: bool,
    /// Variables for which unset and empty are not the same: `${x-a}`, `-v x`
    pub tested_for_unset: HashSet<String>,
    in_function: bool,
    first_line: usize,
}

impl Facts {
    pub(super) fn of(program: &[Node], first_line: usize) -> Self {
        Self::default().and(program, first_line)
    }

    /// These facts and those of a program held in one of the strings
    pub(super) fn and(&self, program: &[Node], first_line: usize) -> Self {
        let mut facts = self.clone();
        facts.first_line = first_line;
        facts.nodes(program);
        facts
    }

    /// Line of a pipeline that `set -o pipefail` can change when it is run
    /// inside the pipelines on the lines `inside`. Each stage of a pipeline is
    /// a subshell, so a setting made there does not reach that pipeline.
    pub(super) fn pipeline_outside(&self, inside: &[usize]) -> Option<usize> {
        let mut inside = inside.to_vec();
        let mut others = self.pipelines.iter().copied();
        others.find(|line| {
            let known = inside.iter().position(|l| l == line);
            known.map(|at| inside.swap_remove(at)).is_none()
        })
    }

    /// Line of a pipeline in `program` that the script's `pipefail` changes
    pub(super) fn pipefail_reaches(&self, program: &[Node], first_line: usize) -> Option<usize> {
        let held = Self::of(program, first_line);
        held.pipelines
            .first()
            .copied()
            .filter(|_| self.sets_pipefail)
    }

    /// Whether the text of `parts` can have a backslash, as far as the script
    /// shows. File names and `$0` are taken to have none.
    pub(super) fn may_hold_backslash(&self, parts: &[Part]) -> bool {
        holds_backslash(parts, &|name| self.is_doubtful(name, &mut HashSet::new()))
    }

    fn is_doubtful(&self, name: &str, seen: &mut HashSet<String>) -> bool {
        if !self.assigned.contains(name) {
            return !PLAIN_VARIABLES.contains(&name);
        }
        if self.runs_other_code || self.doubtful.contains(name) {
            return true;
        }
        if !seen.insert(name.to_string()) {
            return false;
        }
        let sources = self.made_from.get(name).map_or(&[][..], Vec::as_slice);
        sources.iter().any(|source| self.is_doubtful(source, seen))
    }

    /// Whether bash, which turns `set -e` off inside `$(...)`, can go on after
    /// a failure in `body` where sh stops.
    pub(super) fn errexit_cuts(&self, body: &[Node]) -> bool {
        let applies = self.sets_errexit && !self.is_sh;
        applies && (body.len() > 1 || body.iter().any(|n| self.has_steps(n)))
    }

    /// Whether the script can stop somewhere in the middle and then print from
    /// its EXIT trap.
    pub(super) fn may_print_when_stopped(&self) -> bool {
        self.prints_at_exit && (self.sets_errexit || self.calls_exit) && !self.is_sh
    }

    /// Whether `node` can fail before its last command.
    fn has_steps(&self, node: &Node) -> bool {
        match &node.kind {
            Kind::Simple(simple) => {
                let name = simple.argv.first().map(Word::value);
                name.is_some_and(|name| match name {
                    Some(name) => {
                        self.functions.contains(&name)
                            || matches!(name.as_str(), "." | "source" | "eval")
                    }
                    None => !self.functions.is_empty(),
                })
            }
            Kind::AndOr { left, right, .. } => self.has_steps(left) || self.has_steps(right),
            Kind::Pipeline { stages, .. } => stages.iter().any(|n| self.has_steps(n)),
            Kind::Redirected { body, .. } => self.has_steps(body),
            Kind::Cond { .. } | Kind::ArithCmd { .. } => false,
            _ => true,
        }
    }

    /// `parts` is a value the script gives to `name`.
    fn assign(&mut self, name: &str, parts: &[Part]) {
        self.assigned.insert(name.to_string());
        let sources = RefCell::new(Vec::new());
        let note = |source: &str| {
            sources.borrow_mut().push(source.to_string());
            false
        };
        if holds_backslash(parts, &note) {
            self.doubtful.insert(name.to_string());
        }
        let known = self.made_from.entry(name.to_string()).or_default();
        known.append(&mut sources.into_inner());
    }

    fn nodes(&mut self, nodes: &[Node]) {
        nodes.iter().for_each(|n| self.node(n));
    }

    fn node(&mut self, node: &Node) {
        match &node.kind {
            Kind::Simple(simple) => self.simple(simple),
            Kind::Pipeline { stages, .. } => {
                if stages.len() > 1 {
                    self.pipelines.push(node.line + self.first_line - 1);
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
                match items {
                    Some(items) => items.iter().for_each(|w| self.assign(var, &w.parts)),
                    None => {
                        self.doubtful.insert(var.clone());
                    }
                }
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
            let value = assign.value.as_ref().map_or(&[][..], |w| &w.parts);
            self.assign(&assign.name, value);
            self.sets_ifs |= assign.name == "IFS" && simple.argv.is_empty();
            self.words(assign.value.as_slice());
        }
        self.words(&simple.argv);
        self.redirects(&simple.redirects);
        if let Some((name, arguments)) = simple.argv.split_first() {
            self.command(&name.value().unwrap_or_default(), arguments);
        }
    }

    fn command(&mut self, name: &str, arguments: &[Word]) {
        match name {
            "set" => {
                self.sets_pipefail |= arguments.iter().any(|w| w.text == "pipefail");
                self.sets_errexit |= arguments.iter().any(is_errexit);
            }
            "exit" => self.calls_exit = true,
            "trap" => self.prints_at_exit |= prints_at_exit(arguments),
            "." | "source" | "eval" => self.runs_other_code = true,
            _ => {}
        }
        let declares = matches!(name, "local" | "declare" | "typeset");
        self.uses_local |= name == "local" || (declares && self.in_function);
        let reads = matches!(name, "read" | "getopts");
        if declares || reads || matches!(name, "export" | "readonly") {
            self.arguments(arguments, reads);
        }
    }

    /// The variables that a command such as `export` or `read` sets.
    fn arguments(&mut self, words: &[Word], reads: bool) {
        for word in words {
            let variable = word.text.split('=').next().unwrap_or_default();
            self.assign(variable, &word.parts);
            self.sets_ifs |= word.text.starts_with("IFS=");
            if reads {
                self.doubtful.insert(variable.to_string());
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
        for pair in words.windows(2).filter(|w| w[0].text == "-v") {
            self.tested_for_unset.insert(pair[1].text.clone());
        }
        words.iter().for_each(|w| self.parts(&w.parts));
    }

    fn parts(&mut self, parts: &[Part]) {
        for part in parts {
            match part {
                Part::Lit { value, .. } | Part::Single { value, .. } => {
                    self.bash_escapes |= has_bash_escape(value);
                }
                Part::Double { parts, .. } => self.parts(parts),
                Part::Param { raw, inner, .. } => {
                    let name = raw.trim_start_matches("${");
                    let end = name.find(['-', '+', '?', '=']).unwrap_or_default();
                    // Not `${x:-a}`, which takes unset and empty as one
                    self.tested_for_unset.insert(name[..end].to_string());
                    if let Some((name, _)) = raw.trim_start_matches("${").split_once('=') {
                        // `${name:=value}`
                        self.doubtful.insert(name.trim_end_matches(':').to_string());
                    }
                    self.parts(inner);
                }
                Part::Arith { inner, .. } => self.parts(inner),
                Part::CmdSubst { body, .. } | Part::ProcSubst { body, .. } => self.nodes(body),
                Part::AnsiC { raw, .. } => self.bash_escapes |= raw.contains(r"\\"),
            }
        }
    }
}

/// Variables the shell or the system sets, whose values are numbers or names.
const PLAIN_VARIABLES: [&str; 14] = [
    "?", "$", "!", "-", "0", "#", "RANDOM", "SECONDS", "LINENO", "HOME", "PWD", "OLDPWD", "USER",
    "HOSTNAME",
];

/// The arguments of a `trap ... EXIT`, unless all it does is remove files.
fn prints_at_exit(arguments: &[Word]) -> bool {
    let Some((action, signals)) = arguments.split_first() else {
        return false;
    };
    let at_exit = signals
        .iter()
        .any(|w| matches!(w.text.as_str(), "EXIT" | "SIGEXIT" | "0"));
    let action = action.template();
    let is_silent = matches!(action.as_str(), "" | "-")
        || (action.starts_with("rm ") && !action.contains([';', '&', '|', '\n']));
    at_exit && !is_silent
}

/// `-e`, `-eu` or `errexit`
fn is_errexit(word: &Word) -> bool {
    let letters = word.text.strip_prefix('-').unwrap_or_default();
    word.text == "errexit" || (!letters.starts_with('-') && letters.contains('e'))
}

fn holds_backslash(parts: &[Part], is_doubtful: &dyn Fn(&str) -> bool) -> bool {
    parts.iter().any(|part| match part {
        Part::Lit { value, .. } | Part::Single { value, .. } => value.contains('\\'),
        Part::Double { parts, .. } => holds_backslash(parts, is_doubtful),
        Part::Param { raw, inner, .. } => {
            let name = raw.trim_start_matches('$');
            let name = name.trim_start_matches('{').trim_end_matches('}');
            let is_length = name.starts_with('#');
            // The word of `${x:-word}` can be the value too
            !is_length && (raw.contains('\\') || is_doubtful(variable_of(name)))
                || holds_backslash(inner, is_doubtful)
        }
        Part::Arith { .. } => false,
        Part::AnsiC { .. } | Part::CmdSubst { .. } | Part::ProcSubst { .. } => true,
    })
}

/// `x` of `x:-word` and `x%.*`; anything that does not start with a name as it is
fn variable_of(expansion: &str) -> &str {
    let is_name = |c: char| c == '_' || c.is_ascii_alphanumeric();
    let end = expansion.find(|c| !is_name(c)).unwrap_or(expansion.len());
    match end {
        0 => expansion,
        _ => &expansion[..end],
    }
}

/// Whether `value` ends in the middle of an escape such as `\x4`, so that the
/// text after it belongs to the escape
pub(super) fn ends_in_escape(value: &str) -> bool {
    let Some((_, tail)) = value.rsplit_once('\\') else {
        return false;
    };
    let digits = tail.get(1..).unwrap_or_default();
    let longest = match tail.chars().next() {
        None => return true,
        Some('x') => 2,
        Some('u') => 4,
        Some('U') => 8,
        Some(_) => return false,
    };
    digits.len() < longest && digits.chars().all(|c| c.is_ascii_hexdigit())
}

fn has_bash_escape(value: &str) -> bool {
    [r"\e", r"\E", r"\x", r"\u", r"\U"]
        .iter()
        .any(|escape| value.contains(escape))
}
