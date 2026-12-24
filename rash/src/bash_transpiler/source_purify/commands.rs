//! Simple commands, and the builtins that differ between bash and sh.

use super::declarations::is_named_by_value;
use super::facts::signal_name;
use super::params::{cuts, has_all_arguments};
use super::text::EscapeStyle;
use super::{text, Editor, Res};
use crate::bash_parser::shell_ast::*;

/// Builtins and keywords sh does not have.
const BASH_COMMANDS: [&str; 20] = [
    "shopt",
    "mapfile",
    "readarray",
    "pushd",
    "popd",
    "dirs",
    "compgen",
    "complete",
    "compopt",
    "disown",
    "enable",
    "caller",
    "bind",
    "history",
    "logout",
    "suspend",
    "help",
    "coproc",
    "builtin",
    "fc",
];

/// An assignment before one of these outlives the command in sh.
const SPECIAL_BUILTINS: [&str; 14] = [
    ":", ".", "source", "eval", "exec", "exit", "export", "readonly", "return", "set", "shift",
    "trap", "unset", "times",
];

/// Whether an assignment before this command is still there after it in sh.
/// `declare` becomes an assignment, and then both are.
fn keeps_assignments(name: &str) -> bool {
    SPECIAL_BUILTINS.contains(&name) || matches!(name, "declare" | "typeset")
}

/// `set` options sh has, as letters and as names.
const SET_LETTERS: &str = "abCefmnuvx";
const SET_NAMES: [&str; 11] = [
    "allexport",
    "errexit",
    "ignoreeof",
    "monitor",
    "noclobber",
    "noexec",
    "noglob",
    "nounset",
    "verbose",
    "vi",
    "xtrace",
];

const OTHER_ECHO: &str = "`echo` treats options and backslashes differently in each sh";
const ONE_TEXT: &str = "`echo` joins its arguments with spaces; `printf` needs them joined";
const READ_NAMES: &str = "in sh, `read` needs the name of a variable";
const ENDS_ONLY_SH: &str = "an error in this command ends an sh script, but not a bash script";
const SIGNAL_NAMES: &str = "sh knows signals by names such as `INT`, without `SIG`";

impl Editor {
    pub(super) fn simple(&mut self, simple: &Simple, span: Span) -> Res<()> {
        for assign in &simple.assignments {
            self.assignment(assign)?;
        }
        for redirect in &simple.redirects {
            self.redirect(redirect)?;
        }
        let Some(command) = simple.argv.first() else {
            return Ok(());
        };
        let name = command.value().unwrap_or_default();
        let is_function = self.facts.functions.contains(&name);
        self.note_value(command);
        self.note_reader(&name, &simple.argv);
        if is_function {
            simple.argv.iter().try_for_each(|w| self.argument(w))?;
            return self.handed_on(&simple.argv, span);
        }
        if !simple.assignments.is_empty() && keeps_assignments(&name) {
            return self.refuse_at(span, format!("an assignment before `{name}`"));
        }
        if ["declare", "typeset", "local", "export", "readonly"].contains(&name.as_str()) {
            self.other_in_sh(&name, &simple.argv[1..], span)?;
            return self.declaration(&name, simple);
        }
        self.words_of(&simple.argv)?;
        self.description(&name, simple, span)?;
        self.idempotent(simple, span);
        self.builtin(&name, &simple.argv, span)?;
        self.survive_errors(&name, simple);
        self.handed_on(&simple.argv, span)
    }

    /// An error in one of these ends the script in sh, but not in bash.
    /// `command` in front of it makes sh go on too.
    pub(super) fn survive_errors(&mut self, name: &str, simple: &Simple) {
        let may_fail = match name {
            "shift" | "." | "source" => true,
            "exit" | "return" => false,
            "unset" if simple.argv.iter().any(is_named_by_value) => simple.argv[1].text != "-f",
            _ => SPECIAL_BUILTINS.contains(&name) && simple.redirects.iter().any(can_fail),
        };
        if !may_fail || self.facts.is_sh {
            return;
        }
        match name {
            ":" if !self.as_written => self.replace(simple.argv[0].span, "true", ENDS_ONLY_SH),
            _ => self.go_on_after_an_error(simple),
        }
    }

