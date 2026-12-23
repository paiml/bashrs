//! Values that a redirect sets.
//!
//! bash makes the redirects of a program in the process of that program. So `${x:=1}`
//! or `$((n++))` in them changes nothing in the script, and an error there does not end
//! it. sh makes these redirects itself: the value stays, and the error ends the script.

use super::params::split;
use super::{Editor, Res};
use crate::bash_parser::shell_ast::*;

/// The builtins that a purified script can hold. bash makes their redirects itself.
const BUILTINS: [&str; 46] = [
    ".",
    ":",
    "[",
    "alias",
    "bg",
    "break",
    "cd",
    "continue",
    "declare",
    "echo",
    "eval",
    "exec",
    "exit",
    "export",
    "false",
    "fg",
    "getopts",
    "hash",
    "jobs",
    "kill",
    "let",
    "local",
    "popd",
    "printf",
    "pushd",
    "pwd",
    "read",
    "readonly",
    "return",
    "set",
    "shift",
    "shopt",
    "source",
    "test",
    "times",
    "trap",
    "true",
    "type",
    "typeset",
    "ulimit",
    "umask",
    "unalias",
    "unset",
    "wait",
    "mapfile",
    "readarray",
];

/// The process in which bash makes the redirects of a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RunsIn {
    /// That of the script: a builtin or a function
    Script,
    /// A new one: a program
    Process,
    /// Nobody can know, as for `$command` or a function that is defined in a branch
    Either,
}

impl Editor {
    /// `node` runs in the shell of the script or starts a process, but is no stage of a
    /// pipeline and has no `&` behind it: in those, both shells start the process first.
    pub(super) fn kept_values(&mut self, node: &Node) -> Res<()> {
        match &node.kind {
            _ if self.facts.is_sh => Ok(()),
            Kind::Simple(simple) => {
                let runs = self.runs_in(simple);
                if runs != RunsIn::Script {
                    self.values_in_texts(&simple.redirects)?;
                    self.values_in_names(&simple.redirects)?;
                }
                if runs != RunsIn::Process {
                    self.missing_values(&simple.redirects, self.ends_on_failure())?;
                }
                Ok(())
            }
            Kind::Redirected { body, redirects } if is_subshell(body) => {
                self.values_in_names(redirects)
            }
            Kind::Redirected { redirects, .. } => {
                self.warn_of_failed_redirect(redirects);
                self.missing_values(redirects, false)
            }
            _ => Ok(()),
        }
    }

    /// `while ...; done <missing` under `set -e`
    fn warn_of_failed_redirect(&mut self, redirects: &[Redirect]) {
        let mut can_fail = redirects.iter().filter(|r| super::commands::can_fail(r));
        if let Some(redirect) = can_fail.next().filter(|_| self.can_end_on_failure()) {
            let what = format!(
                "if `{}` fails, `set -e` ends the script in bash; dash before 0.5.12 and \
                 busybox print the error and go on after the block",
                self.source(redirect.span)
            );
            self.warn_at(redirect.span, what);
        }
    }

    /// `{ ...; } >file &`: sh reads the name of the file before it starts the process.
    pub(super) fn kept_values_before_and(&mut self, body: &Node) -> Res<()> {
        match &body.kind {
            Kind::Redirected { body, redirects } if !is_subshell(body) && !self.facts.is_sh => {
                self.values_in_names(redirects)
            }
            _ => Ok(()),
        }
    }

    /// Where bash makes the redirects of a command.
    fn runs_in(&self, simple: &Simple) -> RunsIn {
        let Some(command) = simple.argv.first() else {
            // Without a command, bash starts a process only to read
            let reads = simple.redirects.iter().any(|r| r.op.starts_with('<'));
            return if reads {
                RunsIn::Either
            } else {
                RunsIn::Script
            };
        };
        match command.value().as_deref() {
            Some("command") => runs_after_command(&simple.argv[1..]),
            Some(name) if is_builtin(name) || self.is_surely_function(name) => RunsIn::Script,
            Some(name) if !self.facts.functions.contains(name) => RunsIn::Process,
            _ => RunsIn::Either,
        }
    }

