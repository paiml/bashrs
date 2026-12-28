// SC2135: Unexpected 'then' after condition
//
// The 'then' keyword should appear after an 'if' condition, not in other contexts.
// This usually indicates a syntax error or misplaced keyword.
//
// Examples:
// Bad:
//   if [ -f file ] then echo "exists"; fi     // Missing semicolon before then
//   while true then echo "loop"; done         // 'then' with while (should be 'do')
//
// Good:
//   if [ -f file ]; then echo "exists"; fi    // Semicolon before then
//   if [ -f file ]                             // Or on separate line
//   then echo "exists"; fi
//   while true; do echo "loop"; done          // 'do' for while loops
//
// Impact: Syntax error, script will fail
//
// Detection is the regex scan that has always been here. The only change is a
// conservative suppression. A `while`/`for` finding is dropped only when BOTH
// hold: (a) the whole line parses as one simple one-line loop whose every
// `then` belongs to an `if` inside the loop body (see `parses`; a quoted
// string is one word and a comment is skipped), and (b) the lines before it
// leave nothing open (see `Before`). Otherwise the loop line is reported as before.
// `scan::balanced` does the same for lines with a pipe, a redirect or `$x`.

#[path = "sc2135_before.rs"]
mod before;
#[path = "sc2135_scan.rs"]
mod scan;

use crate::bash_parser::shell_parse::{is_script, syntax_error};
use crate::linter::quoting::{heredoc_body_lines, QuotedRegions};
use crate::linter::shell_words::mask_text;
use crate::linter::{Diagnostic, LintResult, Severity, Span};
use regex::Regex;

static MISSING_SEMICOLON_THEN: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
    // Match: ] then (missing semicolon)
    Regex::new(r"\]\s+then\b").unwrap()
});

static WHILE_THEN: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
    // Match: while ... then (should be do)
    Regex::new(r"\bwhile\b[^\n]*\bthen\b").unwrap()
});

static FOR_THEN: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
    // Match: for ... then (should be do)
    Regex::new(r"\bfor\b[^\n]*\bthen\b").unwrap()
});

/// One lexical token of a line the recognizer accepts.
#[derive(Clone, Copy)]
enum Tok<'a> {
    /// A plain word from the conservative character set, or a quoted string
    /// (which reads as `QUOTED`).
    Word(&'a str),
    /// The `;` command separator.
    Semi,
}

/// The word a quoted string reads as. Its text is never a keyword or a name.
const QUOTED: &str = "\"";

/// Nesting cap for `loop`, `if` and their lists. Deeper lines are reported.
const MAX_DEPTH: usize = 16;

/// Words the recognizer refuses wherever they appear as plain words. The
/// keywords the grammar uses (`while`, `do`, `then`, ...) are matched by their
/// own productions before `words` runs, so a `then` is accepted only where
/// `clause` expects it.
const RESERVED: &[&str] = &[
    "if", "then", "elif", "else", "fi", "do", "done", "case", "esac", "while", "until", "for",
    "select", "in", "function", "time", "coproc", "and", "!", "{", "}", "[[", "]]",
];

/// Plain word bytes. Brackets are listed only so that a standalone `[` or `]`
/// (the `test` command) can be read; see `tokens`.
fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric()
        || matches!(
            b,
            b'_' | b'-' | b'.' | b'/' | b':' | b'=' | b'+' | b',' | b'@' | b'%' | b'[' | b']'
        )
}

/// Splits a line into words, quoted strings and `;`, and skips a comment.
/// Returns `None` for any other byte: `$`, backticks, `&`, `|`, `\`, parens,
/// braces, redirects, globs, non-ASCII, a quote that `quoted` refuses, a `#`
/// inside a word, and a bracket glued to other text (`[[`, `a]`).
fn tokens(line: &str) -> Option<Vec<Tok<'_>>> {
    // Only ASCII space and tab are blanks. `str::trim` would also strip Unicode
    // White_Space (NBSP, U+3000, U+2028, VT, FF), which bash does not treat as
    // blank, so those bytes must reach `next_token` and refuse the line.
    let line = line.trim_matches(|c| c == ' ' || c == '\t');
    let mut out = Vec::new();
    let mut i = 0;
    while i < line.len() {
        let (tok, next) = next_token(line, i)?;
        out.extend(tok);
        i = next;
    }
    Some(out)
}

