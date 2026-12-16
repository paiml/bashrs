//! SC2034: Variable assigned but never used
//!
//! # Examples
//!
//! Bad:
//! ```bash
//! unused_var="value"
//! echo "Hello"
//! ```
//!
//! Good:
//! ```bash
//! used_var="value"
//! echo "$used_var"
//! ```
//!
//! # Rationale
//!
//! Variables that are assigned but never used may indicate:
//! - Dead code
//! - Typos in variable names
//! - Forgotten cleanup
//!
//! # Auto-fix
//!
//! Warning only - may be intentional (exported vars, etc.)

use crate::linter::{Diagnostic, LintResult, Severity, Span};
use regex::Regex;
use std::collections::{HashMap, HashSet};

/// Check for variables assigned but never used
static ASSIGN_PATTERN: std::sync::LazyLock<Regex> =
    std::sync::LazyLock::new(|| Regex::new(r"^([A-Za-z_][A-Za-z0-9_]*)=").unwrap());
static USE_PATTERN: std::sync::LazyLock<Regex> =
    std::sync::LazyLock::new(|| Regex::new(r"\$\{?([A-Za-z_][A-Za-z0-9_]*)\}?").unwrap());
/// `${arr[idx]}`: a bare name inside an array subscript of an expansion is read
/// as an arithmetic variable, so it is a use (shellcheck parity).
static SUBSCRIPT_USE_PATTERN: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
    Regex::new(r"\$\{[A-Za-z_][A-Za-z0-9_]*\[([A-Za-z_][A-Za-z0-9_]*)\]").unwrap()
});
/// A whole `${…}` body the model covers: `#?NAME` or `#?NAME[CONTENT]`, with
/// CONTENT of letters, digits, `_`, `@`, `*` and the closing `]` last.
static BRACED_BODY_PATTERN: std::sync::LazyLock<Regex> =
    std::sync::LazyLock::new(|| Regex::new(r"^#?[A-Za-z0-9_]+(\[[A-Za-z0-9_@*]*\])?$").unwrap());

/// Incremental tokeniser state for `split_commands`.
#[derive(Default)]
struct Lexer {
    cmds: Vec<Vec<String>>,
    words: Vec<String>,
    cur: String,
    in_word: bool,
    /// The next word is a redirection target and is dropped.
    skip_next: bool,
}

impl Lexer {
    fn flush_word(&mut self) {
        if self.in_word {
            let w = std::mem::take(&mut self.cur);
            if !std::mem::take(&mut self.skip_next) {
                self.words.push(w);
            }
            self.in_word = false;
        }
    }

    fn end_command(&mut self) {
        self.flush_word();
        self.skip_next = false;
        if !self.words.is_empty() {
            self.cmds.push(std::mem::take(&mut self.words));
        }
    }

    fn push_char(&mut self, c: char) {
        self.cur.push(c);
        self.in_word = true;
    }

    /// Unquoted `<` / `>`: drop an fd prefix (`2>`) and the target word.
    fn redirect(&mut self) {
        if self.in_word && self.cur.chars().all(|c| c.is_ascii_digit()) {
            self.cur.clear();
            self.in_word = false;
        }
        self.flush_word();
        self.skip_next = true;
    }

    /// `&` / `|` / `;`: a separator, except as part of a redirection (`>&2`, `>|f`).
    fn separator(&mut self, c: char) {
        if self.skip_next && !self.in_word && (c == '&' || c == '|') {
            return;
        }
        self.end_command();
    }
}

/// Consume a quoted span (opening quote already read) into the current word.
fn lex_quoted(q: char, chars: &mut std::str::Chars<'_>, lx: &mut Lexer) {
    lx.in_word = true;
    while let Some(c) = chars.next() {
        if c == q {
            return;
        }
        if c == '\\' && q == '"' {
            if let Some(n) = chars.next() {
                lx.cur.push(n);
            }
        } else {
            lx.cur.push(c);
        }
    }
}

