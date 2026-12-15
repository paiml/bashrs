// SC2120: foo references arguments, but none are ever passed
//
// The complement of SC2119. Flags a function that reads $1..$N, $@, $* or $#
// when this file calls it at least once and every call passes no arguments.
// Any use of the name the rule cannot classify silences it; a function never
// called is not reported.

use crate::linter::{Diagnostic, LintResult, Severity, Span};
use once_cell::sync::Lazy;
use regex::Regex;
use std::collections::{HashMap, HashSet};

/// One piece of a word: literal characters, a parameter form, or a quoted run. Inside double
/// quotes only `\$` (a literal dollar) and the parameter forms are allowed; `$$` is the pid.
const PART: &str = r#"(?:[A-Za-z0-9_./:@%+=,-]|\$(?:[A-Za-z_][A-Za-z0-9_]*|\{[A-Za-z0-9_]+\}|[1-9@*#$])|"(?:[^"\\`${}]|\\\$|\$(?:[A-Za-z_][A-Za-z0-9_]*|\{[A-Za-z0-9_]+\}|[1-9@*#$]))*"|'[^'\\]*')"#;

/// A redirect target: an unquoted word, so no quote, `$` or separator can hide in it.
const TARGET: &str = r"[A-Za-z0-9_./-]+";

/// An item of a command: a redirection (`>f`, `>>f`, `2>f`, `2>&1`, `>&2`) or a word.
fn item_pattern() -> String {
    format!(r"(?:\d?(?:>>|>&|>)[ \t]*{TARGET}|{PART}+)")
}

/// A command: items separated by blanks.
fn command_pattern() -> String {
    let item = item_pattern();
    format!(r"{item}(?:[ \t]+{item})*")
}

/// A command list: commands joined by `;`, `&&`, `||` or `|`.
fn body_pattern() -> String {
    let cmd = command_pattern();
    format!(r"{cmd}(?:[ \t]*(?:;|&&|\|\|?)[ \t]*{cmd})*")
}

/// Whole-line match of a pattern, with the leading and trailing blanks allowed.
fn anchored(pattern: &str) -> Regex {
    Regex::new(&format!(r"^[ \t]*(?:{pattern})[ \t]*$")).unwrap()
}

static BLANK: Lazy<Regex> = Lazy::new(|| anchored(""));
static CLOSE: Lazy<Regex> = Lazy::new(|| anchored(r"\}"));
static OPEN: Lazy<Regex> = Lazy::new(|| anchored(r"([A-Za-z_][A-Za-z0-9_]*)\(\)[ \t]*\{"));
static ONE_LINE: Lazy<Regex> = Lazy::new(|| {
    let body = body_pattern();
    anchored(&format!(
        r"([A-Za-z_][A-Za-z0-9_]*)\(\)[ \t]*\{{[ \t]+{body}[ \t]*;[ \t]*\}}"
    ))
});
static COMMAND_LINE: Lazy<Regex> = Lazy::new(|| {
    let body = body_pattern();
    anchored(&format!(r"{body}[ \t]*;?"))
});

/// A command whose name word is quoted, or is preceded by redirections and assignments and then
/// quoted: its name is invisible to the rule. The check starts at a command start (line start,
/// `;` `&` `|` `(` `{`), so a quote in an argument is not matched.
static QUOTED_NAME: Lazy<Regex> = Lazy::new(|| {
    Regex::new(concat!(
        r#"(?:^|[;&|({])[ \t]*"#,
        r#"(?:(?:\d?(?:>>|>&|>)[ \t]*[A-Za-z0-9_./-]+|[A-Za-z_]\w*=(?:"[^"]*"|'[^']*'|[^ \t;&|(){}"'])*)[ \t]+)*"#,
        r#"[^ \t;&|(){}]*["']"#,
    ))
    .unwrap()
});

/// A reserved word, or a word that sets the positional parameters, anywhere on the line.
static NOT_PLAIN_WORD: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?:^|[ \t;&|])(?:if|then|else|elif|fi|for|while|until|select|do|done|case|esac|in|function|time|coproc|set|shift|eval|source|\.)(?:[ \t;&|]|$)",
    )
    .unwrap()
});