    pub(super) fn go_on_after_an_error(&mut self, simple: &Simple) {
        let command = &simple.argv[0];
        if self.as_written {
            return self.warn_of_end(&command.text, command.span);
        }
        let safe = format!("command {}", self.render(command.span));
        self.replace(command.span, safe, ENDS_ONLY_SH);
    }

    pub(super) fn warn_of_end(&mut self, name: &str, span: Span) {
        let what = format!("if `{name}` fails here, sh ends the script; bash goes on");
        self.warn_at(span, what);
    }

    pub(super) fn builtin(&mut self, name: &str, argv: &[Word], span: Span) -> Res<()> {
        let arguments = &argv[1..];
        self.other_in_sh(name, arguments, span)?;
        match name {
            "echo" => self.echo(argv),
            "printf" => self.printf(arguments, span),
            "[" => self.bracket(&arguments[..arguments.len().saturating_sub(1)]),
            "test" => self.bracket(arguments),
            "source" | "." => self.source_file(&argv[0], arguments),
            "read" => self.read(argv, span),
            "trap" => self.trap(arguments, span),
            "kill" => self.kill(arguments),
            "exit" | "return" | "break" | "continue" | "shift" => {
                self.one_number(name, arguments, span)
            }
            "set" => {
                self.arguments_set(argv, span)?;
                self.set(argv, span)
            }
            "let" => self.let_command(argv, span),
            "eval" => self.eval(arguments, span),
            "command" if !arguments.is_empty() && !arguments[0].text.starts_with('-') => {
                let inner = arguments[0].value().unwrap_or_default();
                self.behind_command(&inner, arguments, span)?;
                self.builtin(&inner, arguments, span)
            }
            _ if BASH_COMMANDS.contains(&name) => self.refuse_at(span, format!("`{name}`")),
            _ => self.refuse_bash_flags(name, arguments, span),
        }
    }

    /// sh takes `command export` and `command readonly`, without options, but not
    /// `command local`.
    fn behind_command(&mut self, name: &str, argv: &[Word], span: Span) -> Res<()> {
        let has_flag = argv.get(1).is_some_and(|w| w.text.starts_with('-'));
        let hands_on = matches!(name, "export" | "readonly");
        let is_other = hands_on && has_flag || matches!(name, "declare" | "typeset" | "local");
        if is_other && !self.facts.is_sh {
            return self.refuse_at(span, format!("`command {name}`"));
        }
        if hands_on {
            self.warn_of_no_names(name, &argv[1..]);
        }
        Ok(())
    }

    fn refuse_bash_flags(&self, name: &str, arguments: &[Word], span: Span) -> Res<()> {
        if name == "unset" {
            arguments.iter().try_for_each(|w| self.check_name(w))?;
        }
        let flag = arguments.first().map_or("", |w| w.text.as_str());
        let has_flag = flag.starts_with('-') && flag.len() > 1;
        let refused = match name {
            "type" | "hash" | "exec" => has_flag && flag != "--" && flag != "-r",
            "wait" => flag == "-n" || flag == "-p" || flag == "-f",
            "unset" => is_unset_in_bash(arguments),
            _ => false,
        };
        if refused {
            return self.refuse_at(span, format!("`{name} {flag}`"));
        }
        Ok(())
    }