/// Copy a `$(...)` span (after the `$`) verbatim into the current word,
/// honouring nesting and quotes, so inner words stay inside one word.
fn lex_subst(chars: &mut std::str::Chars<'_>, lx: &mut Lexer) {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    while let Some(c) = chars.next() {
        lx.cur.push(c);
        match (quote, c) {
            (_, '\\') if quote != Some('\'') => lx.cur.extend(chars.next()),
            (Some(q), _) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(c),
            (None, '(') => depth += 1,
            (None, ')') => {
                depth -= 1;
                if depth == 0 {
                    return;
                }
            }
            _ => {}
        }
    }
}

/// Copy a backtick span (opening backtick already read) into the current word.
fn lex_backtick(chars: &mut std::str::Chars<'_>, lx: &mut Lexer) {
    lx.push_char('`');
    while let Some(c) = chars.next() {
        lx.cur.push(c);
        if c == '\\' {
            lx.cur.extend(chars.next());
        } else if c == '`' {
            return;
        }
    }
}

/// Split a line into simple commands, each a list of words with quotes
/// removed. Stops at an unquoted `#` comment; splits at unquoted `;`, `&`, `|`;
/// keeps `$(...)` and backtick spans inside one word; drops redirections.
fn split_commands(line: &str) -> Vec<Vec<String>> {
    let mut lx = Lexer::default();
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\'' | '"' => lex_quoted(c, &mut chars, &mut lx),
            '\\' => {
                if let Some(n) = chars.next() {
                    lx.push_char(n);
                }
            }
            '$' if chars.clone().next() == Some('(') => {
                lx.push_char('$');
                lex_subst(&mut chars, &mut lx);
            }
            '`' => lex_backtick(&mut chars, &mut lx),
            '#' if !lx.in_word => break,
            '<' | '>' => lx.redirect(),
            ';' | '&' | '|' => lx.separator(c),
            c if c.is_whitespace() => lx.flush_word(),
            _ => lx.push_char(c),
        }
    }
    lx.end_command();
    lx.cmds
}

/// True if a leading option word (before `--` or the first operand) has `flag`.
fn has_flag(args: &[String], flag: char) -> bool {
    args.iter()
        .take_while(|w| w.starts_with('-') && w.as_str() != "--")
        .any(|w| !w.starts_with("--") && w.contains(flag))
}

/// Index of the command word: skips `then`/`do`/`{`/`(`/`!` and `VAR=val` prefixes.
fn command_start(cmd: &[String]) -> usize {
    cmd.iter()
        .position(|w| {
            let w = w.trim_start_matches('(');
            !(w.is_empty()
                || matches!(
                    w,
                    "then" | "do" | "else" | "elif" | "if" | "while" | "{" | "!"
                )
                || ASSIGN_PATTERN.is_match(w))
        })
        .unwrap_or(cmd.len())
}

/// Does this command export variables (not functions, not `-n`)?
fn exports_vars(name: &str, args: &[String]) -> bool {
    match name {
        "export" => !has_flag(args, 'n') && !has_flag(args, 'f'),
        "declare" | "typeset" => has_flag(args, 'x') && !has_flag(args, 'f'),
        _ => false,
    }
}

/// Variable name of an operand (`x`, `x=1`, `x+=1`, `x)`).
fn operand_name(word: &str) -> &str {
    let name = word.split('=').next().unwrap_or("");
    name.trim_end_matches(')').trim_end_matches('+')
}

/// Names passed to `export` (or `declare -x` / `typeset -x`) count as used
/// (shellcheck parity). `readonly`, `export -n` and `export -f` do not export a variable.
fn mark_exported(line: &str, used: &mut HashSet<String>) {
    for cmd in split_commands(line) {
        let start = command_start(&cmd);
        let Some(first) = cmd.get(start) else {
            continue;
        };
        let args = &cmd[start + 1..];
        if !exports_vars(first.trim_start_matches('('), args) {
            continue;
        }
        for word in args.iter().filter(|w| !w.starts_with('-')) {
            let name = operand_name(word);
            if !name.is_empty() {
                used.insert(name.to_string());
            }
        }
    }
}

/// The source with every byte bash would not expand replaced by a space
/// (newlines kept, so line numbers still align), cut at the first construct the
/// model does not cover. Text after the cut is dropped, so no read after it counts.
fn live_text(source: &str) -> String {
    Model::new(source).run()
}