/// Reads the token that starts at byte `i` of `line`. Returns the token (`None`
/// for blanks) and the byte offset after it, or `None` for a byte no token
/// may start with.
fn next_token(line: &str, i: usize) -> Option<(Option<Tok<'_>>, usize)> {
    let bytes = line.as_bytes();
    match bytes[i] {
        b' ' | b'\t' => Some((None, i + 1)),
        b';' => Some((Some(Tok::Semi), i + 1)),
        // A `#` that starts a word opens a comment to the end of the line.
        b'#' if i == 0 || matches!(bytes[i - 1], b' ' | b'\t' | b';') => Some((None, bytes.len())),
        b'"' | b'\'' => Some((Some(Tok::Word(QUOTED)), quoted(line, i)?)),
        b if is_word_byte(b) => {
            let end = word_end(bytes, i);
            let word = &line[i..end];
            if has_bracket(word) && word != "[" && word != "]" {
                return None;
            }
            Some((Some(Tok::Word(word)), end))
        }
        _ => None,
    }
}

/// Reads the quoted string that opens at byte `i` of `line` and returns the
/// offset after its closing quote. The string is one word, so no keyword can
/// hide in it. Returns `None` for a string the recognizer does not model: one
/// that is unclosed, one glued to other text (only `name=` may stand before
/// it), or a double-quoted one holding `\`, a backtick, `$(`, `${` or `$[`.
/// Quotes inside those expansions nest, so the next `"` need not close it.
fn quoted(line: &str, i: usize) -> Option<usize> {
    let bytes = line.as_bytes();
    let quote = bytes[i];
    if i > 0 && !matches!(bytes[i - 1], b' ' | b'\t' | b';' | b'=') {
        return None;
    }
    let body = &line[i + 1..];
    let close = body.find(char::from(quote))?;
    let content = &body[..close];
    let expands = ["$(", "${", "$["].iter().any(|open| content.contains(open));
    if quote == b'"' && (expands || content.contains(['\\', '`'])) {
        return None;
    }
    let end = i + close + 2;
    match bytes.get(end).copied() {
        None | Some(b' ' | b'\t' | b';' | b'|' | b')') => Some(end),
        Some(_) => None,
    }
}

/// Offset just past the run of plain word bytes that starts at `start`.
fn word_end(bytes: &[u8], start: usize) -> usize {
    let mut end = start;
    while end < bytes.len() && is_word_byte(bytes[end]) {
        end += 1;
    }
    end
}

/// True when `word` contains a `[` or `]`.
fn has_bracket(word: &str) -> bool {
    word.bytes().any(|b| b == b'[' || b == b']')
}

/// True for a `for` loop variable: `[A-Za-z_][A-Za-z0-9_]*`.
fn is_name(w: &str) -> bool {
    let mut chars = w.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Recursive-descent recognizer for the grammar:
///
/// ```text
/// line  := loop ';'? END
/// loop  := ( 'while' cmd ';' | 'for' NAME 'in' WORD* ';' ) 'do' list 'done'
/// list  := ( item ';' )+
/// item  := cmd | loop | if
/// if    := 'if' cmd ';' 'then' list ( 'elif' cmd ';' 'then' list )* ( 'else' list )? 'fi'
/// cmd   := WORD+
/// ```
///
/// Each method consumes tokens and returns `false` on any other shape. A list
/// stops only at `done`, `fi`, `elif` or `else`, and the construct that owns
/// that keyword must consume it, so a closer can never act on an outer
/// construct. Every method returns `false` on any shape it does not accept.
struct Parser<'t, 'a> {
    toks: &'t [Tok<'a>],
    pos: usize,
}