    /// `mkdir -p` and `rm -f` succeed however often they run. Where the script looks at
    /// the result, a success would send it another way.
    fn idempotent(&mut self, simple: &Simple, span: Span) {
        if self.as_written || self.looked_at.contains(span.start) {
            return;
        }
        let index = match simple.argv.first().map(|w| w.text.as_str()) {
            Some("command") => 1,
            _ => simple.exec_index,
        };
        let Some(command) = simple.argv.get(index) else {
            return;
        };
        let (flag, letter, long) = match command.value().as_deref() {
            Some("mkdir") => ("-p", 'p', "--parents"),
            Some("rm") => ("-f", 'f', "--force"),
            _ => return,
        };
        let flags = simple.argv[index + 1..]
            .iter()
            .take_while(|w| w.text != "--");
        let has = |w: &Word| {
            w.text == long
                || (w.text.starts_with('-') && !w.text.starts_with("--") && w.text.contains(letter))
        };
        if !flags.clone().any(has) {
            let text = format!("{} {flag}", self.render(command.span));
            self.replace(
                command.span,
                text,
                "running the script a second time must not fail here",
            );
            let (name, when) = match letter {
                'p' => ("mkdir", "the folder exists"),
                _ => ("rm", "the file is missing"),
            };
            let message = format!(
                "`{name}` is now `{name} {flag}`, which succeeds even if {when}. If the \
                 script needs the error, write `{name} ... || exit 1`"
            );
            self.warn_at(span, message);
        }
    }

    // ---- echo and printf ---------------------------------------------------

    /// sh's `echo` reads escapes in any argument, those in the value of a
    /// variable too, and has neither `-e` nor `-n`. `printf` prints what bash does.
    fn echo(&mut self, argv: &[Word]) -> Res<()> {
        let count = argv[1..].iter().take_while(is_echo_option).count();
        let (options, words) = argv[1..].split_at(count);
        let flags: String = options.iter().filter_map(Word::value).collect();
        let field = if self.facts.is_sh {
            self.sh_echo_field(options, &flags, words)
        } else {
            self.echo_field(&flags, words)?
        };
        let Some(field) = field else {
            return Ok(());
        };
        if self.as_written {
            self.replace(argv[0].span, "printf", OTHER_ECHO);
            return Ok(());
        }
        let blanks = blanks_between(words);
        for (index, word) in words.iter().enumerate() {
            if self.prints_a_list(word) {
                // One `%s` prints one word
                self.one_argument(word)?;
            }
            self.one_field(word, blanks[index])?;
            if field == "%b" && flags.contains('e') {
                self.echo_escapes(word)?;
            }
        }
        let newline = if flags.contains('n') { "" } else { "\\n" };
        let format = field_format(&blanks, field);
        let replaced = Span {
            start: argv[0].span.start,
            end: options.last().unwrap_or(&argv[0]).span.end,
        };
        self.replace(replaced, format!("printf '{format}{newline}'"), OTHER_ECHO);
        Ok(())
    }