/// Fail-closed model of the text bash expands. Scanning stops at the first
/// construct it is not sure of (see `step`).
struct Model<'a> {
    chars: std::str::Chars<'a>,
    out: String,
    /// The last source char consumed; a `#` is a comment only after a blank or operator.
    prev: char,
    /// The open quote, `'` or `"`, if any.
    quote: Option<char>,
    /// Length of `out` when the open quote began; cut here if it never closes.
    open_at: usize,
    /// Inside a `#` comment, which runs to the newline.
    comment: bool,
}

impl<'a> Model<'a> {
    fn new(source: &'a str) -> Self {
        Self {
            chars: source.chars(),
            out: String::with_capacity(source.len()),
            prev: '\n',
            quote: None,
            open_at: 0,
            comment: false,
        }
    }

    fn run(mut self) -> String {
        while let Some(c) = self.chars.next() {
            if !self.step(c) {
                return self.out;
            }
        }
        // An unterminated quote: its text is not modelled, so cut at its opening quote.
        if self.quote.is_some() {
            self.out.truncate(self.open_at);
        }
        self.out
    }

    /// Consume one source char. Returns false at the first construct outside the model.
    fn step(&mut self, c: char) -> bool {
        if self.comment {
            // Comment text is never expanded and no rule applies inside it.
            self.comment = c != '\n';
            self.emit(c, false);
            return true;
        }
        match self.quote {
            Some('\'') => self.single(c),
            Some(_) => self.double(c),
            None => self.unquoted(c),
        }
    }

    fn emit(&mut self, c: char, live: bool) {
        self.out.push(if live || c == '\n' { c } else { ' ' });
        self.prev = c;
    }

    /// Single-quoted text is never expanded; only the closing quote matters.
    fn single(&mut self, c: char) -> bool {
        if c == '\'' {
            self.quote = None;
        }
        self.emit(c, false);
        true
    }

    /// Inside `"..."`: `"` closes, `$` must start a modelled expansion, `\` and backtick stop.
    fn double(&mut self, c: char) -> bool {
        match c {
            '"' => {
                self.quote = None;
                self.emit(c, false);
                true
            }
            '$' => self.dollar(),
            '\\' | '`' => false,
            _ => {
                self.emit(c, true);
                true
            }
        }
    }

    /// Unquoted text: a quote opens, `$` must start a modelled expansion, a
    /// `#` comment needs a word start, and `\`, backtick, `<`, `>` and any
    /// other `#` stop. Every other char is live.
    fn unquoted(&mut self, c: char) -> bool {
        match c {
            '\'' | '"' => {
                self.open_at = self.out.len();
                self.quote = Some(c);
                self.emit(c, false);
                true
            }
            '$' => self.dollar(),
            '#' if self.comment_can_start() => {
                self.comment = true;
                self.emit(c, false);
                true
            }
            '(' if self.prev == '=' && !self.plain_array_literal() => false,
            '#' | '\\' | '`' | '<' | '>' => false,
            _ => {
                self.emit(c, true);
                true
            }
        }
    }

    /// An unquoted `=(` (the `(` is already consumed) stops the scan unless
    /// the literal closes on the same line and holds only letters, digits, `_`,
    /// space and tab. A compound array assignment that does not close that way
    /// may run on, so nothing after it is counted.
    fn plain_array_literal(&self) -> bool {
        let rest = self.chars.as_str();
        let Some(end) = rest.find(')') else {
            return false;
        };
        rest[..end]
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | ' ' | '\t'))
    }

    /// A `#` starts a comment only at a word start: line start, or after a blank, `;`, `&`, `|`, `(`.
    fn comment_can_start(&self) -> bool {
        matches!(self.prev, '\n' | ' ' | '\t' | ';' | '&' | '|' | '(')
    }

    /// `$` (already consumed) must begin `$NAME` or `${...}`; `$$`, `$(`, `$'`, `$"`, `$?` stop.
    fn dollar(&mut self) -> bool {
        let rest = self.chars.as_str();
        match rest.chars().next() {
            Some(n) if n == '_' || n.is_ascii_alphabetic() => {
                self.emit('$', true);
                true
            }
            Some('{') => self.braced(rest),
            _ => false,
        }
    }

    /// `${body}` (with `rest` starting at `{`) is modelled only when the whole
    /// body matches `BRACED_BODY_PATTERN`, checked before anything is emitted.
    fn braced(&mut self, rest: &'a str) -> bool {
        let Some(end) = rest.find('}') else {
            return false;
        };
        if !BRACED_BODY_PATTERN.is_match(&rest[1..end]) {
            return false;
        }
        self.emit('$', true);
        for ch in rest[..=end].chars() {
            self.chars.next();
            self.emit(ch, true);
        }
        true
    }
}

