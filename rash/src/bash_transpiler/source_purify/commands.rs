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
        self.builtin(&name, &simple.argv, span)
    }

    fn builtin(&mut self, name: &str, argv: &[Word], span: Span) -> Res<()> {
        let arguments = &argv[1..];
        match name {
            "echo" => self.echo(argv),
            "printf" => self.printf(arguments, span),
            "[" | "test" => self.bracket(arguments),
            "source" | "." => self.source_file(&argv[0], arguments),
            "read" => self.read(argv, span),
            "trap" => self.trap(arguments, span),
            "kill" => self.kill(arguments),
            "exit" | "return" => self.status(arguments),
            "set" => self.set(argv, span),
            "let" => self.let_command(argv, span),
            "eval" => self.eval(arguments, span),
            "command" if arguments.len() > 0 && !arguments[0].text.starts_with('-') => {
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
            self.replace(command.span, text);
        }
    }

    // ---- echo and printf ---------------------------------------------------

    /// sh's `echo` reads escapes in any argument and has no `-e`.
    fn echo(&mut self, argv: &[Word]) -> Res<()> {
        let is_option = |w: &&Word| {
            let letters = w
                .value()
                .and_then(|v| v.strip_prefix('-').map(str::to_string));
            letters.is_some_and(|l| !l.is_empty() && l.chars().all(|c| "neE".contains(c)))
        };
        let count = argv[1..].iter().take_while(is_option).count();
        let (options, words) = argv[1..].split_at(count);
        let flags: String = options.iter().filter_map(Word::value).collect();
        let escapes = flags.rfind('e') > flags.rfind('E');
        let backslash = words.iter().any(|w| static_text(&w.parts).contains('\\'));
        let plain = options.is_empty() || (options.len() == 1 && flags == "-n");
        if plain && !backslash {
            return Ok(());
        }
        for word in words {
            self.one_field(word)?;
            if escapes {
                self.echo_escapes(word)?;
            }
        }
        let field = if escapes { "%b" } else { "%s" };
        let newline = if flags.contains('n') { "" } else { "\\n" };
        let format = vec![field; words.len()].join(" ");
        let replaced = Span {
            start: argv[0].span.start,
            end: options.last().unwrap_or(&argv[0]).span.end,
        };
        self.replace(replaced, format!("printf '{format}{newline}'"));
        Ok(())
    }

    /// `printf` needs to know how many words it prints.
    fn one_field(&mut self, word: &Word) -> Res<()> {
        for part in &word.parts {
            let all = |p: &Part| matches!(p, Part::Param { raw, .. } if raw == "$@" || raw == "${@}" || raw == "$*" || raw == "${*}");
            match part {
                Part::Lit { glob: true, .. } => {
                    return self.refuse_at(
                        word.span,
                        format!("`{}` in an `echo` with escapes", word.text),
                    );
                }
                Part::Double { parts, .. } => {
                    for part in parts.iter().filter(|p| all(p)) {
                        self.replace(part.span(), "$*");
                    }
                }
                part if all(part) => self.replace(part.span(), "\"$*\""),
                _ => {}
            }
        }
        Ok(())
    }

    fn echo_escapes(&mut self, word: &Word) -> Res<()> {
        if !word.is_static() && self.facts.bash_escapes {
            return self.refuse_at(
                word.span,
                "`echo -e` with a variable, in a script that uses `\\e`, `\\x` or `\\u` (write `\\033`)",
            );
        }
        self.portable_parts(&word.parts, false, EscapeStyle::PercentB);
        Ok(())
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
                        self.replace(*span, quoted);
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
        Ok(())
    }

    // ---- other builtins ----------------------------------------------------

    /// `source f` is `. ./f`: sh looks for a bare name only in `PATH`.
    fn source_file(&mut self, command: &Word, arguments: &[Word]) -> Res<()> {
        let [file] = arguments else {
            return self.refuse_at(command.span, format!("`{}` with arguments", command.text));
        };
        if command.text != "." {
            self.replace(command.span, ".");
        }
        if file.value().is_some_and(|f| !f.contains('/')) {
            let path = format!("./{}", self.render(file.span));
            self.replace(file.span, path);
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
                self.replace(last, "IFS= read REPLY");
            } else {
                let end = format!("{} REPLY", self.render(last));
                self.replace(last, end);
                let first = format!("IFS= {}", self.render(argv[0].span));
                self.replace(argv[0].span, first);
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
                self.replace(signal.span, posix);
            }
        }
        self.code_argument(action)
    }

    /// Purify a script that is the argument of `trap` or `eval`.
    fn code_argument(&mut self, word: &Word) -> Res<()> {
        let Some(code) = word.value().filter(|c| !c.is_empty() && c != "-") else {
            return Ok(());
        };
        let purified = self.nested(&code, self.line_at(word.span.start))?;
        if purified != code {
            self.replace(word.span, text::single_quoted(&purified));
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
                self.replace(word.span, short);
            }
        }
        Ok(())
    }

    /// bash takes `exit -1` as 255.
    fn status(&mut self, arguments: &[Word]) -> Res<()> {
        if let [word] = arguments {
            let number = word.value().and_then(|v| v.parse::<i64>().ok());
            if let Some(n) = number.filter(|n| *n < 0) {
                self.replace(word.span, (n & 255).to_string());
            }
        }
        Ok(())
    }

    fn let_command(&mut self, argv: &[Word], span: Span) -> Res<()> {
        let [_, expression] = argv else {
            return self.refuse_at(span, "`let` with several expressions");
        };
        let parts: Vec<Part> = match &expression.parts[..] {
            [Part::Double { parts, .. }] => parts.clone(),
            parts => parts.to_vec(),
        };
        if parts.iter().any(|p| matches!(p, Part::Single { .. })) {
            return self.refuse_at(span, "`let` with single quotes");
        }
        // Quotes put around the argument itself do not belong in arithmetic
        self.replace(expression.span, self.source(expression.span));
        self.edits.retain(|e| e.span != expression.span);
        let text = self.expression(expression.span, &parts)?;
        let whole = Span {
            start: argv[0].span.start,
            end: expression.span.end,
        };
        self.replace(whole, super::arith::is_not_zero(text.trim()));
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
        self.replace(whole, text);
        Ok(())
    }

    /// Whether sh has the option; `false` drops one that does nothing here.
    fn keeps_option(&self, name: &str, sign: &str, span: Span) -> Res<bool> {
        match (name, sign, self.facts.first_pipeline) {
            ("pipefail", "-", Some(line)) => {
                let line = line + self.first_line - 1;
                self.refuse_at(
                    span,
                    format!("`set -o pipefail`, which the pipeline on line {line} relies on"),
                )
            }
            ("pipefail" | "errtrace" | "posix" | "braceexpand" | "hashall", _, _) => Ok(false),
            _ if SET_NAMES.contains(&name) => Ok(true),
            _ => self.refuse_at(span, format!("`set {sign}o {name}`")),
        }
    }
}

fn option_letters(word: &str) -> Option<&str> {
    let letters = word.strip_prefix(['-', '+'])?;
    (!letters.is_empty() && letters.chars().all(|c| c.is_ascii_alphabetic())).then_some(letters)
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