    /// How `printf` prints each word, or `None` for an `echo` that stays.
    fn echo_field(&mut self, flags: &str, words: &[Word]) -> Res<Option<&'static str>> {
        if let Some(word) = words.first().filter(|w| self.gives_echo_option(&w.parts)) {
            let what = format!("`{}`, which can be an option of `echo`", word.text);
            return self.refuse_at(word.span, what);
        }
        let has_backslash =
            |w: &Word| static_text(&w.parts).contains('\\') || escapes_in_operand(&w.parts);
        let backslash = words.iter().any(has_backslash);
        // Both shells know `-n`
        let is_plain = flags.is_empty() || (self.as_written && !flags.contains(['e', 'E']));
        if is_plain && !backslash && self.stays_echo(words) {
            return Ok(None);
        }
        Ok(Some(format_of(flags)))
    }

    /// The same in a script for sh. The author sees what the `echo` of sh does:
    /// it reads escapes, and `-n` is its only option.
    fn sh_echo_field(
        &mut self,
        options: &[Word],
        flags: &str,
        words: &[Word],
    ) -> Option<&'static str> {
        let option = options.first()?;
        if flags.contains(['e', 'E']) {
            let what = format!(
                "`echo {}` in a script for sh: some shells print the option, the `printf` \
                 here does what bash does",
                option.text
            );
            self.warn_at(option.span, what);
            return Some(format_of(flags));
        }
        let may_hold = |w: &Word| self.facts.may_hold_backslash(&w.parts);
        Some(if words.iter().any(may_hold) {
            "%b"
        } else {
            "%s"
        })
    }

    /// Whether an `echo` without options or escapes is left as it is. Warns if a
    /// value could then print differently.
    fn stays_echo(&mut self, words: &[Word]) -> bool {
        let may_hold =
            |w: &&Word| !self.prints_a_list(w) && self.facts.may_hold_backslash(&w.parts);
        let Some(held) = words.iter().find(may_hold) else {
            return true;
        };
        let several = words.iter().find(|w| self.may_be_several(w));
        let Some(word) = several.or(self.as_written.then_some(held)) else {
            return false;
        };
        let what = format!(
            "`echo` in sh reads a backslash in a value as an escape, and `{}` keeps this \
             one from becoming a `printf`",
            word.text
        );
        self.warn_at(word.span, what);
        true
    }

    fn may_be_several(&self, word: &Word) -> bool {
        self.has_wildcard(word) || self.is_several(&word.parts, false)
    }

    /// Whether how many words these are, or what is between them, is only known
    /// when the script runs
    fn is_several(&self, parts: &[Part], in_quotes: bool) -> bool {
        parts.iter().any(|part| match part {
            // A `~` is one word
            Part::Lit { glob, value, .. } => *glob && value.contains(['*', '?', '[', '{']),
            Part::Double { parts, .. } => self.is_several(parts, true),
            Part::Param { raw, .. } if raw == "$@" || raw == "${@}" => self.facts.sets_ifs,
            // One word for each argument, like `"$@"`
            Part::Param { raw, .. } if raw.starts_with("${@:-") || raw.starts_with("${@:?") => true,
            Part::Param { raw, .. } if cuts(raw) => false,
            Part::Param { raw, inner, span } => {
                let operand_has_all = has_all_arguments(inner);
                operand_has_all || !in_quotes && self.param_keeps_words(raw, inner, *span)
            }
            _ => false,
        })
    }

    /// `printf` needs to know how many words it prints.
    fn one_field(&mut self, word: &Word, blank: Blank) -> Res<()> {
        if self.may_be_several(word) {
            return self.refuse_at(
                word.span,
                format!("`{}` in an `echo` with options or escapes", word.text),
            );
        }
        if blank.before || blank.after {
            let before = if blank.before { "${1+ }" } else { "" };
            let after = if blank.after { "${1+ }" } else { "" };
            self.replace(word.span, format!("\"{before}$*{after}\""), ONE_TEXT);
            return Ok(());
        }
        let all = |p: &Part| is_all(p, &["$@", "${@}", "$*", "${*}"]);
        for part in &word.parts {
            match part {
                Part::Double { parts, .. } => {
                    for part in parts.iter().filter(|p| all(p)) {
                        self.replace(part.span(), "$*", ONE_TEXT);
                    }
                }
                part if all(part) => self.replace(part.span(), "\"$*\"", ONE_TEXT),
                _ => {}
            }
        }
        Ok(())
    }

    fn echo_escapes(&mut self, word: &Word) -> Res<()> {
        self.check_added_escape(word, "`echo -e` or `%b` with a variable")?;
        self.portable_parts(&word.parts, false, EscapeStyle::PercentB);
        Ok(())
    }

    /// Only bash reads `\e`, `\x41` and `\u00e9` in a value.
    fn check_added_escape(&self, word: &Word, what: &str) -> Res<()> {
        if self.facts.bash_escapes && self.value_may_add_escape(&word.parts) {
            let script = "in a script that uses `\\e`, `\\x` or `\\u` (write `\\033`)";
            return self.refuse_at(word.span, format!("{what}, {script}"));
        }
        Ok(())
    }

    /// Whether a value put into `parts` can hold an escape, or finish one.
    fn value_may_add_escape(&self, parts: &[Part]) -> bool {
        let mut open = false;
        parts.iter().any(|part| match part {
            Part::Lit { value, .. } | Part::Single { value, .. } => {
                let finishes = open && value.starts_with(|c: char| c.is_ascii_hexdigit());
                open = super::facts::ends_in_escape(value);
                finishes
            }
            Part::Double { parts, .. } => {
                let adds = open || self.value_may_add_escape(parts);
                open = super::facts::ends_in_escape(&static_text(parts));
                adds
            }
            Part::AnsiC { .. } => open || static_text(std::slice::from_ref(part)).contains('\\'),
            _ => open || self.facts.may_hold_backslash(std::slice::from_ref(part)),
        })
    }

    /// Write `\e` and `\x1b` in octal, wherever they are quoted.
    fn portable_parts(&mut self, parts: &[Part], in_quotes: bool, style: EscapeStyle) {
        for part in parts {
            match part {
                Part::Lit { value, span, .. } | Part::Single { value, span } => {
                    let portable = text::portable_escapes(value, style);
                    if portable != *value {
                        let quoted = if in_quotes {
                            text::in_double_quotes(&portable)
                        } else {
                            text::single_quoted(&portable)
                        };
                        self.replace(*span, quoted, "not every sh knows this escape");
                    }
                }
                Part::Double { parts, .. } => self.portable_parts(parts, true, style),
                _ => {}
            }
        }
    }

    fn printf(&mut self, arguments: &[Word], span: Span) -> Res<()> {
        let first = arguments.first().map_or("", |w| w.text.as_str());
        if first == "-v" {
            return self.refuse_at(span, "`printf -v`");
        }
        let format = arguments.get(usize::from(first == "--"));
        let Some(format) = format else {
            return Ok(());
        };
        let text = static_text(&format.parts).replace("%%", "");
        if text::is_bash_format(&text) {
            return self.refuse_at(format.span, format!("the `printf` format {}", format.text));
        }
        // In a script for sh, its `printf` is what the author sees
        if self.facts.is_sh {
            return Ok(());
        }
        self.check_added_escape(format, "a `printf` format with a variable")?;
        self.portable_parts(&format.parts, false, EscapeStyle::Format);
        let after = arguments.iter().skip_while(|w| w.span != format.span);
        let values: Vec<&Word> = after.skip(1).collect();
        let kinds = text::conversions(&text);
        for (value, kind) in values.iter().zip(kinds.iter().cycle()) {
            if *kind == 'b' {
                self.echo_escapes(value)?;
            }
        }
        Ok(())
    }

    // ---- other builtins ----------------------------------------------------

    /// `source f` is `. ./f`: sh looks for a bare name only in `PATH`.
    fn source_file(&mut self, command: &Word, arguments: &[Word]) -> Res<()> {
        let [file] = arguments else {
            return self.refuse_at(command.span, format!("`{}` with arguments", command.text));
        };
        if command.text != "." {
            self.replace(command.span, ".", "sh has `.` in place of `source`");
        }
        if !self.facts.is_sh {
            let what = format!(
                "sh now runs the code in `{}`: purify that file too",
                file.text
            );
            self.warn_at(file.span, what);
        }
        if file.value().is_some_and(|f| !f.contains('/')) {
            let path = format!("./{}", self.render(file.span));
            self.replace(
                file.span,
                path,
                "sh looks for a name without `/` only in `PATH`",
            );
        }
        Ok(())
    }

    /// `read` with no name puts the line in `REPLY`, blanks included.
    fn read(&mut self, argv: &[Word], span: Span) -> Res<()> {
        let mut words = argv[1..].iter().peekable();
        while let Some(word) = words.next_if(|w| w.text.starts_with('-') && w.text.len() > 1) {
            if let Some(flag) = word
                .text
                .chars()
                .skip(1)
                .find(|c| !matches!(c, 'r' | 'p' | '-'))
            {
                if !word.text.contains('p') || word.text.find('p') > word.text.find(flag) {
                    return self.refuse_at(span, format!("`read -{flag}`"));
                }
            }
            if word.text.ends_with('p') {
                words.next();
            }
        }
        if words.peek().is_none() {
            let last = argv[argv.len() - 1].span;
            if argv.len() == 1 {
                self.replace(last, "IFS= read REPLY", READ_NAMES);
            } else {
                let end = format!("{} REPLY", self.render(last));
                self.replace(last, end, READ_NAMES);
                let first = format!("IFS= {}", self.render(argv[0].span));
                self.replace(argv[0].span, first, READ_NAMES);
            }
        }
        Ok(())
    }

    fn trap(&mut self, arguments: &[Word], span: Span) -> Res<()> {
        let skip = usize::from(arguments.first().is_some_and(|w| w.text == "--"));
        let Some((action, signals)) = arguments[skip..].split_first() else {
            return Ok(());
        };
        if action.text.starts_with('-') && action.text != "-" {
            return self.refuse_at(span, format!("`trap {}`", action.text));
        }
        for signal in signals {
            let name = signal.value().unwrap_or_default();
            let posix = signal_name(&name);
            if ["ERR", "DEBUG", "RETURN"].contains(&posix.as_str()) {
                return self.refuse_at(signal.span, format!("`trap` on {posix}"));
            }
            if ["EXIT", "0"].contains(&posix.as_str())
                && !["-", "''", "\"\""].contains(&action.text.as_str())
            {
                self.warn_of_exit_trap(signal);
            }
            if posix != name {
                self.replace(signal.span, posix, SIGNAL_NAMES);
            }
        }
        self.code_in_words("trap", std::slice::from_ref(action))
    }

    fn eval(&mut self, arguments: &[Word], span: Span) -> Res<()> {
        if arguments.first().is_some_and(|w| w.text == "--") {
            return self.refuse_at(span, "`eval --`");
        }
        self.code_in_words("eval", arguments)
    }

    fn kill(&mut self, arguments: &[Word]) -> Res<()> {
        for word in arguments {
            let short = word.text.replacen("SIG", "", 1);
            let is_signal = word.text.starts_with("-SIG") || word.text.starts_with("SIG");
            if is_signal && short.len() > 1 {
                self.replace(word.span, short, SIGNAL_NAMES);
            }
        }
        Ok(())
    }

    /// The argument of `exit`, `return`, `break`, `continue` or `shift`. bash takes
    /// `exit -1` as 255 and `return 256` as 0. Anything but one number is an error,
    /// and sh ends the script where bash goes on, or the other way round.
    fn one_number(&mut self, name: &str, arguments: &[Word], span: Span) -> Res<()> {
        let Some(word) = arguments.first().filter(|_| !self.facts.is_sh) else {
            return Ok(());
        };
        if arguments.len() > 1 {
            return self.refuse_at(span, format!("`{name}` with more than one argument"));
        }
        let Some(value) = word.value() else {
            return Ok(());
        };
        let is_status = matches!(name, "exit" | "return");
        match value.trim().parse::<i64>() {
            Ok(n) if is_status && !(0..=255).contains(&n) => {
                let why = "in sh, a status is from 0 to 255";
                self.replace(word.span, (n & 255).to_string(), why);
                Ok(())
            }
            Ok(n) if is_status || n > 0 || (n == 0 && name == "shift") => Ok(()),
            _ => self.refuse_at(word.span, format!("`{name} {}`", word.text)),
        }
    }

    fn let_command(&mut self, argv: &[Word], span: Span) -> Res<()> {
        let [_, expression] = argv else {
            return self.refuse_at(span, "`let` with several expressions");
        };
        let (parts, whole_is_quoted) = match &expression.parts[..] {
            [Part::Double { parts, .. }] => (parts.clone(), true),
            parts => (parts.to_vec(), false),
        };
        // bash does arithmetic on the text itself, where these are errors
        let odd = |p: &Part| match p {
            Part::Single { value, .. } => value.contains(['$', '`', '"', '\\', '\'']),
            Part::Lit { span, .. } => self.source(*span).contains('\\'),
            _ => false,
        };
        if parts.iter().any(odd) {
            return self.refuse_at(span, "`let` with quoted special characters");
        }
        let is_text = |p: &Part| matches!(p, Part::Single { .. } | Part::Lit { .. });
        let expansions: Vec<Part> = parts.into_iter().filter(|p| !is_text(p)).collect();
        // Quotes put around the argument itself do not belong in arithmetic
        self.undo(expression.span);
        let mut tokens = self.arith_tokens(expression.span, &expansions)?;
        if !whole_is_quoted {
            tokens.retain(|t| !t.is("'"));
        }
        let text = self.posix_arith(&tokens, expression.span)?;
        let whole = Span {
            start: argv[0].span.start,
            end: expression.span.end,
        };
        let test = super::arith::is_not_zero(text.trim());
        self.replace(whole, test, "sh has no `let`");
        Ok(())
    }

    // ---- set ---------------------------------------------------------------

    fn set(&mut self, argv: &[Word], span: Span) -> Res<()> {
        let mut kept = Vec::new();
        let mut changed = false;
        let mut at = 1;
        while let Some(word) = argv.get(at) {
            let Some(letters) = option_letters(&word.text) else {
                break;
            };
            let sign = &word.text[..1];
            let mut stay: String = letters
                .chars()
                .filter(|c| !matches!(c, 'o' | 'E' | 'h' | 'B'))
                .collect();
            if let Some(letter) = stay.chars().find(|c| !SET_LETTERS.contains(*c)) {
                return self.refuse_at(span, format!("`set {sign}{letter}`"));
            }
            let mut name = None;
            if letters.contains('o') {
                at += 1;
                // Without a name, sh lists its options
                let Some(word) = argv.get(at) else {
                    return Ok(());
                };
                name = Some(word.text.clone());
            }
            let keep_name = match &name {
                Some(name) => self.keeps_option(name, sign, span)?,
                None => false,
            };
            changed |= stay.len() + usize::from(keep_name) != letters.len();
            if let Some(name) = name.filter(|_| keep_name) {
                stay = format!("{stay}o {name}");
            }
            if !stay.is_empty() {
                kept.push(format!("{sign}{stay}"));
            }
            at += 1;
        }
        if !changed {
            return Ok(());
        }
        kept.extend(argv[at..].iter().map(|w| self.render(w.span)));
        let text = if kept.is_empty() {
            ":".to_string()
        } else {
            format!("set {}", kept.join(" "))
        };
        let whole = Span {
            start: argv[0].span.start,
            end: argv[argv.len() - 1].span.end,
        };
        self.replace(whole, text, "sh does not have this `set` option");
        Ok(())
    }

    /// `at` is the line to blame, `pipeline` the line of the pipeline.
    pub(super) fn refuse_pipefail<T>(&self, at: usize, pipeline: usize) -> Res<T> {
        let what = format!("`set -o pipefail`, which the pipeline on line {pipeline} relies on");
        self.refuse(at, what)
    }

    /// Whether sh has the option; `false` drops one that does nothing here.
    fn keeps_option(&self, name: &str, sign: &str, span: Span) -> Res<bool> {
        match (
            name,
            sign,
            self.facts.pipeline_outside(&self.inside_pipelines),
        ) {
            ("pipefail", "-", Some(line)) => self.refuse_pipefail(self.line_at(span.start), line),
            ("pipefail" | "errtrace" | "posix" | "braceexpand" | "hashall", _, _) => Ok(false),
            _ if SET_NAMES.contains(&name) => Ok(true),
            _ => self.refuse_at(span, format!("`set {sign}o {name}`")),
        }
    }
}

