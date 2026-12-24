//! Variables that only one of the two shells gives a value or a meaning.

use super::params::{is_plain_or_default, posix_operator, script_path, Expansion};
use super::words::gives_names;
use super::{text, Editor, Res};
use crate::bash_parser::shell_ast::{Span, Word};

/// Variables that bash gives a value and sh does not, and that have no translation.
const BASH_VARIABLES: [&str; 18] = [
    "BASH",
    "BASHOPTS",
    "COPROC",
    "DIRSTACK",
    "EPOCHREALTIME",
    "EPOCHSECONDS",
    "FUNCNAME",
    "GROUPS",
    "HISTCMD",
    "HOSTTYPE",
    "MACHTYPE",
    "MAPFILE",
    "OPTERR",
    "OSTYPE",
    "PIPESTATUS",
    "SHELLOPTS",
    "SHLVL",
    "SRANDOM",
];

/// `$HOSTNAME`, which bash sets too unless the environment has it.
pub(super) const HOST_NAME: &str = "${HOSTNAME=$(hostname)}";

/// Variables with another value on every run. Purify makes them 0.
pub(super) const CHANGING_VARIABLES: [&str; 4] = ["RANDOM", "SECONDS", "BASHPID", "PPID"];

/// Variables that change how bash works when a script sets them.
const BASH_SETTINGS: [&str; 9] = [
    "BASH_ARGV0",
    "BASH_COMPAT",
    "BASH_XTRACEFD",
    "EXECIGNORE",
    "FUNCNEST",
    "GLOBIGNORE",
    "GLOBSORT",
    "OPTERR",
    "TMOUT",
];

/// Where a script first gives a variable a value of its own.
#[derive(Debug, Clone, Copy)]
pub(super) struct FirstSet {
    /// The end of that command
    pub end: usize,
    /// The end of the code that runs only after it
    pub until: usize,
}

/// Whether bash gives this variable a value and sh does not, or not the same one.
pub(super) fn is_set_by_bash(name: &str) -> bool {
    CHANGING_VARIABLES.contains(&name)
        || ["UID", "EUID", "HOSTNAME", "LINENO", "_"].contains(&name)
        || is_bash_only(name)
}

/// Whether bash may set this variable to the size of the terminal.
pub(super) fn is_terminal_size(name: &str) -> bool {
    matches!(name, "COLUMNS" | "LINES")
}

fn is_bash_only(name: &str) -> bool {
    name.starts_with("BASH_") || name.starts_with("COMP_") || BASH_VARIABLES.contains(&name)
}

impl Editor {
    /// `RANDOM=42` starts a series of numbers in bash, so `$RANDOM` still changes.
    fn keeps_own_value(&mut self, name: &str, raw: &str, span: Span) -> Res<bool> {
        let always_changes = CHANGING_VARIABLES.contains(&name) && !self.facts.is_sh;
        Ok(!always_changes && self.is_own(name, raw, span)?)
    }

    /// Variables that only bash sets, unless the script has given them a value.
    pub(super) fn replaced_variable(
        &mut self,
        e: &Expansion<'_>,
        raw: &str,
        span: Span,
    ) -> Res<Option<String>> {
        if let Some(text) = script_path(e) {
            self.warn_of_bash_syntax(span, &format!("`{raw}`"));
            return Ok(Some(text));
        }
        self.check_value_in_sh(e.name, raw, span)?;
        if !is_set_by_bash(e.name) || self.keeps_own_value(e.name, raw, span)? {
            return Ok(None);
        }
        let changes = CHANGING_VARIABLES.contains(&e.name);
        let operator = posix_operator(e.operation).unwrap_or_default();
        let value = match e.name {
            _ if changes => "0",
            "UID" => "$(id -ru)",
            "EUID" => "$(id -u)",
            "HOSTNAME" => HOST_NAME,
            // Asks whether bash is running; the answer in sh is no
            "BASH_VERSION" if operator.contains(['-', '+']) => return Ok(None),
            name if is_bash_only(name) => {
                return self.refuse_at(span, format!("the bash variable `{raw}`"));
            }
            _ => return Ok(None),
        };
        if !is_plain_or_default(e) {
            return self.refuse_at(span, format!("`{raw}`"));
        }
        if changes {
            self.warn_at(
                span,
                format!("`{raw}` is now 0, so that every run gives the same result"),
            );
        } else {
            self.warn_of_bash_syntax(span, &format!("`{raw}`"));
        }
        Ok(Some(value.to_string()))
    }

    /// Variables that have a value in sh too, but not the one they have in bash.
    fn check_value_in_sh(&mut self, name: &str, raw: &str, span: Span) -> Res<()> {
        if name == "_" {
            return self.refuse_at(span, format!("the bash variable `{raw}`"));
        }
        if self.facts.is_sh {
            return Ok(());
        }
        if name == "LINENO" {
            return self.refuse_at(span, format!("`{raw}`, which is empty in some shells"));
        }
        if matches!(name, "PS1" | "PS2") && !self.is_own(name, raw, span)? {
            return self.refuse_at(span, format!("`{raw}`, which only sh sets in a script"));
        }
        if name == "-" {
            let message = format!("`{raw}` has fewer letters in sh, which has no `h` or `B`");
            self.warn_at(span, message);
        }
        if is_terminal_size(name) && !self.facts.first_set.contains_key(name) {
            let message = format!("`{raw}`: bash can take this from the terminal, sh does not");
            self.warn_at(span, message);
        }
        Ok(())
    }