/// `name() {` or `function name {` or `function name() {`; group 1 or 2 is the name.
static FUNCTION_DEF: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^\s*(?:function\s+([A-Za-z_]\w*)\s*(?:\(\s*\))?|([A-Za-z_]\w*)\s*\(\s*\))\s*\{")
        .unwrap()
});

/// A `$` and what follows it: group 1 is `$` for the pid `$$`, which is not a read. The reads are
/// $1..$9, ${10}, $@, $*, $#.
static ARG_REFERENCE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"\$(\$|[@*#]|\{[@*#]\}|[1-9]|\{[1-9]\d*\})").unwrap());

/// A heredoc delimiter the tracker follows: a plain word, optionally in one pair of quotes.
static HEREDOC_WORD: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"^(?:"[A-Za-z_]\w*"|'[A-Za-z_]\w*'|[A-Za-z_]\w*)"#).unwrap());

/// A redirection that duplicates or merges a descriptor (`2>&1`, `>&2`, `&>file`). Its `&` is not
/// a command separator.
static FD_DUP: Lazy<Regex> = Lazy::new(|| Regex::new(r"\d*[<>]&[\w-]*|&>>?[^\s;&|()`]*").unwrap());

/// The head of a function defined inside a body: `name() {` or `function name {`.
static NESTED_DEF: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?:\bfunction\s+[^\s(){};]+\s*(?:\(\s*\))?|[^\s(){};]+\s*\(\s*\))\s*\{").unwrap()
});

/// `<<WORD`, `<<-WORD`, `<<'WORD'`, `<<"WORD"`; group 1 is `-` for the tab-stripping form.
/// A `<<<` here-string does not match.
static HEREDOC_START: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"(?:^|[^<])<<(-?)\s*["']?([A-Za-z_]\w*)"#).unwrap());

