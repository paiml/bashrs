//! Builtins that sh has too, but that do something else there.

use super::{Editor, Res};
use crate::bash_parser::shell_ast::*;

/// `ulimit` letters that mean the same in both shells.
const ULIMIT_LETTERS: &str = "HScdflmnstv";

impl Editor {
    /// Refuse a command that sh has and that gives something else there, or
    /// warn of it. A script for sh already lives with what sh does.
    pub(super) fn other_in_sh(&mut self, name: &str, arguments: &[Word], span: Span) -> Res<()> {
        if self.facts.is_sh {
            return Ok(());
        }
        let first = arguments.first().map_or("", |w| w.text.as_str());
        if is_list(name, first, arguments) {
            let space = if first.is_empty() { "" } else { " " };
            let what = format!("`{name}{space}{first}`, a list that sh writes in another way");
            return self.refuse_at(span, what);
        }
        match name {
            "alias" => self.alias(arguments),
            "unset" if !first.starts_with('-') => self.unset(arguments),
            "jobs" if self.is_in_subshell() => {
                self.refuse_at(span, "`jobs` in a subshell, where sh has no jobs")
            }
            "kill" => self.job_number(arguments),
            "ulimit" => self.limit(arguments),
            "command" if ["-v", "-V"].contains(&first) && arguments.len() > 2 => {
                self.refuse_at(span, format!("`command {first}` with more than one name"))
            }
            "getopts" => {
                self.getopts(span);
                Ok(())
            }
            "return" if !self.in_function => self.return_outside(span),
            _ => Ok(()),
        }
    }

    fn is_in_subshell(&self) -> bool {
        self.is_subshell || !self.inside_pipelines.is_empty()
    }

    /// A script run by bash defines aliases and does not use them.
    fn alias(&self, arguments: &[Word]) -> Res<()> {
        for word in arguments {
            let text = word.value().unwrap_or_else(|| word.text.clone());
            let name = text.split('=').next().unwrap_or_default();
            if self.facts.commands.contains(name) {
                let what = format!("the alias `{name}`, which a script uses in sh and not in bash");
                return self.refuse_at(word.span, what);
            }
        }
        Ok(())
    }

    /// Without `-f`, only bash takes the name of a function.
    fn unset(&self, arguments: &[Word]) -> Res<()> {
        for word in arguments {
            let name = word.value().unwrap_or_default();
            if self.facts.functions.contains(&name) {
                let what = format!("`unset {name}` for a function (write `unset -f {name}`)");
                return self.refuse_at(word.span, what);
            }
        }
        Ok(())
    }

    fn job_number(&self, arguments: &[Word]) -> Res<()> {
        let is_job = |w: &&Word| w.text.trim_start_matches(['"', '\'']).starts_with('%');
        match arguments.iter().find(is_job) {
            Some(job) => self.refuse_at(job.span, format!("`kill` with the job {}", job.text)),
            None => Ok(()),
        }
    }

    fn limit(&self, arguments: &[Word]) -> Res<()> {
        for word in arguments {
            let letters = word.text.strip_prefix('-').unwrap_or_default();
            if letters.contains(|c| !ULIMIT_LETTERS.contains(c)) {
                return self.refuse_at(word.span, format!("`ulimit {}`", word.text));
            }
        }
        Ok(())
    }

    fn getopts(&mut self, span: Span) {
        if self.in_function && !self.facts.assigned.contains("OPTIND") {
            self.warn_at(
                span,
                "in a function, `getopts` starts again at each call in sh; in bash it goes on \
                 where it stopped, unless the function sets `OPTIND=1`",
            );
        }
    }

    /// Only bash tells a script that is run from one that is read with `.`.
    fn return_outside(&mut self, span: Span) -> Res<()> {
        if self.is_in_subshell() {
            return self.refuse_at(
                span,
                "`return` in a subshell outside a function, which fails in bash unless the \
                 script is read with `.`",
            );
        }
        self.warn_at(
            span,
            "outside a function, `return` ends the script in sh; bash goes on after an error, \
             unless the script is read with `.`",
        );
        Ok(())
    }

    /// `type x` and `command -V x` answer in other words in sh, and say `x: not
    /// found` where bash writes an error.
    pub(super) fn description(&mut self, name: &str, simple: &Simple, span: Span) -> Res<()> {
        let flag = simple.argv.get(1).map_or("", |w| w.text.as_str());
        let describes = name == "type" || (name == "command" && flag == "-V");
        if !describes || self.facts.is_sh || simple.redirects.iter().any(throws_output_away) {
            return Ok(());
        }
        if self.is_in_subshell() {
            let what = format!("the words of `{name}`, which are not the same in sh");
            return self.refuse_at(span, format!("{what} (use `command -v`)"));
        }
        self.warn_at(span, format!("`{name}` answers in other words in sh"));
        Ok(())
    }

    /// Bash runs this trap when a signal ends the script too, and sh does not.
    pub(super) fn warn_of_exit_trap(&mut self, signal: &Word) {
        let handles = |name: &str| self.facts.trapped.contains(name);
        if self.facts.is_sh || (handles("INT") && handles("TERM")) {
            return;
        }
        self.warn_at(
            signal.span,
            "sh does not run this trap when a signal such as Ctrl-C ends the script, and bash \
             does: add `trap 'exit 130' INT` and `trap 'exit 143' TERM`",
        );
    }
}

/// Whether a command writes a list, which each shell does in its own way.
fn is_list(name: &str, first: &str, arguments: &[Word]) -> bool {
    match name {
        "set" | "trap" | "hash" | "times" => arguments.is_empty(),
        "export" | "readonly" => matches!(first, "" | "-p"),
        "alias" => arguments.is_empty() || arguments.iter().any(|w| !w.text.contains('=')),
        "jobs" => first != "-p",
        "kill" => arguments.len() == 1 && matches!(first, "-l" | "-L"),
        "umask" => first == "-p",
        "ulimit" => first == "-a",
        _ => false,
    }
}

fn throws_output_away(redirect: &Redirect) -> bool {
    let is_output = matches!(redirect.fd.as_deref(), None | Some("1")) && redirect.op != "<";
    let target = redirect.target.as_ref().and_then(Word::value);
    is_output && target.as_deref() == Some("/dev/null")
}
