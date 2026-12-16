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

use crate::linter::{Diagnostic, LintResult, Severity, Span};
use regex::Regex;

static MISSING_SEMICOLON_THEN: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
    // Match: ] then (missing semicolon)
    Regex::new(r"\]\s+then\b").unwrap()
});

/// Bytes that end a shell word (quoting aside).
const DELIM: &[u8] = b" \t;&|(){}<>";

/// Index just past the single-quoted run whose opening quote is at `i`, or
/// `None` when it never closes.
fn skip_single(b: &[u8], mut i: usize) -> Option<usize> {
    i += 1;
    while i < b.len() && b[i] != b'\'' {
        i += 1;
    }
    if i >= b.len() {
        return None;
    }
    Some(i + 1)
}

/// Index just past the double-quoted run whose opening quote is at `i`, or
/// `None` when it never closes. A backslash skips the byte after it.
fn skip_double(b: &[u8], mut i: usize) -> Option<usize> {
    i += 1;
    while i < b.len() && b[i] != b'"' {
        i += if b[i] == b'\\' { 2 } else { 1 };
    }
    if i >= b.len() {
        return None;
    }
    Some(i + 1)
}

/// Reads the word that starts at `s`: its end (past the line only when a
/// trailing backslash runs off it) and whether any part of it was quoted.
fn read_word(b: &[u8], s: usize) -> Option<(usize, bool)> {
    let mut i = s;
    let mut quoted = false;
    while i < b.len() && !DELIM.contains(&b[i]) {
        match b[i] {
            b'\'' => {
                quoted = true;
                i = skip_single(b, i)?;
            }
            b'"' => {
                quoted = true;
                i = skip_double(b, i)?;
            }
            b'\\' => {
                quoted = true;
                i += 2;
            }
            _ => i += 1,
        }
    }
    Some((i, quoted))
}

/// Scanner state for one line, from the loop keyword on.
struct Scan<'a> {
    kw: &'a [u8],
    /// The next word is in command position.
    cmd: bool,
    /// Byte offset of the loop keyword, once seen in command position.
    loop_start: Option<usize>,
    /// Still before the loop's `do`.
    head: bool,
    /// Per open `if`/`elif`: still awaiting its `then`.
    open: Vec<bool>,
}

impl<'a> Scan<'a> {
    fn new(kw: &'a [u8]) -> Self {
        Scan {
            kw,
            cmd: true,
            loop_start: None,
            head: false,
            open: Vec::new(),
        }
    }

    /// Applies a delimiter byte. Space and tab leave the position alone.
    fn punct(&mut self, c: u8) {
        match c {
            b';' | b'&' | b'|' | b'(' | b'{' => self.cmd = true,
            b')' | b'}' | b'<' | b'>' => self.cmd = false,
            _ => {}
        }
    }

    /// Applies one word spanning `s..end`. Returns the loop's span when this
    /// word is a `then` that no open `if`/`elif` owns.
    fn word(&mut self, word: &[u8], plain: bool, s: usize, end: usize) -> Option<(usize, usize)> {
        let was_cmd = self.cmd;
        let Some(start) = self.loop_start else {
            self.before_loop(word, plain, s, was_cmd);
            return None;
        };
        if plain && word == b"then" && (self.head || was_cmd) && !self.owned_by_open_if() {
            return Some((start, end));
        }
        self.keyword(word, plain, was_cmd);
        self.cmd = plain
            && (was_cmd || word == b"then")
            && matches!(
                word,
                b"then" | b"do" | b"else" | b"elif" | b"if" | b"while" | b"until" | b"!"
            );
        None
    }

    /// Looks for the loop keyword in command position. Other words clear the
    /// command position.
    fn before_loop(&mut self, word: &[u8], plain: bool, s: usize, was_cmd: bool) {
        if plain && was_cmd && word == self.kw {
            self.loop_start = Some(s);
            self.head = true;
            self.cmd = self.kw == b"while";
        } else {
            self.cmd = false;
        }
    }

    /// True when an open `if`/`elif` is awaiting this `then`. Consumes that claim.
    fn owned_by_open_if(&mut self) -> bool {
        match self.open.last_mut() {
            Some(awaiting) if *awaiting => {
                *awaiting = false;
                true
            }
            _ => false,
        }
    }

    /// Updates the `do` marker and the if/elif/fi stack for a keyword in
    /// command position.
    fn keyword(&mut self, word: &[u8], plain: bool, was_cmd: bool) {
        if !(plain && was_cmd) {
            return;
        }
        match word {
            b"do" if self.head => self.head = false,
            b"if" => self.open.push(true),
            b"elif" => match self.open.last_mut() {
                Some(awaiting) => *awaiting = true,
                None => self.open.push(true),
            },
            b"fi" => {
                self.open.pop();
            }
            _ => {}
        }
    }
}