/// How `printf` prints what `echo` does with these options.
fn format_of(flags: &str) -> &'static str {
    if flags.rfind('e') > flags.rfind('E') {
        "%b"
    } else {
        "%s"
    }
}

/// `unset a[1]` and `unset -n`. An option that bash does not know either ends a
/// script for sh, and bash goes on.
fn is_unset_in_bash(arguments: &[Word]) -> bool {
    let flag = arguments.first().map_or("", |w| w.text.as_str());
    let is_known = !flag.starts_with('-') || ["-f", "-v", "--"].contains(&flag);
    !is_known || arguments.iter().any(|w| w.text.contains('['))
}

/// Whether the text of a `${x:-text}` that `echo` gets has a `\`.
fn escapes_in_operand(parts: &[Part]) -> bool {
    parts.iter().any(|part| match part {
        Part::Double { parts, .. } => escapes_in_operand(parts),
        Part::Param { raw, inner, .. } => !cuts(raw) && with_values(raw, inner).contains('\\'),
        _ => false,
    })
}

/// `raw` with the value of each `$'...'` in its place.
fn with_values(raw: &str, inner: &[Part]) -> String {
    inner.iter().fold(raw.to_string(), |text, part| match part {
        Part::AnsiC { raw, .. } => text.replace(raw, &static_text(std::slice::from_ref(part))),
        Part::Param { raw, inner, .. } => text.replace(raw, &with_values(raw, inner)),
        _ => text,
    })
}