/// A word that could be a function name: a run outside separators and quotes.
static WORD: Lazy<Regex> = Lazy::new(|| Regex::new(r#"[^\s;&|()`"'<>=$\[\]{}!]+"#).unwrap());

/// Quote and escape state carried across the characters of one line.
#[derive(Default)]
struct Quoting {
    single: bool,
    double: bool,
    escaped: bool,
    /// Open `${` expansions inside double quotes, whose closing `}` is still to come.
    expansions: usize,
    /// A brace the brace count cannot follow: one in double quotes outside `${`.
    odd: bool,
}

impl Quoting {
    /// Update the state for an unescaped character outside single quotes.
    /// Returns false when a comment starts here, so the rest is not code.
    fn step(&mut self, ch: char, prev: Option<char>) -> bool {
        match ch {
            '\\' => self.escaped = true,
            '\'' if !self.double => self.single = true,
            '"' => self.double = !self.double,
            '#' if !self.double && prev.is_none_or(|p| " \t;&|(".contains(p)) => return false,
            _ => {}
        }
        true
    }

    /// Track `${` inside double quotes; any other brace there makes the file too odd to scan.
    fn brace_in_quotes(&mut self, ch: char, prev: Option<char>) {
        if !self.double {
            return;
        }
        match ch {
            '{' if prev == Some('$') => self.expansions += 1,
            '}' if self.expansions > 0 => self.expansions -= 1,
            '{' | '}' => self.odd = true,
            _ => {}
        }
    }
}

/// Blank single-quoted text, escaped braces and a trailing comment, so only code is read.
/// `quoting` comes in with the double-quote state of the previous line.
fn code_of(line: &str, quoting: &mut Quoting) -> String {
    let mut out = String::new();
    for ch in line.chars() {
        if quoting.single {
            quoting.single = ch != '\'';
            out.push(if quoting.single { ' ' } else { '\'' });
            continue;
        }
        if quoting.escaped {
            quoting.escaped = false;
            out.push(if matches!(ch, '{' | '}') { ' ' } else { ch });
            continue;
        }
        let prev = out.chars().last();
        if !quoting.step(ch, prev) {
            break;
        }
        quoting.brace_in_quotes(ch, prev);
        out.push(ch);
    }
    if quoting.expansions > 0 {
        quoting.odd = true;
    }
    out
}

/// True when a positional parameter is read: a `$1`, `$@`, `$#` and the like that is not the pid
/// `$$` and is not escaped (an odd run of backslashes before the `$`).
fn reads_argument(text: &str) -> bool {
    ARG_REFERENCE.captures_iter(text).any(|c| {
        let Some(whole) = c.get(0) else {
            return false;
        };
        let is_pid = c.get(1).is_some_and(|g| g.as_str() == "$");
        let backslashes = text[..whole.start()]
            .chars()
            .rev()
            .take_while(|&ch| ch == '\\')
            .count();
        !is_pid && backslashes % 2 == 0
    })
}

/// True when a `<<` on this line starts a heredoc the tracker cannot follow: a delimiter that is
/// not a plain (optionally quoted) word, or a `<<` after a quote on the same line.
fn odd_heredoc(raw: &str) -> bool {
    if raw.trim_start().starts_with('#') {
        return false;
    }
    raw.match_indices("<<").any(|(at, _)| {
        let before = &raw[..at];
        let after = &raw[at + 2..];
        if after.starts_with('<') || before.ends_with('<') {
            return false;
        }
        before.contains(['"', '\''])
            || !HEREDOC_WORD.is_match(after.trim_start_matches(['-', ' ', '\t']))
    })
}

/// True when every `}` closes an earlier `{`, and every `{` is closed by the end of the code.
fn braces_balanced(code: &[String]) -> bool {
    let mut depth = 0usize;
    for ch in code.iter().flat_map(|line| line.chars()) {
        match ch {
            '{' => depth += 1,
            '}' => match depth.checked_sub(1) {
                Some(d) => depth = d,
                None => return false,
            },
            _ => {}
        }
    }
    depth == 0
}

/// Scan `text` for the brace that closes a body; `depth` carries the nesting.
/// Returns the byte offset of that brace, or None when the body goes on.
fn closing_brace(text: &str, depth: &mut usize) -> Option<usize> {
    for (j, ch) in text.char_indices() {
        match ch {
            '{' => *depth += 1,
            '}' => {
                *depth -= 1;
                if *depth == 0 {
                    return Some(j);
                }
            }
            _ => {}
        }
    }
    None
}

/// `body` without the text of functions defined inside it, so their `$1` is not the outer's.
fn strip_nested(body: &str) -> String {
    let mut text = body.to_string();
    while let Some(m) = NESTED_DEF.find(&text).map(|m| (m.start(), m.end())) {
        let mut depth = 1usize;
        let end = closing_brace(&text[m.1..], &mut depth).map_or(text.len(), |j| m.1 + j + 1);
        text.replace_range(m.0..end, "");
    }
    text
}

/// A heredoc body still open: its terminator word and whether `<<-` strips tabs.
struct Heredoc {
    word: String,
    dash: bool,
}

/// The heredocs a raw line starts; a comment line starts none.
fn heredocs_started(raw: &str) -> Vec<Heredoc> {
    if raw.trim_start().starts_with('#') {
        return Vec::new();
    }
    HEREDOC_START
        .captures_iter(raw)
        .map(|c| Heredoc {
            word: c[2].to_string(),
            dash: &c[1] == "-",
        })
        .collect()
}

/// Consume `raw` if it is inside an open heredoc body: Some(true) for a body line, Some(false)
/// when no heredoc is open, None when the body runs a substitution (unsure).
fn heredoc_line(pending: &mut Vec<Heredoc>, raw: &str) -> Option<bool> {
    let Some(open) = pending.first() else {
        return Some(false);
    };
    let line = if open.dash {
        raw.trim_start_matches('\t')
    } else {
        raw
    };
    if line == open.word {
        pending.remove(0);
    }
    (!raw.contains("$(") && !raw.contains('`')).then_some(true)
}

/// Per line: its code, and whether it starts inside a double-quoted string. Heredoc
/// bodies come out empty. None when a single quote or a heredoc is still open at a
/// line's end or at end of file, or a heredoc body runs a substitution: stay silent.
fn code_lines(source: &str) -> Option<(Vec<String>, Vec<bool>)> {
    let mut code = Vec::new();
    let mut in_string = Vec::new();
    let mut pending: Vec<Heredoc> = Vec::new();
    let mut double = false;
    for raw in source.lines() {
        if heredoc_line(&mut pending, raw)? {
            code.push(String::new());
            in_string.push(false);
            continue;
        }
        // A backslash continuation can join a name to the line before it: not modelled.
        if raw.ends_with('\\') || odd_heredoc(raw) {
            return None;
        }
        let mut quoting = Quoting {
            double,
            ..Quoting::default()
        };
        code.push(code_of(raw, &mut quoting));
        if quoting.single || quoting.odd {
            return None;
        }
        in_string.push(double);
        double = quoting.double;
        pending.extend(heredocs_started(raw));
    }
    let closed = pending.is_empty() && !double && braces_balanced(&code);
    closed.then_some((code, in_string))
}

/// The text of the body opened by the `{` that ends at byte `from` on line `start`.
fn body_text(code: &[String], start: usize, from: usize) -> String {
    let mut depth = 1usize;
    let mut body = String::new();
    for (k, line) in code.iter().enumerate().skip(start) {
        let text = if k == start {
            &line[from..]
        } else {
            line.as_str()
        };
        match closing_brace(text, &mut depth) {
            Some(j) => {
                body.push_str(&text[..j]);
                break;
            }
            None => body.push_str(text),
        }
    }
    body
}

/// True when a word starting at byte `start` is in command position.
fn command_position(line: &str, start: usize) -> bool {
    let before = line[..start].trim_end();
    match before.chars().last() {
        None => true,
        Some(c) if ";&|(`".contains(c) => true,
        Some(_) => matches!(
            before
                .rsplit(|c: char| c.is_whitespace() || ";&|()".contains(c))
                .next(),
            Some("then" | "do" | "else" | "elif" | "if" | "while" | "until" | "!" | "time" | "{")
        ),
    }
}

/// How one use of a function name is made.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Call {
    /// A command with no arguments (redirections do not count).
    Bare,
    /// A command with at least one argument.
    Args,
    /// Anything the rule cannot classify.
    Unknown,
}

/// Classify the command whose name ends at byte `end` of `line`.
fn classify(line: &str, end: usize) -> Call {
    let rest = &line[end..];
    if rest.starts_with(|c: char| !(c.is_whitespace() || ";&|`<>".contains(c))) {
        return Call::Unknown;
    }
    let plain = FD_DUP.replace_all(rest, " ");
    let cmd = plain
        .split(|c: char| ";&|()`".contains(c))
        .next()
        .unwrap_or("");
    let mut words = cmd.split_whitespace();
    while let Some(word) = words.next() {
        let body = word.trim_start_matches(|c: char| c.is_ascii_digit());
        if body.starts_with(['>', '<']) {
            // A bare redirection operator takes the next word as its target.
            if body.trim_start_matches(['>', '<']).is_empty() {
                words.next();
            }
        } else {
            return Call::Args;
        }
    }
    Call::Bare
}

/// One function defined in the file and how its name is used.
#[derive(Default)]
struct Function {
    name: String,
    /// 1-based line of the definition.
    line: usize,
    /// Line index and byte offset of the name in its definition.
    header: (usize, usize),
    uses_args: bool,
    bare_calls: usize,
    arg_calls: usize,
    unknown: bool,
}

/// The name of a function defined on this line and the byte offset where its header ends.
fn header_name(line: &str) -> Option<(regex::Match<'_>, usize)> {
    let cap = FUNCTION_DEF.captures(line)?;
    let name = cap.get(1).or(cap.get(2))?;
    Some((name, cap.get(0).map_or(0, |whole| whole.end())))
}

/// Pass 1: every distinct function defined in the file, first definition wins.
fn definitions(code: &[String], in_string: &[bool]) -> Vec<Function> {
    let mut functions: Vec<Function> = Vec::new();
    for (i, line) in code.iter().enumerate() {
        let Some((name, from)) = header_name(line).filter(|_| !in_string[i]) else {
            continue;
        };
        if functions.iter().any(|f| f.name == name.as_str()) {
            continue;
        }
        let body = body_text(code, i, from);
        functions.push(Function {
            name: name.as_str().to_string(),
            line: i + 1,
            header: (i, name.start()),
            uses_args: reads_argument(&strip_nested(&body)),
            ..Default::default()
        });
    }
    functions
}

/// Count one use of a function: bare, with arguments, or unclassified.
fn tally(func: &mut Function, kind: Call) {
    match kind {
        Call::Bare => func.bare_calls += 1,
        Call::Args => func.arg_calls += 1,
        Call::Unknown => func.unknown = true,
    }
}

/// How the name at `word` is used on `line`; a line that starts inside a string is unclassified.
fn use_kind(line: &str, word: regex::Match<'_>, in_string: bool) -> Call {
    let quoted = line[..word.start()].matches('"').count() % 2 == 1;
    if in_string || quoted || line.ends_with('\\') || !command_position(line, word.start()) {
        Call::Unknown
    } else {
        classify(line, word.end())
    }
}

/// Pass 2: classify every use of each defined name that the rule can see.
fn tally_uses(code: &[String], in_string: &[bool], functions: &mut [Function]) {
    let slot: HashMap<String, usize> = functions
        .iter()
        .enumerate()
        .map(|(k, f)| (f.name.clone(), k))
        .collect();
    for (i, line) in code.iter().enumerate() {
        for word in WORD.find_iter(line) {
            let Some(&k) = slot.get(word.as_str()) else {
                continue;
            };
            let func = &mut functions[k];
            if func.header != (i, word.start()) {
                tally(func, use_kind(line, word, in_string[i]));
            }
        }
    }
}

/// True when a function reads arguments but is only ever called with none.
fn reportable(func: &Function) -> bool {
    func.uses_args && !func.unknown && func.bare_calls > 0 && func.arg_calls == 0
}

/// The diagnostic for one reportable function.
fn diagnostic(func: &Function) -> Diagnostic {
    Diagnostic::new(
        "SC2120",
        Severity::Info,
        format!(
            "{} references arguments, but none are ever passed",
            func.name
        ),
        Span::new(func.line, 1, func.line, func.name.len() + 1),
    )
}

/// The line without its trailing comment: a `#` at the start or after a blank or separator.
/// A `#` inside quotes cuts the line where a quote is still open, so the rest is not plain.
fn strip_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let cut = (0..bytes.len()).find(|&i| {
        bytes[i] == b'#' && (i == 0 || matches!(bytes[i - 1], b' ' | b'\t' | b';' | b'&' | b'|'))
    });
    cut.map_or(line, |i| &line[..i])
}