/// Subscript reads count only where the expansion is live (see `live_text`).
fn mark_subscript_reads(source: &str, used: &mut HashSet<String>) {
    let live = live_text(source);
    for cap in SUBSCRIPT_USE_PATTERN.captures_iter(&live) {
        used.insert(cap.get(1).unwrap().as_str().to_string());
    }
}

pub fn check(source: &str) -> LintResult {
    let mut result = LintResult::new();

    // Collect assigned variables
    let assign_pattern = &*ASSIGN_PATTERN;
    // Collect used variables
    let use_pattern = &*USE_PATTERN;

    let mut assigned: HashMap<String, usize> = HashMap::new();
    let mut used: HashSet<String> = HashSet::new();

    // First pass: collect assignments and uses
    for (line_num, line) in source.lines().enumerate() {
        let line_num = line_num + 1;

        if line.trim_start().starts_with('#') {
            continue;
        }

        // Find assignments
        for cap in assign_pattern.captures_iter(line) {
            let var_name = cap.get(1).unwrap().as_str().to_string();
            assigned.insert(var_name, line_num);
        }

        mark_exported(line, &mut used);

        // Find uses
        for cap in use_pattern.captures_iter(line) {
            let var_name = cap.get(1).unwrap().as_str().to_string();
            used.insert(var_name);
        }
    }

    mark_subscript_reads(source, &mut used);

    // Second pass: find unused variables
    for (var_name, line_num) in &assigned {
        if !used.contains(var_name) {
            // Skip common patterns that are intentionally unused
            if var_name.starts_with('_') || var_name.to_uppercase() == *var_name {
                continue; // Skip _ prefixed and ALL_CAPS (often exported)
            }

            let diagnostic = Diagnostic::new(
                "SC2034",
                Severity::Info,
                format!("Variable '{}' is assigned but never used", var_name),
                Span::new(*line_num, 1, *line_num, var_name.len() + 1),
            );

            result.add(diagnostic);
        }
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sc2034_basic_detection() {
        let script = r#"
unused_var="value"
echo "Hello"
"#;
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 1);
        assert_eq!(result.diagnostics[0].code, "SC2034");
    }

    #[test]
    fn test_sc2034_variable_used() {
        let script = r#"
used_var="value"
echo "$used_var"
"#;
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2034_multiple_unused() {
        let script = r#"
unused1="value1"
unused2="value2"
echo "Hello"
"#;
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 2);
    }

    #[test]
    fn test_sc2034_skip_underscore_prefix() {
        let script = r#"
_private="value"
echo "Hello"
"#;
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 0); // _ prefix skipped
    }

    #[test]
    fn test_sc2034_skip_all_caps() {
        let script = r#"
EXPORTED_VAR="value"
echo "Hello"
"#;
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 0); // ALL_CAPS skipped
    }

    #[test]
    fn test_sc2034_braced_usage() {
        let script = r#"
used_var="value"
echo "${used_var}"
"#;
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2034_used_in_condition() {
        let script = r#"
check_var="test"
if [ "$check_var" = "test" ]; then
    echo "yes"
fi
"#;
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2034_mixed_used_and_unused() {
        let script = r#"
used="value1"
unused="value2"
echo "$used"
"#;
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 1);
    }

    #[test]
    fn test_sc2034_used_in_assignment() {
        let script = r#"
var1="value"
var2="$var1"
echo "$var2"
"#;
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2034_no_false_positive_in_comment() {
        let script = r#"
# unused_var="value"
echo "Hello"
"#;
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 0);
    }

    /// Regression (shellcheck 0.8.0 reports nothing here): a bare name used as an
    /// array subscript inside `${…}` is read, so `idx` is not unused.
    #[test]
    fn test_sc2034_subscript_index_is_used() {
        let script = "items=(one two)\nidx=1\necho \"${items[idx]}\"\n";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 0);
    }

    /// Parity control: shellcheck reports SC2034 for `idx` here; the subscript
    /// fix must not hide it because the subscript reads a literal, not `idx`.
    #[test]
    fn test_sc2034_subscript_literal_still_reports_unused() {
        let script = "items=(one two)\nidx=1\necho \"${items[0]}\"\n";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 1);
        assert!(result.diagnostics[0].message.contains("'idx'"));
    }

    /// Parity control: shellcheck reports SC2034 for `mode` here.
    #[test]
    fn test_sc2034_plain_unused_still_reports() {
        let script = "mode=fast\necho \"running\"\n";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 1);
        assert!(result.diagnostics[0].message.contains("'mode'"));
    }

    /// Parity control: shellcheck reports SC2034 for `j` (the subscript names
    /// `k`, which is never assigned, so it is not a use of `j`).
    #[test]
    fn test_sc2034_other_subscript_name_does_not_mark_used() {
        let script = "j=1\necho \"${items[k]}\"\n";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 1);
        assert!(result.diagnostics[0].message.contains("'j'"));
    }

    /// Parity control: the subscript read clears `idx` but `unused` still reports.
    #[test]
    fn test_sc2034_subscript_use_does_not_hide_other_unused() {
        let script = "idx=1\nunused=2\necho \"${items[idx]}\"\n";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 1);
        assert!(result.diagnostics[0].message.contains("'unused'"));
    }

    /// Regression (review of #1133): a subscript name inside text that bash does
    /// not expand (single quotes, heredoc, escapes, comments, ANSI-C quotes) is not
    /// a use, so `idx` still reports, as shellcheck and main do.
    #[test]
    fn test_sc2034_unexpanded_subscript_text_still_reports() {
        let scripts = [
            "#!/bin/bash\nitems=(a b)\nidx=1\necho '${items[idx]}'\n",
            "#!/bin/bash\nitems=(a b)\nidx=1\necho ok # ${items[idx]}\n",
            "#!/bin/bash\nitems=(a b)\nidx=1\ncat <<'EOF'\n${items[idx]}\nEOF\n",
            "#!/bin/bash\nitems=(a b)\nidx=1\necho \\${items[idx]}\n",
            "#!/bin/bash\nitems=(a b)\nidx=1\necho \"\\${items[idx]}\"\n",
            "#!/bin/bash\nitems=(a b)\nidx=1\necho '\n${items[idx]}\n'\n",
            "#!/bin/bash\nitems=(a b)\nidx=1\necho $'a\\'${items[idx]}'\n",
        ];
        for script in scripts {
            let names = unused_names(script);
            assert!(
                names.iter().any(|m| m.contains("'idx'")),
                "script:\n{script}\nreported: {names:?}"
            );
        }
    }

    /// Live expansions still count: unquoted and double-quoted subscripts.
    #[test]
    fn test_sc2034_live_subscript_still_counts() {
        assert!(unused_names("items=(a b)\nidx=1\necho ${items[idx]}\n").is_empty());
        assert!(unused_names("items=(a b)\nidx=1\necho \"${items[idx]}\"\n").is_empty());
    }

    /// Regression (review of #1133, head cdb59b0): 14 scripts where bash does
    /// not expand `${items[idx]}`, or where the scanner cannot model the text
    /// before it. Shellcheck and main report `idx` unused in each.
    #[test]
    fn test_sc2034_fail_closed_scripts_still_report() {
        let scripts = [
            r##"#!/bin/bash
items=(a b)
idx=1
echo "$(echo '${items[idx]}')"
"##,
            r##"#!/bin/bash
items=(a b)
idx=1
echo "$(echo 'a"b')"
echo '${items[idx]}'
"##,
            r##"#!/bin/bash
items=(a b)
idx=1
echo "$(echo hi # ${items[idx]}
)"
"##,
            r##"#!/bin/bash
items=(a b)
idx=1
(echo a)# ${items[idx]}
"##,
            r##"#!/bin/bash
items=(a b)
idx=1
echo $${items[idx]}
"##,
            r##"#!/bin/bash
items=(a b)
idx=1
echo "$${items[idx]}"
"##,
            r##"#!/bin/bash
items=(a b)
idx=1
echo foo \
# ${items[idx]}
"##,
            r##"#!/bin/bash
items=(a b)
idx=1
echo "$(echo "it's")"
echo '${items[idx]}'
"##,
            r##"#!/bin/bash
items=(a b)
idx=1
echo "$(echo "x" '${items[idx]}')"
"##,
            r##"#!/bin/bash
items=(a b)
idx=1
x="$(printf '%s' '${items[idx]}')"
echo "$x"
"##,
            r##"#!/bin/bash
items=(a b)
idx=1
case a in a)# ${items[idx]}
echo ok;; esac
"##,
            r##"#!/bin/bash