/// `-n`, `-e`, `-E` or several of them in one word
fn is_echo_option(word: &&Word) -> bool {
    word.value()
        .is_some_and(|value| text::is_echo_option(&value))
}

/// A `printf` format with one `field` per word, and a blank between two unless one
/// of them brings its own.
fn field_format(blanks: &[Blank], field: &str) -> String {
    let mut format = String::new();
    for (index, blank) in blanks.iter().enumerate() {
        let own = blank.before || index > 0 && blanks[index - 1].after;
        format.push_str(if index == 0 || own { "" } else { " " });
        format.push_str(field);
    }
    format
}

pub(super) fn option_letters(word: &str) -> Option<&str> {
    let letters = word.strip_prefix(['-', '+'])?;
    (!letters.is_empty() && letters.chars().all(|c| c.is_ascii_alphabetic())).then_some(letters)
}

/// Whether opening the file of a redirect can fail.
pub(super) fn can_fail(redirect: &Redirect) -> bool {
    let target = redirect.target.as_ref().map_or("", |w| w.text.as_str());
    match redirect.op.as_str() {
        ">&" | "<&" => !["0", "1", "2", "-"].contains(&target),
        "<<" | "<<-" | "<<<" => false,
        _ => target != "/dev/null",
    }
}

/// The text of a word that does not come from an expansion.
pub(super) fn static_text(parts: &[Part]) -> String {
    let mut out = String::new();
    for part in parts {
        match part {
            Part::Lit { value, .. } | Part::Single { value, .. } => out.push_str(value),
            Part::Double { parts, .. } => out.push_str(&static_text(parts)),
            Part::AnsiC { raw, .. } => {
                let inner = raw.trim_start_matches("$'").trim_end_matches('\'');
                out.push_str(&text::decode_ansi_c(inner).unwrap_or_default());
            }
            _ => {}
        }
    }
    out
}

/// The blank between two words of an `echo`, where a word brings it along
/// because it may not be there at all.
#[derive(Clone, Copy, Default)]
struct Blank {
    before: bool,
    after: bool,
}

fn is_all(part: &Part, names: &[&str]) -> bool {
    matches!(part, Part::Param { raw, .. } if names.contains(&raw.as_str()))
}

/// Whether `word` is no word at all when the script has no arguments.
fn may_vanish(word: &Word) -> bool {
    match word.parts.as_slice() {
        [Part::Double { parts, .. }] => {
            matches!(parts.as_slice(), [part] if is_all(part, &["$@", "${@}"]))
        }
        [part] => is_all(part, &["$@", "${@}", "$*", "${*}"]),
        _ => false,
    }
}

/// Without arguments, `echo "$@" a` prints no blank before the `a`.
fn blanks_between(words: &[Word]) -> Vec<Blank> {
    let first_sure = words.iter().position(|w| !may_vanish(w));
    let blank = |(index, word): (usize, &Word)| {
        let after = first_sure.is_some_and(|sure| index < sure);
        Blank {
            before: may_vanish(word) && !after && index > 0,
            after,
        }
    };
    words.iter().enumerate().map(blank).collect()
}