/// Classify one line against the plain grammar and update the function nesting. `depth` is 1
/// inside a function body; `names` holds the functions defined so far.
fn plain_line(line: &str, depth: &mut usize, names: &mut HashSet<String>) -> bool {
    if NOT_PLAIN_WORD.is_match(line) || QUOTED_NAME.is_match(line) {
        return false;
    }
    if BLANK.is_match(line) || COMMAND_LINE.is_match(line) {
        return true;
    }
    if CLOSE.is_match(line) {
        return std::mem::replace(depth, 0) == 1;
    }
    plain_header(line, depth, names)
}

/// A function header line: `name() {` opens a body, `name() { cmds; }` is complete on the line.
/// Only top-level definitions are plain, and each name is defined once.
fn plain_header(line: &str, depth: &mut usize, names: &mut HashSet<String>) -> bool {
    if let Some(cap) = OPEN.captures(line) {
        if *depth != 0 || !names.insert(cap[1].to_string()) {
            return false;
        }
        *depth = 1;
        return true;
    }
    ONE_LINE
        .captures(line)
        .is_some_and(|cap| *depth == 0 && names.insert(cap[1].to_string()))
}

/// True when every line of the file is in the plain grammar: blank, a function header
/// (`name() {` or `name() { cmds; }`, top level only, each name defined once), a lone `}`, or
/// a command list of simple words, `;` `&&` `||` `|` and simple redirections. Anything else
/// (parentheses, backticks, `$(`, `<(`, quotes that span lines, backslashes, reserved words,
/// `set`-like builtins, a quoted command name, a quoted redirect target) makes the whole file
/// silent, and so does any mention of shellcheck (a directive can change what it reports).
fn file_is_plain(source: &str) -> bool {
    // Any mention of shellcheck may be a directive that changes what it reports: silence the file.
    if source.to_ascii_lowercase().contains("shellcheck") {
        return false;
    }
    let mut depth = 0usize;
    let mut names = HashSet::new();
    source
        .split('\n')
        .all(|raw| plain_line(strip_comment(raw), &mut depth, &mut names))
        && depth == 0
}

