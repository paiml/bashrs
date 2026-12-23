//! What is known about the whole script before any of it is edited.

use super::commands::static_text;
use super::declarations::is_named_by_value;
use super::params::{cuts, has_all_arguments, name_of, operation_of};
use super::status::beginning;
use super::text;
use super::variables::FirstSet;
use crate::bash_parser::shell_ast::*;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Default)]
pub(super) struct Facts {
    pub functions: HashSet<String>,
    /// Functions that run their arguments, as in `run() { "$@"; }`, and whether they
    /// drop some of them first with `shift`
    pub runs_arguments: HashMap<String, bool>,
    /// The functions that a function gives all its arguments, with the same
    hands_on: Vec<(String, String, bool)>,
    /// The values without an expansion that the script gives to each variable
    pub values: HashMap<String, Vec<String>>,
    /// The function being read, and whether a `shift` came up in it
    function: (String, bool),
    /// Functions that use the `$?` from before the call
    pub status_readers: HashSet<String>,
    /// The commands each function may run while `$?` is still that one
    early_calls: HashMap<String, Vec<String>>,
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
    /// Variables given a value that bash's `echo` reads as an option, such as `-n`
    pub echo_options: HashSet<String>,
    /// Variables given a value with a pattern such as `+(a)`
    pub extended_patterns: HashSet<String>,
    /// Variables given a value with `[^` in it
    caret_sets: HashSet<String>,
    /// `source`, `eval` and `export "$name=$x"` can set any variable
    sets_any_variable: bool,
    /// `set -e` is in the script
    pub sets_errexit: bool,
    /// `set -u` is in the script
    pub sets_nounset: bool,
    /// The script calls `exit`
    calls_exit: bool,
    /// `trap '...' EXIT`, with an action that may print
    prints_at_exit: bool,
    /// The script is run by `sh`, so it already lives with what `sh` does
    pub is_sh: bool,
    /// Variables for which unset and empty are not the same: `${x-a}`, `-v x`
    pub tested_for_unset: HashSet<String>,
    /// The commands the script runs, and how often. One in a function or a loop
    /// counts as two, because it can run again.
    pub commands: HashMap<String, usize>,
    /// Signals the script sets a trap for, as sh names them
    pub trapped: HashSet<String>,
    /// Where each variable first gets a value from the script
    pub first_set: HashMap<String, FirstSet>,
    /// The end of the list being read, or of the code that runs after it
    until: usize,
    in_function: bool,
    in_loop: bool,
    first_line: usize,
}

/// `x` for the word `$x`, `${x}` or `"$x"`
pub(super) fn variable_in(word: &Word) -> Option<&str> {
    let parts = match word.parts.as_slice() {
        [Part::Double { parts, .. }] => parts.as_slice(),
        parts => parts,
    };
    match parts {
        [Part::Param { raw, .. }] if operation_of(raw).is_empty() => Some(name_of(raw)),
        _ => None,
    }
}

/// `SIGINT`, `int` and `INT` are one signal, and sh takes only the last name.
pub(super) fn signal_name(signal: &str) -> String {
    let upper = signal.to_uppercase();
    upper.strip_prefix("SIG").unwrap_or(&upper).to_string()
}

impl Facts {
    pub(super) fn of(program: &[Node], first_line: usize) -> Self {
        Self::default().and(program, first_line)
    }

    /// These facts and those of a program held in one of the strings
    pub(super) fn and(&self, program: &[Node], first_line: usize) -> Self {
        let mut facts = self.clone();
        facts.first_line = first_line;
        // Nobody knows when a program held in a string runs
        for first in facts.first_set.values_mut() {
            *first = FirstSet { end: 0, until: 0 };
        }
        facts.list(program, usize::MAX);
        facts.follow_early_calls();
        facts.follow_arguments();
        facts
    }

    /// `try() { run "$@"; }` runs its arguments if `run` does.
    fn follow_arguments(&mut self) {
        let runners = &mut self.runs_arguments;
        for _ in 0..self.hands_on.len() {
            for (function, callee, shifts) in &self.hands_on {
                if let Some(also) = runners.get(callee).copied() {
                    let known = runners.entry(function.clone()).or_default();
                    *known |= *shifts || also;
                }
            }
        }
    }

    /// A function that first calls one that uses `$?` passes it on.
    fn follow_early_calls(&mut self) {
        let readers = &mut self.status_readers;
        let mut known = usize::MAX;
        while known != readers.len() {
            known = readers.len();
            for (name, calls) in &self.early_calls {
                if calls.iter().any(|call| readers.contains(call)) {
                    readers.insert(name.clone());
                }
            }
        }
    }