    /// The text of here-documents and here-strings.
    fn values_in_texts(&mut self, redirects: &[Redirect]) -> Res<()> {
        for redirect in redirects {
            if let Some(heredoc) = &redirect.heredoc {
                let body = heredoc.body.0.borrow();
                let parts = body.iter().flat_map(|body| &body.parts);
                parts.into_iter().try_for_each(|p| self.kept_value(p))?;
            } else if redirect.op == "<<<" {
                let parts = redirect.target.iter().flat_map(|word| &word.parts);
                parts.into_iter().try_for_each(|p| self.kept_value(p))?;
            }
        }
        Ok(())
    }

    /// The names of files.
    fn values_in_names(&mut self, redirects: &[Redirect]) -> Res<()> {
        let named = redirects.iter().filter(|r| r.op != "<<<");
        for word in named.filter_map(|r| r.target.as_ref()) {
            word.parts.iter().try_for_each(|p| self.kept_value(p))?;
            self.warn_of_missing_name(word);
        }
        Ok(())
    }

    /// Refuse `part` if it sets a variable.
    fn kept_value(&mut self, part: &Part) -> Res<()> {
        match part {
            Part::Double { parts, .. } => parts.iter().try_for_each(|p| self.kept_value(p)),
            Part::Param { raw, inner, span } => {
                let operation = split(raw).map_or("", |e| e.operation);
                if operation.starts_with('=') || operation.starts_with(":=") {
                    return self.refuse_kept(*span);
                }
                inner.iter().try_for_each(|p| self.kept_value(p))
            }
            Part::Arith { inner, span, .. } => {
                let content = Span {
                    start: span.start + 3,
                    end: span.end - 2,
                };
                let tokens = self.arith_tokens(content, inner)?;
                if tokens
                    .iter()
                    .any(|t| t.assigns() || t.is("++") || t.is("--"))
                {
                    return self.refuse_kept(*span);
                }
                inner.iter().try_for_each(|p| self.kept_value(p))
            }
            _ => Ok(()),
        }
    }

    fn refuse_kept<T>(&self, span: Span) -> Res<T> {
        let what = "in a redirect of a program, where bash forgets the new value and sh keeps it. \
                    Set the variable on a line before it";
        self.refuse_at(span, format!("`{}` {what}", self.source(span)))
    }

    /// `>"${log:?}"`, or `>"$log"` under `set -u`
    fn warn_of_missing_name(&mut self, word: &Word) {
        if self.ends_on_failure() {
            return;
        }
        for (raw, span) in super::redirects::variables(&word.parts) {
            let expansion = split(&raw);
            let is_tested = |e: &super::params::Expansion<'_>| {
                e.operation.starts_with('?') || e.operation.starts_with(":?")
            };
            if expansion.is_some_and(|e| is_tested(&e) || self.ends_if_unset(&e)) {
                let what = format!(
                    "if `{raw}` is not set, sh ends the script here; bash prints the error, \
                     leaves out the command and goes on"
                );
                self.warn_at(span, what);
            }
        }
    }
}

fn is_subshell(node: &Node) -> bool {
    matches!(node.kind, Kind::Subshell { .. })
}

fn is_builtin(name: &str) -> bool {
    BUILTINS.contains(&name)
}

/// Where the words after `command` run. Only a `-v` before the name belongs to `command`:
/// `command grep -v` runs a program.
fn runs_after_command(words: &[Word]) -> RunsIn {
    let is_option = |word: &&Word| word.text.starts_with('-');
    let options = words.iter().take_while(is_option).count();
    let (options, named) = words.split_at(options);
    if options.iter().any(|word| word.text.contains(['v', 'V'])) {
        return RunsIn::Script;
    }
    match named.first().map(Word::value) {
        None => RunsIn::Script,
        Some(None) => RunsIn::Either,
        Some(Some(name)) if name == "command" => runs_after_command(&named[1..]),
        Some(Some(name)) if is_builtin(&name) => RunsIn::Script,
        Some(Some(_)) => RunsIn::Process,
    }
}