impl<'t, 'a> Parser<'t, 'a> {
    fn peek_word(&self) -> Option<&'a str> {
        match self.toks.get(self.pos) {
            Some(Tok::Word(w)) => Some(*w),
            _ => None,
        }
    }

    fn eat_word(&mut self, kw: &str) -> bool {
        if self.peek_word() == Some(kw) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn eat_semi(&mut self) -> bool {
        if matches!(self.toks.get(self.pos), Some(Tok::Semi)) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    /// Consumes plain words up to the next token that is not a word. Refuses
    /// any reserved word and returns `false` when fewer than `min` words
    /// were read.
    fn words(&mut self, min: usize) -> bool {
        let start = self.pos;
        while let Some(w) = self.peek_word() {
            if RESERVED.contains(&w) {
                return false;
            }
            self.pos += 1;
        }
        self.pos - start >= min
    }

    fn name(&mut self) -> bool {
        match self.peek_word() {
            Some(w) if is_name(w) && !RESERVED.contains(&w) => {
                self.pos += 1;
                true
            }
            _ => false,
        }
    }

    /// `list := ( item ';' )+`, ended by `done`, `fi`, `elif`, `else` or the end.
    fn list(&mut self, depth: usize) -> bool {
        let mut items = 0;
        while self.pos < self.toks.len() {
            if matches!(self.peek_word(), Some("done" | "fi" | "elif" | "else")) {
                break;
            }
            if !self.item(depth) || !self.eat_semi() {
                return false;
            }
            items += 1;
        }
        items > 0
    }

    fn item(&mut self, depth: usize) -> bool {
        match self.peek_word() {
            Some("while" | "for") => self.loop_stmt(depth),
            Some("if") => self.if_stmt(depth),
            _ => self.words(1),
        }
    }

    /// `loop := ( 'while' cmd ';' | 'for' NAME 'in' WORD* ';' ) 'do' list 'done'`
    fn loop_stmt(&mut self, depth: usize) -> bool {
        if depth >= MAX_DEPTH {
            return false;
        }
        let kw = match self.peek_word() {
            Some(k @ ("while" | "for")) => k,
            _ => return false,
        };
        self.pos += 1;
        let head = if kw == "while" {
            self.words(1) && self.eat_semi()
        } else {
            self.name() && self.eat_word("in") && self.words(0) && self.eat_semi()
        };
        head && self.eat_word("do") && self.list(depth + 1) && self.eat_word("done")
    }

    /// `if := 'if' cmd ';' 'then' list ( 'elif' cmd ';' 'then' list )* ( 'else' list )? 'fi'`
    fn if_stmt(&mut self, depth: usize) -> bool {
        if depth >= MAX_DEPTH || !self.eat_word("if") {
            return false;
        }
        if !self.clause(depth) {
            return false;
        }
        while self.eat_word("elif") {
            if !self.clause(depth) {
                return false;
            }
        }
        if self.eat_word("else") && !self.list(depth + 1) {
            return false;
        }
        self.eat_word("fi")
    }

    /// `cmd ';' 'then' list`, the head and body of one `if` or `elif`.
    fn clause(&mut self, depth: usize) -> bool {
        self.words(1) && self.eat_semi() && self.eat_word("then") && self.list(depth + 1)
    }
}

/// True when the whole of `line` is one loop `kw` (`while` or `for`) as the
/// grammar on `Parser` describes, with no text after it but an optional `;`.
/// Every `then` in such a line belongs to an `if` inside the loop body.
fn parses(line: &str, kw: &str) -> bool {
    let Some(toks) = tokens(line) else {
        return false;
    };
    if !matches!(toks.first(), Some(Tok::Word(w)) if *w == kw) {
        return false;
    }
    let mut p = Parser {
        toks: toks.as_slice(),
        pos: 0,
    };
    if !p.loop_stmt(0) {
        return false;
    }
    p.eat_semi();
    p.pos == toks.len()
}

/// Reports a `while`/`for` finding unless the whole line parses as one loop.
fn reported(line: &str, kw: &str) -> bool {
    !parses(line, kw)
}

pub fn check(source: &str) -> LintResult {
    let mut result = LintResult::new();

    // Split on `\n` rather than `lines()`, which would drop the `\r` of a CRLF
    // ending. `raw` is the line the recognizer sees; `line` is the same text
    // `lines()` gives, so detection and columns are unchanged.
    let mut before = before::Before::default();
    // #1482: `# wait while it loads, then go on` is no loop. The patterns look at this copy.
    let masked = mask_text(source);
    let strings = QuotedRegions::analyze(source);
    let heredoc_lines = heredoc_body_lines(source);
    // #1496: in a script that the shell can read, each `then` outside a string has its `if`.
    // The regular expression is much faster, so it goes first.
    let has_loop_then = WHILE_THEN.is_match(&masked) || FOR_THEN.is_match(&masked);
    let is_readable = has_loop_then && is_script(source);

    for ((line_num, raw), code) in source.split('\n').enumerate().zip(masked.split('\n')) {
        let line_num = line_num + 1;
        let line = code.strip_suffix('\r').unwrap_or(code);
        // The body of a here-document is no string.
        let is_body = heredoc_lines.contains(&line_num);
        let quoted = if is_body {
            &[]
        } else {
            strings.ranges_for(line_num)
        };
        // A line in a here-document is judged by itself: the script around it says nothing.
        let is_readable = if is_body {
            has_loop_then && is_script(raw)
        } else {
            is_readable
        };
        // The loop on this line is judged against the lines before it. This
        // line's own status only affects the lines after it.
        let allow_loops = before.is_clear();
        before.add(raw);
        if allow_loops && scan::balanced(raw) {
            continue;
        }

        if line.trim_start().starts_with('#') {
            continue;
        }

        // Check for ] then (missing semicolon)
        for mat in MISSING_SEMICOLON_THEN.find_iter(line) {
            let start_col = mat.start() + 1;
            let end_col = mat.end() + 1;

            let diagnostic = Diagnostic::new(
                "SC2135",
                Severity::Error,
                "Missing semicolon before 'then'. Use ]; then or put 'then' on next line"
                    .to_string(),
                Span::new(line_num, start_col, line_num, end_col),
            );

            result.add(diagnostic);
        }

        // Check for while ... then
        loop_then(
            &mut result,
            (line_num, raw, line),
            quoted,
            (allow_loops, is_readable),
            ("while", &WHILE_THEN),
            "'while' loops use 'do', not 'then'. Change 'then' to 'do'",
        );

        // Check for for ... then
        loop_then(
            &mut result,
            (line_num, raw, line),
            quoted,
            (allow_loops, is_readable),
            ("for", &FOR_THEN),
            "'for' loops use 'do', not 'then'. Change 'then' to 'do'",
        );
    }

    result
}

/// The string around the byte at `at`.
fn string_at(at: usize, strings: &[(usize, usize)]) -> Option<&(usize, usize)> {
    let mut strings = strings.iter();
    strings.find(|(from, to)| (*from..=*to).contains(&(at + 1)))
}

/// Is the byte at `at` in a string that the shell can read as a script? In
/// `sh -c 'for f in *; do if a; then b; fi; done'` the loop is correct (#1506).
fn is_in_a_script(line: &str, at: usize, strings: &[(usize, usize)]) -> bool {
    let text = string_at(at, strings).and_then(|&(from, to)| line.get(from.saturating_sub(1)..to));
    text.is_some_and(|text| syntax_error(text.trim_matches(['\'', '"'])).is_none())
}

/// Adds the `kw ... then` finding for `raw` (line `line_num`), unless the earlier lines allow
/// suppression and the whole line parses as one loop. The loop word must stand in `code`, the
/// line without text; its `then` may be text, because such a loop is broken as well.
fn loop_then(
    result: &mut LintResult,
    (line_num, raw, code): (usize, &str, &str),
    strings: &[(usize, usize)],
    (allow_loops, is_readable): (bool, bool),
    (kw, pattern): (&str, &Regex),
    message: &str,
) {
    let line = raw.strip_suffix('\r').unwrap_or(raw);
    if !pattern.is_match(line) || (allow_loops && !reported(raw, kw)) {
        return;
    }
    let is_code = |at: usize| {
        code.get(at..).is_some_and(|rest| rest.starts_with(kw))
            && !is_in_a_script(line, at, strings)
            && !(is_readable && string_at(at, strings).is_none())
    };
    let mut starts = line.match_indices(kw).filter(|(at, _)| is_code(*at));
    let found = starts.find_map(|(at, _)| pattern.find_at(line, at).filter(|m| m.start() == at));
    if let Some(mat) = found {
        let start_col = mat.start() + 1;
        let end_col = mat.end() + 1;

        let diagnostic = Diagnostic::new(
            "SC2135",
            Severity::Error,
            message.to_string(),
            Span::new(line_num, start_col, line_num, end_col),
        );

        result.add(diagnostic);
    }
}

#[cfg(test)]
#[path = "sc2135_quote_tests.rs"]
mod quote_tests;

#[cfg(test)]
#[path = "sc2135_scan_tests.rs"]
mod scan_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sc2135_missing_semicolon() {
        let code = "if [ -f file ] then echo \"exists\"; fi";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
        assert!(result.diagnostics[0].message.contains("semicolon"));
    }

    #[test]
    fn test_sc2135_with_semicolon_ok() {
        let code = "if [ -f file ]; then echo \"exists\"; fi";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2135_while_then() {
        let code = "while true then echo \"loop\"; done";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
        assert!(result.diagnostics[0].message.contains("'do'"));
    }

    #[test]
    fn test_sc2135_while_do_ok() {
        let code = "while true; do echo \"loop\"; done";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2135_for_then() {
        let code = "for i in 1 2 3 then echo $i; done";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
        assert!(result.diagnostics[0].message.contains("'do'"));
    }

    #[test]
    fn test_sc2135_for_do_ok() {
        let code = "for i in 1 2 3; do echo $i; done";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2135_comment_ok() {
        let code = "# if [ -f file ] then echo \"test\"";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2135_multiline_if_ok() {
        let code = r#"
if [ -f file ]
then
    echo "exists"
fi
"#;
        let result = check(code);
        // Separate lines is OK
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2135_double_bracket_ok() {
        let code = "if [[ -f file ]]; then echo \"exists\"; fi";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2135_multiple_errors() {
        let code = r#"
if [ -f file ] then echo "1"; fi
while true then echo "2"; done
"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 2);
    }

    #[test]
    fn test_sc2135_oneline_while_nested_if_ok() {
        // Unquoted, so the predicate can prove the nested if owns its then
        let code = "while true; do if true; then echo a; fi; done";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2135_oneline_for_nested_if_ok() {
        let code = "for f in a b; do if true; then echo f; fi; done";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2135_oneline_while_nested_elif_ok() {
        let code = "while read l; do if [ l ]; then echo a; elif true; then echo b; fi; done";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2135_expanded_nested_if_is_accepted() {
        // Bash accepts it (#1496).
        let code = r#"while read l; do if a; then echo "${l}"; fi; done"#;
        assert_eq!(check(code).diagnostics.len(), 0, "must not report: {code}");
    }

    #[test]
    fn test_sc2135_while_then_with_nested_if_still_flagged() {
        let code = "while true then echo a; if x; then echo b; fi; done";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
        assert!(result.diagnostics[0].message.contains("'do'"));
    }

    #[test]
    fn test_sc2135_for_then_with_nested_if_still_flagged() {
        let code = "for f in a b then if true; then echo f; fi; done";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
        assert!(result.diagnostics[0].message.contains("'do'"));
    }

    #[test]
    fn test_sc2135_if_in_argument_position_does_not_own_then() {
        // `if` is an argument of `test`, not a keyword, so it owns nothing
        let cases = [
            "while test -f if; then echo x; done",
            "for f in if; then echo f; done",
            "while test -f elif; then echo x; done",
            "while read -r l < notes-if.txt; then echo x; done",
        ];
        for code in cases {
            let result = check(code);
            assert_eq!(result.diagnostics.len(), 1, "must report: {code}");
            assert!(result.diagnostics[0].message.contains("'do'"), "{code}");
        }
    }

    #[test]
    fn test_sc2135_if_closed_by_fi_before_then_owns_nothing() {
        let result = check("while if true; fi; then echo x; done");
        assert_eq!(result.diagnostics.len(), 1);
        assert!(result.diagnostics[0].message.contains("'do'"));
    }

    #[test]
    fn test_sc2135_invalid_loop_then_always_flagged() {
        let cases = [
            "while true; do echo a; done; while true then echo b; done",
            "`while true then echo a; done`",
            "if true; then while true; then echo x; done; fi",
            "if true; then while true then echo x; done; fi",
            "for i in 1; do while true then echo x; done; done",
            "! while true; then echo x; done",
            "time while true; then echo x; done",
            "case $x in a) while true; then echo x; done;; esac",
            "f() while true; then echo x; done",
            "if false; then :; else while true; then echo x; done; fi",
            "while a; do b; done; while true then echo d; done",
            "for i in 1; do :; done; for j in 1 2 then echo d; done",
            "while [ ${#x} -gt 3 ]; then echo a; done",
            "while test -n ${if}; then echo x; done",
            "while echo x >| if; then echo x; done",
            "while echo x >& if; then echo x; done",
            "while [[ $x =~ (a|if) ]]; then echo x; done",
            "while read x <<< $'it\\'s'; then echo x; done",
            "while test -f if; then echo x; done",
            "while echo 'what if'; then echo x; done",
            "while if true; fi; then echo x; done",
        ];
        let missed: Vec<&str> = cases
            .iter()
            .copied()
            .filter(|code| check(code).diagnostics.is_empty())
            .collect();
        assert!(missed.is_empty(), "not reported: {missed:#?}");
    }

    #[test]
    fn test_sc2135_invalid_bash_inside_loop_still_flagged() {
        // Each of these is invalid bash; the base reports them and so must we.
        let cases = [
            "while true; do if x; then y; fi; fi; done",
            "while true; do if x; then else; fi; done",
            "while true; do if ; then y; fi; done",
            "while true; do if x; then y; then z; fi; done",
            "while true; do if x; then y; else z; else w; fi; done",
            "while true; do if x; then y;; fi; done",
            "while true; do if x; then y fi; done",
            "while true; do if x; then y; done",
        ];
        for code in cases {
            let result = check(code);
            assert!(!result.diagnostics.is_empty(), "must report: {code}");
        }
    }

    #[test]
    fn test_sc2135_reserved_word_after_and_or_still_flagged() {
        // `&&` and `||` are not command separators for this predicate. A reserved
        // word right after them is a syntax error (`bash -n` exits 2), so each
        // line must keep its one SC2135 finding.
        let cases = [
            "while true; do if a && then b; fi; done",
            "while true; do if a || then b; fi; done",
            "for f in a b; do if a && then b; fi; done",
            "for f in a b; do if a || then b; fi; done",
            "while true; do if a; then b; elif c && then d; fi; done",
            "for f in a; do if a; then b; elif c || then d; fi; done",
            "while true; do\tif a &&\tthen b; fi; done",
            "while true; do if a&&then b; fi; done",
            "while true; do if x; then y; fi; while z; do if a && then b; fi; done; done",
            "while true; do if x; then y; fi; done; while true; do if a || then b; fi; done",
            "while true && do if a; then b; fi; done",
            "while true; do if a; then b; fi && done",
        ];
        let bad: Vec<&str> = cases
            .iter()
            .copied()
            .filter(|code| {
                let result = check(code);
                result.diagnostics.len() != 1 || !result.diagnostics[0].message.contains("'do'")
            })
            .collect();
        assert!(bad.is_empty(), "not reported as SC2135: {bad:#?}");
    }

    #[test]
    fn test_sc2135_edge_whitespace_and_cr_still_reported() {
        // Only ASCII space and tab are blanks, and the recognizer sees the raw
        // line. A VT, FF, NBSP, ideographic space, U+2028 or CR at a line edge
        // is a byte no token may start or end with, so `bash -n` rejects these
        // lines and the finding must stay.
        let cases = [
            "while true; do if a; then b; fi; done\u{b}",
            "while true; do if a; then b; fi; done\u{c}",
            "\u{a0}while true; do if a; then b; fi; done",
            "while true; do if a; then b; fi; done\u{a0}",
            "\u{3000}while true; do if a; then b; fi; done",
            "while true; do if a; then b; fi; done\u{2028}",
            "while true; do if a; then b; fi; done\r\n",
            "\u{a0}for x in a; do if b; then c; fi; done",
            "for x in a; do if b; then c; fi; done\r\n",
        ];
        let missed: Vec<&str> = cases
            .iter()
            .copied()
            .filter(|code| check(code).diagnostics.is_empty())
            .collect();
        assert!(missed.is_empty(), "not reported: {missed:#?}");
    }

    #[test]
    fn test_sc2135_ascii_blank_edges_not_reported() {
        // Spaces and tabs at the line edges are blanks: the loop still parses.
        let cases = [
            "  while true; do if a; then b; fi; done",
            "\twhile true; do if a; then b; fi; done\t",
            " for x in a; do if b; then c; fi; done ",
            "\t for x in a; do if b; then c; fi; done\t\t",
        ];
        for code in cases {
            assert!(
                check(code).diagnostics.is_empty(),
                "must not report: {code:?}"
            );
        }
    }

    #[test]
    fn test_sc2135_review_1132_inputs_reported() {
        // Invalid bash that main reports and the head at 9abef36 did not.
        let cases = [
            "while x; do if a; then while b; do c; elif d; then e; done; fi; done",
            "while x; do if a; then while b; do c; else d; done; fi; done",
            "while x; do if a; then while b; do c; fi; if d; then e; done; fi; done",
            "while true; do if a; then b; fi; done x",
            "while true; do if a; then b; fi x; done",
            "while true; do if a; then in; fi; done",
            "for x y; do if a; then b; fi; done",
            "for x; in a; do if a; then b; fi; done",
        ];
        let missed: Vec<&str> = cases
            .iter()
            .copied()
            .filter(|code| check(code).diagnostics.is_empty())
            .collect();
        assert!(missed.is_empty(), "not reported: {missed:#?}");
    }

    fn reports_sc2135(code: &str) -> bool {
        check(code).diagnostics.iter().any(|d| d.code == "SC2135")
    }

    #[test]
    fn test_sc2135_earlier_line_breaks_suppression() {
        // The eleven scripts from the review of head 96b6b55. In each, the loop
        // line is a valid one-line loop, but the line before it is not a
        // complete statement, so bash rejects the file and the finding stays.
        let cases = [
            "echo a \\\nwhile true; do if a; then b; fi; done\n",
            "echo a \\\nfor x in a; do if b; then c; fi; done\n",
            "x=1 \\\nwhile true; do if a; then b; fi; done\n",
            ">out \\\nfor x in a; do if b; then c; fi; done\n",
            "for x in a b\nwhile true; do if a; then b; fi; done\ndo :; done\n",
            "for x in a b\nfor x in a; do if b; then c; fi; done\ndo :; done\n",
            "case x in\nwhile true; do if a; then b; fi; done\nesac\n",
            "case x in\nfor x in a; do if b; then c; fi; done\nesac\n",
            "arr=(\nwhile true; do if a; then b; fi; done\n)\n",
            "arr=(\nfor x in a; do if b; then c; fi; done\n)\n",
            "select y in a\nwhile true; do if a; then b; fi; done\ndo :; done\n",
            "case x in\n# c\nwhile true; do if a; then b; fi; done\nesac\n",
            "case x in\na) b;;\nwhile true; do if a; then b; fi; done\nesac\n",
            "arr=(\n$(b)\nwhile true; do if a; then b; fi; done\n)\n",
            "select y in a # c\nwhile true; do if a; then b; fi; done\ndo :; done\n",
            "case x in\na) b;;\t# c\nwhile true; do if a; then b; fi; done\nesac\n",
            "case x in\t# esac\nwhile true; do if a; then b; fi; done\nesac\n",
            "case x\nin\nwhile true; do if a; then b; fi; done\nesac\n",
            "arr=(\n  a # 1)\nwhile true; do if a; then b; fi; done\n)\n",
            "arr=(\n\")\"\nwhile true; do if a; then b; fi; done\n)\n",
            "for x in a b\t# do\nwhile true; do if a; then b; fi; done\ndo :; done\n",
            "if [[ -n a ||\nwhile true; do if a; then b; fi; done\n]]; then :; fi\n",
            "for x in a \\\n  b\nwhile true; do if a; then b; fi; done\ndo :; done\n",
            "for x in \"a\nb\"\nwhile true; do if a; then b; fi; done\ndo :; done\n",
            "for x in 1; do for y in 2\nwhile true; do if a; then b; fi; done\ndo :; done; done\n",
        ];
        let missed: Vec<&str> = cases
            .iter()
            .copied()
            .filter(|code| !reports_sc2135(code))
            .collect();
        assert!(missed.is_empty(), "not reported as SC2135: {missed:#?}");
    }

    #[test]
    fn test_sc2135_valid_one_line_loop_stays_suppressed() {
        // The issue's shape without quotes or `$`: the nested `then` belongs to
        // its `if`. Controls: alone, after a shebang, after `set -e`.
        let example = "while read -r cop; do if true; then echo cop; fi; done\n";
        let cases = [
            example.to_string(),
            format!("#!/bin/bash\n{example}"),
            format!("set -e\n{example}"),
        ];
        for code in cases {
            assert!(!reports_sc2135(&code), "must not report: {code:?}");
        }
    }

    #[test]
    fn test_sc2135_blank_comment_and_plain_lines_keep_suppression() {
        let example = "while read -r cop; do if true; then echo cop; fi; done\n";
        for before in [
            "# header\n\nexport PATH=/usr/bin\n",
            "f() {\n",
            "set -e; help alias; type alias; grep -r alias src; echo alias; x=\"$1\"\n",
            "a=(1 2)\nif x; then\n",
            "case $x in\na) b;;\nesac\n",
            "s=\"a\nb\"\n",
            "for f in $a; do\n",
            "echo \"Waiting for input\"\n",
            "s=\"\\\\\"\n",
            "s=\"a\n# b\"\n",
            "echo '\"' # it's\n",
            "x=$'\\''\n",
            "sed 's/=(/x/' f\n",
            "[[ $a == b ]] || c\n",
            "x=$((1<<n))\n",
            "x=${y//[[]/_}\n",
            "echo a \\\n  b\n",
            "a=()\n",
            "cat <<END-OF\nit's\nEND-OF\n",
            "cat <<'EOF'\nit's for you\nEOF\n",
        ] {
            let code = format!("{before}{example}");
            assert!(!reports_sc2135(&code), "must not report: {code:?}");
        }
    }

    #[test]
    fn test_1496_no_finding_in_what_bash_reads() {
        // `bash -n` accepts each of these.
        for code in [
            "set -e\r\nwhile read -r cop; do if true; then echo cop; fi; done\n",
            "while true; do if x; then y; fi done",
            "while true; do if x; then y; fi & done",
            "alias w='for x in a'\nw\nwhile true; do if a; then b; fi; done\n",
            "cat <<EOF \\\n \"a\nb\"\nwhile true; do if a; then b; fi; done\nEOF\n",
        ] {
            assert!(!reports_sc2135(code), "must not report: {code:?}");
        }
    }
}