pub fn check(source: &str) -> LintResult {
    if !file_is_plain(source) {
        return LintResult::new();
    }
    // Quoting or a heredoc that cannot be tracked to the end of the file: stay silent.
    let Some((code, in_string)) = code_lines(source) else {
        return LintResult::new();
    };
    let mut functions = definitions(&code, &in_string);
    tally_uses(&code, &in_string, &mut functions);

    // Pass 3: report functions that read arguments but are only called with none.
    let mut result = LintResult::new();
    for func in functions.iter().filter(|f| reportable(f)) {
        result.add(diagnostic(func));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sc2120_uses_args_but_never_passed() {
        let code = r#"
my_func() { echo "hello $1"; }
my_func
"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
        assert_eq!(result.diagnostics[0].code, "SC2120");
        assert_eq!(result.diagnostics[0].severity, Severity::Info);
        assert!(result.diagnostics[0].message.contains("my_func"));
        assert!(result.diagnostics[0].message.contains("arguments"));
    }

    #[test]
    fn test_sc2120_args_passed_ok() {
        let code = r#"
my_func() { echo "hello $1"; }
my_func "world"
"#;
        assert_eq!(check(code).diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2120_no_args_used_ok() {
        let code = r#"
my_func() { echo "hello"; }
my_func
"#;
        assert_eq!(check(code).diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2120_uses_at_and_star() {
        for body in ["$@", "$*"] {
            let code = format!("my_func() {{ echo \"{body}\"; }}\nmy_func\n");
            assert_eq!(check(&code).diagnostics.len(), 1, "{body}");
        }
    }

    #[test]
    fn test_sc2120_uses_numbered_and_braced_param() {
        let numbered = "my_func() { local val=\"$2\"; echo \"$val\"; }\nmy_func\n";
        let braced = "my_func() { echo \"${1}\"; }\nmy_func\n";
        assert_eq!(check(numbered).diagnostics.len(), 1);
        assert_eq!(check(braced).diagnostics.len(), 1);
    }

    #[test]
    fn test_sc2120_multiple_functions() {
        let code = r#"
good_func() { echo "hello $1"; }
bad_func() { echo "world $1"; }
good_func "arg"
bad_func
"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
        assert!(result.diagnostics[0].message.contains("bad_func"));
    }

    #[test]
    fn test_sc2120_uncalled_function_not_reported() {
        let code = "bad_func() { echo \"world $1\"; }\n";
        assert_eq!(check(code).diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2120_called_without_and_with_args() {
        let code = r#"
my_func() { echo "$1"; }
my_func
my_func "arg"
"#;
        assert_eq!(check(code).diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2120_function_call_with_pipe() {
        let code = r#"
my_func() { echo "$1"; }
my_func | grep test
"#;
        assert_eq!(check(code).diagnostics.len(), 1);
    }

    #[test]
    fn test_sc2120_single_line_body_not_missed_or_leaked() {
        // The body closes on its own line; the later `$1` is outside it.
        let code = "f() { echo hi; }\necho \"$1\"\nf\n";
        assert_eq!(check(code).diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2120_multiline_single_quote_stays_silent() {
        // An awk program in single quotes spans lines; the scan does not track that, so it is silent.
        let code = "f() { echo \"$1\"; }\nawk '\n{ print }\n'\nf\n";
        assert_eq!(check(code).diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2120_redirection_is_not_an_argument() {
        let code = "f() { echo \"$1\"; }\nf >/dev/null 2>&1\n";
        assert_eq!(check(code).diagnostics.len(), 1);
    }

    #[test]
    fn test_sc2120_unclassified_use_silences() {
        // `trap f EXIT` uses the name as an argument of another command.
        let code = "f() { echo \"$1\"; }\nf\ntrap f EXIT\n";
        assert_eq!(check(code).diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2120_single_quoted_reference_not_counted() {
        let code = "f() { echo '$1'; }\nf\n";
        assert_eq!(check(code).diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2120_comment_is_not_code() {
        let code = "f() { echo \"$1\"; }\n# f\n";
        assert_eq!(check(code).diagnostics.len(), 0);
    }
}