    fn function(&mut self, name: &str, body: &Node) {
        self.functions.insert(name.to_string());
        let (uses_status, early) = beginning(body);
        if uses_status {
            self.status_readers.insert(name.to_string());
        }
        let calls = self.early_calls.entry(name.to_string()).or_default();
        calls.extend(early);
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
        if self.sets_any_variable || self.doubtful.contains(name) {
            return true;
        }
        if !seen.insert(name.to_string()) {
            return false;
        }
        let sources = self.made_from.get(name).map_or(&[][..], Vec::as_slice);
        sources.iter().any(|source| self.is_doubtful(source, seen))
    }

    /// Whether the script gives `name` a value with `[^`, itself or through another variable.
    pub(super) fn gets_caret_set(&self, name: &str) -> bool {
        let mut seen = HashSet::new();
        let mut next = vec![name];
        while let Some(name) = next.pop() {
            if self.caret_sets.contains(name) {
                return true;
            }
            if seen.insert(name) {
                let sources = self.made_from.get(name).into_iter().flatten();
                next.extend(sources.map(String::as_str));
            }
        }
        false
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
        let value = static_text(parts);
        if parts.iter().all(Part::is_static) {
            let prefix = format!("{name}=");
            let value = value.strip_prefix(&prefix).unwrap_or(&value);
            let values = self.values.entry(name.to_string()).or_default();
            values.push(value.to_string());
        }
        if text::is_echo_option(&value) {
            self.echo_options.insert(name.to_string());
        }
        if text::has_extended_pattern(&value) {
            self.extended_patterns.insert(name.to_string());
        }
        if value.contains("[^") || holds_caret_set(parts) {
            self.caret_sets.insert(name.to_string());
        }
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

    /// The script gives `name` a value in a command that ends at `end`.
    fn sets(&mut self, name: &str, end: usize, until: usize) {
        let first = FirstSet { end, until };
        self.first_set.entry(name.to_string()).or_insert(first);
    }

    /// Commands that all run if the first one does, and nothing after `until`
    /// needs them to have run.
    fn list(&mut self, nodes: &[Node], until: usize) {
        let outer = std::mem::replace(&mut self.until, until);
        nodes.iter().for_each(|n| self.node(n));
        self.until = outer;
    }

    /// Commands that may not run, or that run in a shell of their own
    fn nodes(&mut self, nodes: &[Node]) {
        self.list(nodes, nodes.last().map_or(0, |n| n.span.end));
    }

    fn alone(&mut self, node: &Node) {
        self.nodes(std::slice::from_ref(node));
    }

    fn node(&mut self, node: &Node) {
        match &node.kind {
            Kind::Simple(simple) => self.simple(simple),
            Kind::Pipeline { stages, .. } => {
                if stages.len() > 1 {
                    self.pipelines.push(node.line + self.first_line - 1);
                }
                stages.iter().for_each(|stage| self.alone(stage));
            }
            Kind::AndOr { left, right, .. } => {
                self.node(left);
                self.alone(right);
            }
            Kind::Background { body } | Kind::Coproc { body, .. } => self.alone(body),
            Kind::Function { name, body, .. } => {
                self.function(name, body);
                let outer = std::mem::replace(&mut self.in_function, true);
                let around = std::mem::replace(&mut self.function, (name.clone(), false));
                self.alone(body);
                self.function = around;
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
        let outer = self.in_loop;
        self.in_loop |= node.is_loop();
        self.parts_of_compound(node);
        self.in_loop = outer;
    }

    fn parts_of_compound(&mut self, node: &Node) {
        match &node.kind {
            Kind::Subshell { body } => self.nodes(body),
            Kind::Group { body } => self.list(body, self.until),
            Kind::If {
                cond,
                then_body,
                elifs,
                else_body,
            } => {
                self.list(cond, self.until);
                self.nodes(then_body);
                for elif in elifs {
                    let end = elif.body.last().map_or(0, |n| n.span.end);
                    self.list(&elif.cond, end);
                    self.nodes(&elif.body);
                }
                self.nodes(else_body.as_deref().unwrap_or_default());
            }
            Kind::Loop { cond, body, .. } => {
                self.list(cond, self.until);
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
                let end = items.iter().flatten().map(|w| w.span.end).max();
                self.sets(var, end.unwrap_or(node.span.start), node.span.end);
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
            if simple.argv.is_empty() {
                self.sets(&assign.name, assign.span.end, self.until);
            }
            self.sets_ifs |= assign.name == "IFS" && simple.argv.is_empty();
            self.words(assign.value.as_slice());
        }
        self.all_arguments(&simple.argv);
        self.words(&simple.argv);
        self.redirects(&simple.redirects);
        if let Some((name, arguments)) = simple.argv.split_first() {
            let name = name.value().unwrap_or_default();
            match (name.as_str(), arguments.split_first()) {
                ("command", Some((inner, arguments))) => {
                    self.command(&inner.value().unwrap_or_default(), arguments);
                }
                _ => self.command(&name, arguments),
            }
            let calls = 1 + usize::from(self.in_function || self.in_loop);
            *self.commands.entry(name).or_default() += calls;
        }
    }

    /// Notes a function that runs its arguments, or gives them all to another one.
    fn all_arguments(&mut self, argv: &[Word]) {
        let mut words = argv.iter().filter(|w| w.text != "command");
        let all = words.position(|w| has_all_arguments(&w.parts));
        let (function, shifts) = self.function.clone();
        match all {
            Some(0) if self.in_function => {
                *self.runs_arguments.entry(function).or_default() |= shifts;
            }
            Some(1) if self.in_function => {
                self.hands_on.push((function, argv[0].text.clone(), shifts));
            }
            _ => {}
        }
    }

    fn command(&mut self, name: &str, arguments: &[Word]) {
        match name {
            "shift" => self.function.1 = true,
            "set" => {
                self.sets_pipefail |= arguments.iter().any(|w| w.text == "pipefail");
                self.sets_errexit |= arguments.iter().any(|w| sets_option(w, 'e', "errexit"));
                self.sets_nounset |= arguments.iter().any(|w| sets_option(w, 'u', "nounset"));
            }
            "exit" => self.calls_exit = true,
            "trap" => {
                self.prints_at_exit |= prints_at_exit(arguments);
                let signals = arguments.iter().skip(1).filter_map(Word::value);
                self.trapped.extend(signals.map(|s| signal_name(&s)));
            }
            "." | "source" | "eval" => self.sets_any_variable = true,
            _ => {}
        }
        self.declaration(name, arguments);
    }

    /// `local`, `export`, `read` and the like
    fn declaration(&mut self, name: &str, arguments: &[Word]) {
        let declares = matches!(name, "local" | "declare" | "typeset");
        self.uses_local |= name == "local" || (declares && self.in_function);
        let reads = matches!(name, "read" | "getopts");
        let hands_on = matches!(name, "export" | "readonly");
        if declares || reads || hands_on {
            // Without a value, only a new variable or `read` sets anything
            let is_new = name == "local" || (declares && self.in_function);
            let sets = |w: &&Word| reads || is_new || w.text.contains('=');
            let words: Vec<&Word> = arguments.iter().filter(sets).collect();
            self.arguments(&words, reads);
            self.sets_any_variable |= arguments.iter().any(is_named_by_value);
        }
    }

    /// The variables that a command such as `export` or `read` sets.
    fn arguments(&mut self, words: &[&Word], reads: bool) {
        for word in words {
            let variable = word.text.split('=').next().unwrap_or_default();
            self.assign(variable, &word.parts);
            self.sets(variable, word.span.end, self.until);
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
fn sets_option(word: &Word, letter: char, name: &str) -> bool {
    let letters = word.text.strip_prefix('-').unwrap_or_default();
    word.text == name || (!letters.starts_with('-') && letters.contains(letter))
}

/// Whether a default such as `${x:-[^a]}` in a value has `[^`.
fn holds_caret_set(parts: &[Part]) -> bool {
    parts.iter().any(|part| match part {
        Part::Double { parts, .. } => holds_caret_set(parts),
        Part::Param { raw, .. } => !cuts(raw) && raw.contains("[^"),
        _ => false,
    })
}

fn holds_backslash(parts: &[Part], is_doubtful: &dyn Fn(&str) -> bool) -> bool {
    parts.iter().any(|part| match part {
        Part::Lit { value, .. } | Part::Single { value, .. } => value.contains('\\'),
        Part::Double { parts, .. } => holds_backslash(parts, is_doubtful),
        Part::Param { raw, inner, .. } => {
            let name = raw.trim_start_matches('$');
            let name = name.trim_start_matches('{').trim_end_matches('}');
            let is_length = name.starts_with('#');
            // The word of `${x:-word}` can be the value too, that of `${x#word}` cannot
            let word = || raw.contains('\\') || holds_backslash(inner, is_doubtful);
            !is_length && is_doubtful(variable_of(name)) || !cuts(raw) && word()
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