    /// Whether the value here is one that the script gave, and not the shell.
    fn is_own(&self, name: &str, raw: &str, span: Span) -> Res<bool> {
        let Some(first) = self.facts.first_set.get(name) else {
            return Ok(false);
        };
        let is_later = span.start >= first.end;
        if self.facts.is_sh || is_later && span.start < first.until {
            return Ok(true);
        }
        // A function may be called, and a loop may come back, after that command
        let may_come_back = self.in_loop && first.until != usize::MAX;
        if !is_later && !self.in_function && !may_come_back {
            return Ok(false);
        }
        let reason = format!("`{raw}`, which may still have the value that bash gives it");
        self.refuse_at(span, reason)
    }

    /// `export HOSTNAME` hands on a value that sh does not have, and `unset
    /// HOSTNAME` takes it away.
    pub(super) fn check_name(&self, word: &Word) -> Res<()> {
        let name = word.text.as_str();
        if self.facts.is_sh || name.contains('=') || !is_set_by_bash(name) {
            return Ok(());
        }
        if self.is_own(name, name, word.span)? {
            return Ok(());
        }
        self.refuse_at(word.span, format!("the bash variable `{name}`"))
    }

    /// Bash acts on some variables when a script sets them; sh does not.
    pub(super) fn check_setting(&mut self, name: &str, value: &str, span: Span) -> Res<()> {
        if self.facts.is_sh {
            return Ok(());
        }
        if BASH_SETTINGS.contains(&name) {
            return self.refuse_at(span, format!("the bash setting `{name}`"));
        }
        if name == "SECONDS" && value.trim_matches(['"', '\'']) != "0" {
            return self.refuse_at(span, "`SECONDS` that starts at another value than 0");
        }
        let bash_names = ["BASH", "FUNCNAME", "LINENO", "SECONDS", "EPOCH"];
        if name == "PS4" && bash_names.iter().any(|n| value.contains(n)) {
            let message = "`PS4` has a bash variable that sh does not show in a trace";
            self.warn_at(span, message.to_string());
        }
        Ok(())
    }

    /// `export a-b=1` or `unset a-b`: no variable can have this name.
    pub(super) fn check_written_name(&self, word: &Word) -> Res<()> {
        let written = word.value().unwrap_or_else(|| "_".to_string());
        let name = written.split('=').next().unwrap_or_default();
        if self.facts.is_sh || text::is_name(name) {
            return Ok(());
        }
        self.refuse_at(word.span, format!("`{name}` as the name of a variable"))
    }

    /// The value of `word` may be no name, which is an error.
    pub(super) fn warn_of_name(&mut self, word: &Word, then: &str) {
        if !self.facts.is_sh {
            let message = format!("if the value of `{}` is not a name, sh {then}", word.text);
            self.warn_at(word.span, message);
        }
    }

    /// `word` gives a list of names, and one of them may be no name.
    pub(super) fn warn_of_names(&mut self, word: &Word, then: &str) {
        if !self.facts.is_sh {
            let list = format!("`{}` can give several names", word.text);
            self.warn_at(
                word.span,
                format!("{list}: after one that is not valid, sh {then}"),
            );
        }
    }

    /// In `local "$x"`, the value can be a name alone.
    pub(super) fn warn_of_local(&mut self, word: &Word) {
        if word.template().contains('=') {
            self.warn_of_name(word, "ends the script; bash goes on");
        } else if !self.facts.is_sh {
            let message = format!("if the value of `{}` has no `=`, that variable keeps its value from outside in sh; if it is not a name, sh ends the script. bash does neither", word.text);
            self.warn_at(word.span, message);
        }
    }

    /// `export $x` prints all variables if there is nothing in `$x`.
    pub(super) fn warn_of_no_name(&mut self, keyword: &str, word: &Word) {
        if !self.facts.is_sh && gives_names(word) {
            let message = format!(
                "if `{}` gives no name, `{keyword}` prints a list, which is another one in sh",
                word.text
            );
            self.warn_at(word.span, message);
        }
    }

    pub(super) fn make_readonly(&mut self, words: &[Word]) {
        let names = words.iter().filter_map(|w| w.text.split('=').next());
        self.readonly.extend(names.map(str::to_string));
    }

    /// Changing a variable that is readonly is an error, which ends the script in sh
    /// but not in bash. Both leave a subshell.
    pub(super) fn check_change(&mut self, name: &str, span: Span) {
        if self.readonly.contains(name) && !self.is_subshell && !self.facts.is_sh {
            let message = format!("if `{name}` is readonly by now, this ends the script in sh; bash prints an error and goes on");
            self.warn_at(span, message);
        }
    }

    /// The code here is in a loop, or in a function that is called more than once.
    pub(super) fn can_run_again(&self) -> bool {
        let calls = self.facts.commands.get(&self.function);
        self.in_loop || (self.in_function && calls.is_some_and(|calls| *calls > 1))
    }

    /// Bash has the last word on these variables, so counting with them fails in sh.
    pub(super) fn check_counted(&mut self, name: &str, span: Span) -> Res<()> {
        self.check_change(name, span);
        if is_set_by_bash(name) || BASH_SETTINGS.contains(&name) {
            return self.refuse_at(span, format!("setting `{name}` in arithmetic"));
        }
        Ok(())
    }
}