items=(a b)
idx=1
echo "$(echo "a b's")"
echo ok '${items[idx]}'
"##,
            r##"#!/bin/bash
items=(a b)
idx=1
echo "${x:-"it's"}"
echo '${items[idx]}'
"##,
            r##"#!/bin/bash
items=(a b)
idx=1
echo "${x:-$(echo '${items[idx]}')}"
"##,
        ];
        for script in scripts {
            let names = unused_names(script);
            assert!(
                names.iter().any(|m| m.contains("'idx'")),
                "script:\n{script}\nreported: {names:?}"
            );
        }
    }

    /// Positive control: a live use with a shebang line counts (no stop yet).
    #[test]
    fn test_sc2034_shebang_live_use_counts() {
        assert!(
            unused_names("#!/bin/bash\nitems=(a b)\nidx=1\necho \"${items[idx]}\"\n").is_empty()
        );
    }

    /// A live use before the first unmodelled construct still counts.
    #[test]
    fn test_sc2034_use_before_stop_counts() {
        assert!(unused_names(
            "#!/bin/bash\nitems=(a b)\nidx=1\necho \"${items[idx]}\"\necho \"$(date)\"\n"
        )
        .is_empty());
    }

    /// A live use after the first unmodelled construct is not counted: main's
    /// behaviour, so `idx` reports.
    #[test]
    fn test_sc2034_use_after_stop_does_not_count() {
        let names = unused_names(
            "#!/bin/bash\nitems=(a b)\nidx=1\necho \"$(date)\"\necho \"${items[idx]}\"\n",
        );
        assert!(names.iter().any(|m| m.contains("'idx'")), "{names:?}");
    }

    #[test]
    fn test_sc2034_exported_variable_is_used() {
        let script = "x=1\nexport x";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2034_export_does_not_hide_other_unused() {
        let script = "x=1\ny=2\nexport x";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 1);
        assert!(result.diagnostics[0].message.contains("'y'"));
    }

    fn unused_names(script: &str) -> Vec<String> {
        let mut v: Vec<String> = check(script)
            .diagnostics
            .iter()
            .map(|d| d.message.clone())
            .collect();
        v.sort();
        v
    }

    #[test]
    fn test_sc2034_export_quoted_value_does_not_leak() {
        let r = unused_names("y=2\nexport x=\"hello y world\"\n");
        assert!(r.iter().any(|m| m.contains("'y'")), "{r:?}");
    }

    #[test]
    fn test_sc2034_export_inline_comment_does_not_leak() {
        let r = unused_names("y=2\nexport x=1 # y\n");
        assert!(r.iter().any(|m| m.contains("'y'")), "{r:?}");
    }

    #[test]
    fn test_sc2034_export_chained_command_does_not_leak() {
        let r = unused_names("y=2\nexport x; y\n");
        assert!(r.iter().any(|m| m.contains("'y'")), "{r:?}");
        let r = unused_names("x=1\ny=2\nexport x && true\n");
        assert!(r.iter().any(|m| m.contains("'y'")), "{r:?}");
        assert!(!r.iter().any(|m| m.contains("'x'")), "{r:?}");
    }

    #[test]
    fn test_sc2034_readonly_is_not_export() {
        let r = unused_names("x=1\nreadonly x\n");
        assert!(r.iter().any(|m| m.contains("'x'")), "{r:?}");
    }

    #[test]
    fn test_sc2034_export_n_is_not_export() {
        let r = unused_names("x=1\nexport -n x\n");
        assert!(r.iter().any(|m| m.contains("'x'")), "{r:?}");
    }

    #[test]
    fn test_sc2034_export_still_exempts() {
        assert!(unused_names("x=1\nexport x\n").is_empty());
        assert!(unused_names("x=1\nexport -p x\n").is_empty());
    }

    fn flags(src: &str, name: &str) -> bool {
        unused_names(src)
            .iter()
            .any(|m| m.contains(&format!("'{name}'")))
    }

    #[test]
    fn test_sc2034_export_f_is_not_variable_export() {
        assert!(flags("x=1\nexport -f x\n", "x"));
        assert!(flags("x=1\ndeclare -xf x\n", "x"));
    }

    #[test]
    fn test_sc2034_export_redirection_does_not_leak() {
        assert!(flags("out=1\nexport -p > out\n", "out"));
        assert!(flags("out=1\nexport -p >out\n", "out"));
        assert!(flags("out=1\nexport -p 2>&1 >> out\n", "out"));
        assert!(!flags("x=1\nexport x > /dev/null\n", "x"));
    }

    #[test]
    fn test_sc2034_export_command_substitution_does_not_leak() {
        assert!(flags("y=2\nexport x=$(echo y z)\n", "y"));
        assert!(flags("y=2\nexport x=`echo y z`\n", "y"));
        assert!(flags("y=2\nexport x=$(echo $(echo 'a ) b') y)\n", "y"));
        assert!(flags("y=2\nexport x=$(echo y; true) \n", "y"));
    }

    #[test]
    fn test_sc2034_inner_command_flags_do_not_toggle_export() {
        assert!(!flags("x=1\nexport x=$(echo -n hi)\n", "x"));
        assert!(flags("x=1\nfoo=2\ndeclare x=$(grep -x foo bar)\n", "x"));
        assert!(flags("x=1\ndeclare x\n", "x"));
        assert!(!flags("name=1\nexport name\n", "name"));
    }

    #[test]
    fn test_sc2034_export_after_keyword_prefix_or_append() {
        assert!(!flags("x=1\nif true; then export x; fi\n", "x"));
        assert!(!flags("x=1\n{ export x; }\n", "x"));
        assert!(!flags("x=1\n(export x)\n", "x"));
        assert!(!flags("x=1\nFOO=bar export x\n", "x"));
        assert!(!flags("x=1\nexport x+=2\n", "x"));
        assert!(!flags("x=1\nexport x=2\n", "x"));
    }

    #[test]
    fn test_sc2034_export_cmd_subst_does_not_leak() {
        let r = unused_names("env=prod\nexport API_URL=$(build_url env us-east)\n");
        assert!(r.iter().any(|m| m.contains("'env'")), "{r:?}");
        let r = unused_names("y=2\nexport x=`cmd y z`\n");
        assert!(r.iter().any(|m| m.contains("'y'")), "{r:?}");
        let r = unused_names("y=2\nexport x=$(a $(b y) z)\n");
        assert!(r.iter().any(|m| m.contains("'y'")), "{r:?}");
    }

    #[test]
    fn test_sc2034_export_redirect_does_not_leak() {
        let r = unused_names("out=1\nexport -p > out\n");
        assert!(r.iter().any(|m| m.contains("'out'")), "{r:?}");
        let r = unused_names("out=1\nexport -p 2>out\n");
        assert!(r.iter().any(|m| m.contains("'out'")), "{r:?}");
        let r = unused_names("out=1\nexport -p >&out\n");
        assert!(r.iter().any(|m| m.contains("'out'")), "{r:?}");
        assert!(unused_names("x=1\nexport x > /dev/null\n").is_empty());
    }

    #[test]
    fn test_sc2034_export_compound_prefixed_append() {
        assert!(unused_names("x=1\nif true; then export x; fi\n").is_empty());
        assert!(unused_names("x=1\n{ export x; }\n").is_empty());
        assert!(unused_names("x=1\n(export x)\n").is_empty());
        assert!(unused_names("x=1\nFOO=bar export x\n").is_empty());
        assert!(unused_names("x=1\nexport x+=2\n").is_empty());
        assert!(unused_names("x=1\nexport x=2\n").is_empty());
    }

    #[test]
    fn test_sc2034_export_f_does_not_mark_variable() {
        let r = unused_names("x=1\nexport -f x\n");
        assert!(r.iter().any(|m| m.contains("'x'")), "{r:?}");
    }

    #[test]
    fn test_sc2034_flags_only_from_option_args() {
        assert!(unused_names("x=1\nexport x=$(echo -n hi)\n").is_empty());
        let r = unused_names("x=1\nfoo=2\ndeclare x=$(grep -x foo bar)\n");
        assert_eq!(r.len(), 2, "{r:?}");
        assert!(unused_names("name=1\nexport name\n").is_empty());
        let r = unused_names("x=1\nexport -- -n x\n");
        assert!(r.is_empty(), "{r:?}");
        let r = unused_names("x=1\nexport --nope x\n");
        assert!(r.is_empty(), "{r:?}");
    }

    #[test]
    fn test_sc2034_declare_typeset_x() {
        assert!(unused_names("x=1\ndeclare -x x\n").is_empty());
        assert!(unused_names("x=1\ntypeset -x x\n").is_empty());
        let r = unused_names("x=1\ndeclare x\n");
        assert!(r.iter().any(|m| m.contains("'x'")), "{r:?}");
        let r = unused_names("x=1\ntypeset x\n");
        assert!(r.iter().any(|m| m.contains("'x'")), "{r:?}");
    }

    #[test]
    fn test_sc2034_lexer_quotes_escapes_pipe() {
        let r = unused_names("y=2\nexport x='a; y'\n");
        assert!(r.iter().any(|m| m.contains("'y'")), "{r:?}");
        let r = unused_names("y=2\nexport x=\"a \\\" y\"\n");
        assert!(r.iter().any(|m| m.contains("'y'")), "{r:?}");
        let r = unused_names("y=2\nexport x=a\\ y\n");
        assert!(r.iter().any(|m| m.contains("'y'")), "{r:?}");
        let r = unused_names("y=2\nexport x | y\n");
        assert!(r.iter().any(|m| m.contains("'y'")), "{r:?}");
        let r = unused_names("x=1\ny=2\nexport x=a#b y\n");
        assert!(!r.iter().any(|m| m.contains("'x'")), "{r:?}");
    }

    /// Regression (review of #1133 at d43a8de): a braced body that is not
    /// `#?NAME` or `#?NAME[CONTENT]` with a closing `]` is not a use, so `idx`
    /// still reports in each of these ten scripts.
    #[test]
    fn test_sc2034_malformed_subscript_braces_still_report() {
        let scripts = [
            "#!/bin/bash\r\nitems=(a b)\r\nidx=1\r\necho \"${items[idx}\"\r\n",
            "#!/bin/bash\nidx=1\necho \"${items[idx}\"\n",
            "#!/bin/bash\nitems=(a b)\nidx=1\necho ${items[idx}\n",
            "#!/bin/bash\nitems=(a b)\nidx=1\necho \"${items[idx}\"\n",
            "#!/bin/bash\nitems=(a b)\nidx=1\necho \"${items[idx[}\"\n",
            "#!/bin/bash\nitems=(a b)\nidx=1\necho \"${items[idx@}\"\n",
            "#!/bin/bash\nitems=(a b)\nidx=1\necho \"${items[idx*}\"\n",
            "#!/bin/bash\nidx=1\nx=([1 #']=a\necho ${items[idx]}\n']=b)\necho \"$x\"\n",
            "#!/bin/bash\nidx=1\necho 'a\nb' \"${items[idx}\" 'c'\n",
            "#!/bin/bash\nf() {\nidx=1\necho \"value: ${items[idx}\"\n}\nf\n",
        ];
        for script in scripts {
            let names = unused_names(script);
            assert!(
                names.iter().any(|m| m.contains("'idx'")),
                "script:\n{script}\nreported: {names:?}"
            );
        }
    }

    /// Control for the `=(` stop: a closed plain array literal does not end the
    /// scan, so the later closed subscript still counts (the literal reading of
    /// "stop at every `=(`" would fail this and the issue #635 regressions).
    #[test]
    fn test_sc2034_closed_array_literal_still_counts() {
        assert!(unused_names("items=(a b)\nidx=1\necho \"${items[idx]}\"\n").is_empty());
    }

    /// Control: a closed `${items[idx]}` still counts as a use.
    #[test]
    fn test_sc2034_closed_subscript_still_counts() {
        assert!(unused_names("#!/bin/bash\nidx=1\necho \"${items[idx]}\"\n").is_empty());
    }
}