/// Span (from the loop keyword to the end of the `then`) of the first `then`
/// after the first command-position `kw` on `line` that no open `if`/`elif`
/// owns, so a `then` nested inside a loop body (`while r; do if t; then x; fi;
/// done`) is never the loop's. Words are scanned as the shell reads them: `if`,
/// `elif` and `fi` are keywords only in command position, quoted text and text
/// after an unquoted `#` are skipped, and an `if` that `fi` closes before its
/// `then` owns nothing. Before the loop's `do`, any unquoted `then` counts, so
/// `while true then …` is still reported. Returns `None` when undecided.
fn loop_then_span(line: &str, kw: &[u8]) -> Option<(usize, usize)> {
    let b = line.as_bytes();
    let mut scan = Scan::new(kw);
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b' ' | b'\t' => i += 1,
            b'#' => break,
            c @ (b';' | b'&' | b'|' | b'(' | b'{' | b')' | b'}' | b'<' | b'>') => {
                scan.punct(c);
                i += 1;
            }
            _ => {
                let s = i;
                let (end, quoted) = read_word(b, s)?;
                let end = end.min(b.len());
                if let Some(span) = scan.word(&b[s..end], !quoted, s, end) {
                    return Some(span);
                }
                i = end;
            }
        }
    }
    None
}

pub fn check(source: &str) -> LintResult {
    let mut result = LintResult::new();

    for (line_num, line) in source.lines().enumerate() {
        let line_num = line_num + 1;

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

        // Check for while ... then (a then owned by a nested if/elif is fine)
        if let Some((start, end)) = loop_then_span(line, b"while") {
            let diagnostic = Diagnostic::new(
                "SC2135",
                Severity::Error,
                "'while' loops use 'do', not 'then'. Change 'then' to 'do'".to_string(),
                Span::new(line_num, start + 1, line_num, end + 1),
            );

            result.add(diagnostic);
        }

        // Check for for ... then (a then owned by a nested if/elif is fine)
        if let Some((start, end)) = loop_then_span(line, b"for") {
            let diagnostic = Diagnostic::new(
                "SC2135",
                Severity::Error,
                "'for' loops use 'do', not 'then'. Change 'then' to 'do'".to_string(),
                Span::new(line_num, start + 1, line_num, end + 1),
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
        let code = r#"while read -r cop; do if true; then echo "$cop"; fi; done"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2135_subst_while_nested_if_ok() {
        let code = r#"out=$(printf '%s\n' "$rows" | while read -r cop; do if true; then echo "$cop"; fi; done)"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2135_oneline_while_nested_elif_ok() {
        let code = r#"while read l; do if [ "$l" ]; then echo a; elif true; then echo b; fi; done"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2135_while_then_with_nested_if_still_flagged() {
        let code = "while true then echo a; if x; then echo b; fi; done";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
        assert!(result.diagnostics[0].message.contains("'do'"));
    }

    #[test]
    fn test_sc2135_oneline_for_nested_if_ok() {
        let code = r#"for f in a b; do if true; then echo "$f"; fi; done"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2135_for_then_with_nested_if_still_flagged() {
        let code = "for f in a b then if true; then echo \"$f\"; fi; done";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
        assert!(result.diagnostics[0].message.contains("'do'"));
    }

    #[test]
    fn test_sc2135_if_in_argument_position_does_not_own_then() {
        // `if` is an argument of `test`, not a keyword, so it owns nothing
        let cases = [
            "while test -f if; then echo x; done",
            "for f in if; then echo \"$f\"; done",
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
    fn test_sc2135_if_inside_quotes_does_not_own_then() {
        let cases = [
            "while grep -q \"check if ready\" log; then echo x; done",
            "for f in 'what if'; then echo \"$f\"; done",
        ];
        for code in cases {
            let result = check(code);
            assert_eq!(result.diagnostics.len(), 1, "must report: {code}");
        }
    }

    #[test]
    fn test_sc2135_if_closed_by_fi_before_then_owns_nothing() {
        let result = check("while if true; fi; then echo x; done");
        assert_eq!(result.diagnostics.len(), 1);
        assert!(result.diagnostics[0].message.contains("'do'"));
    }

    #[test]
    fn test_sc2135_then_inside_quoted_string_in_loop_body_with_nested_if_ok() {
        let code = r#"while read l; do echo "x; then y"; if true; then echo b; fi; done"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2135_comment_with_if_after_valid_loop_ok() {
        let code = "while read l; do echo \"$l\"; done # if x then y";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2135_comment_with_then_after_valid_loop_ok() {
        let code = "while true; do echo a; done # then";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }
}
