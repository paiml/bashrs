//! Simple commands, and the builtins that differ between bash and sh.

use super::text::EscapeStyle;
use super::{text, Editor, Res};
use crate::bash_parser::shell_ast::*;

/// Builtins and keywords sh does not have.
const BASH_COMMANDS: [&str; 19] = [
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
];

/// An assignment before one of these outlives the command in sh.
const SPECIAL_BUILTINS: [&str; 14] = [
    ":", ".", "source", "eval", "exec", "exit", "export", "readonly", "return", "set", "shift",
    "trap", "unset", "times",
];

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

const ONE_TEXT: &str = "`echo` joins its arguments with spaces; `printf` needs them joined";
const READ_NAMES: &str = "in sh, `read` needs the name of a variable";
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
        let own_function = self.facts.functions.contains(&name);
        if ["declare", "typeset", "local", "export", "readonly"].contains(&name.as_str())
            && !own_function
        {
            return self.declaration(&name, simple);
        }
        for word in &simple.argv {
            self.argument(word)?;
        }
        if own_function {
            return Ok(());
        }
        if !simple.assignments.is_empty() && SPECIAL_BUILTINS.contains(&name.as_str()) {
            return self.refuse_at(span, format!("an assignment before `{name}`"));
        }
        self.idempotent(simple);
        self.builtin(&name, &simple.argv, span)?;
        self.survive_errors(&name, simple);
        Ok(())
    }

    /// An error in one of these ends the script in sh, but not in bash.
    /// `command` in front of it makes sh go on too.
    pub(super) fn survive_errors(&mut self, name: &str, simple: &Simple) {
        let may_fail = match name {
            "shift" | "." | "source" => true,
            "exit" | "return" => false,
            _ => SPECIAL_BUILTINS.contains(&name) && simple.redirects.iter().any(can_fail),
        };
        if !may_fail || self.facts.is_sh {
            return;
        }
        let command = simple.argv[0].span;
        let safe = match name {
            ":" => "true".to_string(),
            _ => format!("command {}", self.render(command)),
        };
        self.replace(
            command,
            safe,
            "an error in this command ends an sh script, but not a bash script",
        );
    }

    fn builtin(&mut self, name: &str, argv: &[Word], span: Span) -> Res<()> {
        let arguments = &argv[1..];
        match name {
            "echo" => self.echo(argv),
            "printf" => self.printf(arguments, span),
            "[" => self.bracket(&arguments[..arguments.len().saturating_sub(1)]),
            "test" => self.bracket(arguments),
            "source" | "." => self.source_file(&argv[0], arguments),
            "read" => self.read(argv, span),
            "trap" => self.trap(arguments, span),
            "kill" => self.kill(arguments),
            "exit" | "return" => self.status(arguments),
            "set" => self.set(argv, span),
            "let" => self.let_command(argv, span),
            "eval" => self.eval(arguments, span),
            "command" if !arguments.is_empty() && !arguments[0].text.starts_with('-') => {
                let inner = arguments[0].value().unwrap_or_default();
                self.builtin(&inner, arguments, span)
            }
            _ if BASH_COMMANDS.contains(&name) => self.refuse_at(span, format!("`{name}`")),
            _ => self.refuse_bash_flags(name, arguments, span),
        }
    }

    fn refuse_bash_flags(&self, name: &str, arguments: &[Word], span: Span) -> Res<()> {
        let flag = arguments.first().map_or("", |w| w.text.as_str());
        let has_flag = flag.starts_with('-') && flag.len() > 1;
        let refused = match name {
            "type" | "hash" | "exec" => has_flag && flag != "--" && flag != "-r",
            "wait" => flag == "-n" || flag == "-p" || flag == "-f",
            "unset" => arguments.iter().any(|w| w.text.contains('[')) || flag == "-n",
            _ => false,
        };
        if refused {
            return self.refuse_at(span, format!("`{name} {flag}`"));
        }
        Ok(())
    }

    /// `mkdir -p` and `rm -f` succeed however often they run.
    fn idempotent(&mut self, simple: &Simple) {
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
        }
    }

    // ---- echo and printf ---------------------------------------------------

    /// sh's `echo` reads escapes in any argument, those in the value of a
    /// variable too, and has neither `-e` nor `-n`. `printf` prints what bash does.
    fn echo(&mut self, argv: &[Word]) -> Res<()> {
        let count = argv[1..].iter().take_while(is_echo_option).count();
        let (options, words) = argv[1..].split_at(count);
        let flags: String = options.iter().filter_map(Word::value).collect();
        let escapes = flags.rfind('e') > flags.rfind('E');
        let backslash = words.iter().any(|w| static_text(&w.parts).contains('\\'));
        if options.is_empty() && !backslash && self.stays_echo(words) {
            return Ok(());
        }
        let blanks = blanks_between(words);
        for (index, word) in words.iter().enumerate() {
            self.one_field(word, blanks[index])?;
            if escapes {
                self.echo_escapes(word)?;
            }
        }
        let field = if escapes { "%b" } else { "%s" };
        let newline = if flags.contains('n') { "" } else { "\\n" };
        let format = field_format(&blanks, field);
        let replaced = Span {
            start: argv[0].span.start,
            end: options.last().unwrap_or(&argv[0]).span.end,
        };
        self.replace(
            replaced,
            format!("printf '{format}{newline}'"),
            "`echo` treats options and backslashes differently in each sh",
        );
        Ok(())
    }

    /// Whether an `echo` without options or escapes is left as it is. Warns if a
    /// value could then print differently.
    fn stays_echo(&mut self, words: &[Word]) -> bool {
        let may_hold = |w: &Word| self.facts.may_hold_backslash(&w.parts);
        // In a script for sh, its `echo` is what the author sees
        if self.facts.is_sh || !words.iter().any(may_hold) {
            return true;
        }
        let Some(word) = words.iter().find(|w| self.is_several(&w.parts)) else {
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

    /// Whether how many words these are, or what is between them, is only known
    /// when the script runs
    fn is_several(&self, parts: &[Part]) -> bool {
        parts.iter().any(|part| match part {
            // A `~` is one word
            Part::Lit { glob, value, .. } => *glob && value.contains(['*', '?', '[', '{']),
            Part::Double { parts, .. } => self.is_several(parts),
            Part::Param { raw, .. } => self.facts.sets_ifs && (raw == "$@" || raw == "${@}"),
            _ => false,
        })
    }

    /// `printf` needs to know how many words it prints.
    fn one_field(&mut self, word: &Word, blank: Blank) -> Res<()> {
        if self.is_several(&word.parts) {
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
        if self.facts.bash_escapes && self.value_may_add_escape(&word.parts) {
            return self.refuse_at(
                word.span,
                "`echo -e` or `%b` with a variable, in a script that uses `\\e`, `\\x` or `\\u` (write `\\033`)",
            );
        }
        self.portable_parts(&word.parts, false, EscapeStyle::PercentB);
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
        if text.contains("%q") || text.contains("%(") {
            return self.refuse_at(format.span, format!("the `printf` format {}", format.text));
        }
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
            let upper = name.to_uppercase();
            let posix = upper.strip_prefix("SIG").unwrap_or(&upper);
            if ["ERR", "DEBUG", "RETURN"].contains(&posix) {
                return self.refuse_at(signal.span, format!("`trap` on {posix}"));
            }
            if posix != name {
                self.replace(signal.span, posix, SIGNAL_NAMES);
            }
        }
        self.code_argument(action)
    }

    /// Purify a script that is the argument of `trap` or `eval`.
    fn code_argument(&mut self, word: &Word) -> Res<()> {
        let Some(code) = word.value().filter(|c| !c.is_empty() && c != "-") else {
            return Ok(());
        };
        let purified = self.nested(&code, word.span.start)?;
        if purified != code {
            let why = "the script inside this text is purified too";
            self.replace(word.span, text::single_quoted(&purified), why);
        }
        Ok(())
    }

    fn eval(&mut self, arguments: &[Word], _span: Span) -> Res<()> {
        match arguments {
            [code] => self.code_argument(code),
            _ => Ok(()),
        }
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

    /// bash takes `exit -1` as 255 and `return 256` as 0.
    fn status(&mut self, arguments: &[Word]) -> Res<()> {
        if let [word] = arguments {
            let number = word.value().and_then(|v| v.parse::<i64>().ok());
            if let Some(n) = number.filter(|n| !(0..=255).contains(n)) {
                self.replace(
                    word.span,
                    (n & 255).to_string(),
                    "in sh, a status is from 0 to 255",
                );
            }
        }
        Ok(())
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
        self.forget(expression.span);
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
                name = argv.get(at).map(|w| w.text.clone());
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

/// `-n`, `-e`, `-E` or several of them in one word
fn is_echo_option(word: &&Word) -> bool {
    let value = word.value().unwrap_or_default();
    let letters = value.strip_prefix('-').unwrap_or_default();
    !letters.is_empty() && letters.chars().all(|c| "neE".contains(c))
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

fn option_letters(word: &str) -> Option<&str> {
    let letters = word.strip_prefix(['-', '+'])?;
    (!letters.is_empty() && letters.chars().all(|c| c.is_ascii_alphabetic())).then_some(letters)
}

/// Whether opening the file of a redirect can fail.
fn can_fail(redirect: &Redirect) -> bool {
    let target = redirect.target.as_ref().map_or("", |w| w.text.as_str());
    match redirect.op.as_str() {
        ">&" | "<&" => !["0", "1", "2", "-"].contains(&target),
        "<<" | "<<-" | "<<<" => false,
        _ => target != "/dev/null",
    }
}

/// The text of a word that does not come from an expansion.
fn static_text(parts: &[Part]) -> String {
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
