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
// conservative suppression: a `while`/`for` finding is dropped only when the
// whole line is a simple one-line loop whose every `then` belongs to an `if`
// inside the loop body (see `loop_owns_all_then`). Anything the predicate does
// not model is reported exactly as before.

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

/// One lexical token of a line the predicate accepts.
enum Tok<'a> {
    /// A plain word: no quotes, `$`, `#`, backslash or other metacharacter.
    Word(&'a str),
    /// A command separator: `;` only. `&&` and `||` are refused by `unmodelled`.
    Sep,
}

/// Splits a line into words and separators. Returns `None` for any construct
/// the predicate does not model: quoting, expansion, comments, escapes,
/// grouping, redirection, `!`, `&&`, `||`, a single `&` or `|`, and runs such
/// as `;;`.
fn tokens(line: &str) -> Option<Vec<Tok<'_>>> {
    if unmodelled(line) {
        return None;
    }
    let bytes = line.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if matches!(bytes[i], b' ' | b'\t') {
            i += 1;
        } else if matches!(bytes[i], b';' | b'&' | b'|') {
            i += separator_width(bytes, i)?;
            out.push(Tok::Sep);
        } else {
            let s = i;
            i = word_end(bytes, s);
            // Only ASCII bytes split the slice, so both ends are char boundaries.
            out.push(Tok::Word(&line[s..i]));
        }
    }
    Some(out)
}

/// True when the line holds a construct the predicate does not model. Any line
/// with `&&` or `||` is refused whole: those operators do not end a condition,
/// so a reserved word after them must never be read as a keyword.
fn unmodelled(line: &str) -> bool {
    const UNMODELLED: &[char] = &[
        '\'', '"', '`', '#', '\\', '$', '(', ')', '{', '}', '<', '>', '!',
    ];
    line.contains("[[")
        || line.contains("&&")
        || line.contains("||")
        || line.contains(">|")
        || line.contains(">&")
        || line.chars().any(|c| UNMODELLED.contains(&c))
}

/// Width of the separator at `i`: `;` is the only separator. `None` for `;;`
/// and for a lone `&` or `|`.
fn separator_width(bytes: &[u8], i: usize) -> Option<usize> {
    match bytes[i] {
        b';' if bytes.get(i + 1) != Some(&b';') => Some(1),
        _ => None,
    }
}

/// End of the plain word that starts at `s`.
fn word_end(bytes: &[u8], s: usize) -> usize {
    let mut i = s;
    while i < bytes.len() && !matches!(bytes[i], b' ' | b'\t' | b';' | b'&' | b'|') {
        i += 1;
    }
    i
}

/// Where an `if`/`elif` clause is: its condition, the `then` it must be
/// followed by, or its body.
#[derive(Clone, Copy, PartialEq, Eq)]
enum IfPh {
    /// After `if`/`elif`, reading the condition.
    Cond,
    /// The condition has ended with a separator; only `then` may follow.
    Then,
    /// The `then` is consumed; the body is open.
    Body,
}

struct IfFrame {
    ph: IfPh,
    else_seen: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LoopPh {
    /// After `while`/`until`/`for`, before the loop's `do`.
    Head,
    /// After `do`, before `done`.
    Body,
}

struct LoopFrame {
    ph: LoopPh,
    /// Number of open `if` frames when this loop opened.
    if_depth: usize,
}

#[derive(Clone, Copy)]
enum Prev<'a> {
    Start,
    Sep,
    Word(&'a str),
}

/// Reserved words the predicate does not model in an argument position, or at
/// all. `then` is absent on purpose: it is handled by `Walk::own_then`.
const RESERVED: &[&str] = &[
    "while", "until", "for", "do", "done", "if", "elif", "else", "fi", "case", "esac", "select",
    "function", "coproc",
];

/// Shell state for one line, walked token by token. Every method returns
/// `false` on a shape it does not accept.
struct Walk<'a> {
    ifs: Vec<IfFrame>,
    loops: Vec<LoopFrame>,
    seen_then: bool,
    prev: Prev<'a>,
}

impl<'a> Walk<'a> {
    fn separator(&mut self) -> bool {
        match self.prev {
            Prev::Start | Prev::Sep => return false,
            // A separator may not follow a keyword that needs a clause.
            Prev::Word("if" | "elif" | "while" | "until" | "for" | "do" | "then" | "else") => {
                return false;
            }
            Prev::Word(_) => {}
        }
        if let Some(top) = self.ifs.last_mut() {
            if top.ph == IfPh::Cond {
                top.ph = IfPh::Then;
            }
        }
        self.prev = Prev::Sep;
        true
    }

    fn word(&mut self, idx: usize, kw: &str, w: &'a str) -> bool {
        if idx == 0 && w != kw {
            return false;
        }
        // Nothing but `then` may follow a condition's separator.
        if self.awaiting_then() && w != "then" {
            return false;
        }
        let after_sep = matches!(self.prev, Prev::Start | Prev::Sep);
        let cmd = after_sep || matches!(self.prev, Prev::Word("do" | "then" | "else"));
        if !self.keyword(w, after_sep, cmd) {
            return false;
        }
        self.prev = Prev::Word(w);
        true
    }

    /// Applies a word that is a keyword in its position, or a reserved word the
    /// shell would read as an argument (refused). Other words pass.
    fn keyword(&mut self, w: &str, after_sep: bool, cmd: bool) -> bool {
        match w {
            "while" | "until" | "for" if cmd => self.open_loop(),
            "do" if after_sep => self.open_body(),
            "done" if after_sep => self.close_loop(),
            "if" if cmd => self.open_if(),
            "elif" if after_sep => self.elif_clause(),
            "else" if after_sep => self.else_clause(),
            "then" => self.own_then(),
            "fi" if after_sep => self.close_if(),
            _ => !RESERVED.contains(&w),
        }
    }

    fn awaiting_then(&self) -> bool {
        matches!(self.ifs.last(), Some(top) if top.ph == IfPh::Then)
    }

    fn in_body(&self) -> bool {
        matches!(self.loops.last(), Some(l) if l.ph == LoopPh::Body)
    }

    fn open_loop(&mut self) -> bool {
        self.loops.push(LoopFrame {
            ph: LoopPh::Head,
            if_depth: self.ifs.len(),
        });
        true
    }

    fn open_body(&mut self) -> bool {
        match self.loops.last_mut() {
            Some(l) if l.ph == LoopPh::Head => {
                l.ph = LoopPh::Body;
                true
            }
            _ => false,
        }
    }

    fn close_loop(&mut self) -> bool {
        let closes = matches!(
            self.loops.last(),
            Some(l) if l.ph == LoopPh::Body && l.if_depth == self.ifs.len()
        );
        if closes {
            self.loops.pop();
        }
        closes
    }

    fn open_if(&mut self) -> bool {
        self.ifs.push(IfFrame {
            ph: IfPh::Cond,
            else_seen: false,
        });
        true
    }

    fn elif_clause(&mut self) -> bool {
        match self.ifs.last_mut() {
            Some(top) if top.ph == IfPh::Body && !top.else_seen => {
                top.ph = IfPh::Cond;
                true
            }
            _ => false,
        }
    }

    fn else_clause(&mut self) -> bool {
        match self.ifs.last_mut() {
            Some(top) if top.ph == IfPh::Body && !top.else_seen => {
                top.else_seen = true;
                true
            }
            _ => false,
        }
    }

    /// A `then` is owned only right after a condition's separator, by the `if`
    /// or `elif` whose condition was just read, inside a loop body.
    fn own_then(&mut self) -> bool {
        if !matches!(self.prev, Prev::Sep) || !self.in_body() {
            return false;
        }
        match self.ifs.last_mut() {
            Some(top) if top.ph == IfPh::Then => {
                top.ph = IfPh::Body;
                self.seen_then = true;
                true
            }
            _ => false,
        }
    }

    fn close_if(&mut self) -> bool {
        let closes = matches!(self.ifs.last(), Some(top) if top.ph == IfPh::Body);
        if closes {
            self.ifs.pop();
        }
        closes
    }
}

/// True when the one-line loop `kw` (`while` or `for`) on `line` is a plain
/// shell line in which every `then` is owned by an `if`/`elif` inside the
/// loop body, and that `if` closes before the loop does.
///
/// Conservative by construction: any line with quotes, expansions, comments,
/// grouping, redirection or an unrecognised reserved word returns `false`, and
/// so does any line where a reserved word appears where the shell would not
/// read it as one. The loop must be the first word and must close on the same
/// line.
fn loop_owns_all_then(line: &str, kw: &str) -> bool {
    let Some(toks) = tokens(line) else {
        return false;
    };
    let mut walk = Walk {
        ifs: Vec::new(),
        loops: Vec::new(),
        seen_then: false,
        prev: Prev::Start,
    };
    for (idx, tok) in toks.iter().enumerate() {
        let ok = match tok {
            Tok::Sep => walk.separator(),
            Tok::Word(w) => walk.word(idx, kw, w),
        };
        if !ok {
            return false;
        }
    }
    walk.seen_then && walk.loops.is_empty() && walk.ifs.is_empty()
}

/// Reports a `while`/`for` finding unless the line is proven to be a simple
/// one-line loop whose `then`s all belong to nested `if`s.
fn reported(line: &str, kw: &str) -> bool {
    !loop_owns_all_then(line, kw)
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

        // Check for while ... then
        if WHILE_THEN.is_match(line) && reported(line, "while") {
            if let Some(mat) = WHILE_THEN.find(line) {
                let start_col = mat.start() + 1;
                let end_col = mat.end() + 1;

                let diagnostic = Diagnostic::new(
                    "SC2135",
                    Severity::Error,
                    "'while' loops use 'do', not 'then'. Change 'then' to 'do'".to_string(),
                    Span::new(line_num, start_col, line_num, end_col),
                );

                result.add(diagnostic);
            }
        }

        // Check for for ... then
        if FOR_THEN.is_match(line) && reported(line, "for") {
            if let Some(mat) = FOR_THEN.find(line) {
                let start_col = mat.start() + 1;
                let end_col = mat.end() + 1;

                let diagnostic = Diagnostic::new(
                    "SC2135",
                    Severity::Error,
                    "'for' loops use 'do', not 'then'. Change 'then' to 'do'".to_string(),
                    Span::new(line_num, start_col, line_num, end_col),
                );

                result.add(diagnostic);
            }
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
    fn test_sc2135_quoted_or_expanded_nested_if_still_flagged() {
        // Quotes and `$` are outside the predicate: reported as the base does.
        let cases = [
            r#"while read -r cop; do if true; then echo "$cop"; fi; done"#,
            r#"while read l; do if [ "$l" ]; then echo a; elif true; then echo b; fi; done"#,
            r#"for f in a b; do if true; then echo "$f"; fi; done"#,
            r#"out=$(printf '%s\n' "$rows" | while read -r cop; do if true; then echo "$cop"; fi; done)"#,
            "while read l; do echo \"x; then y\"; if true; then echo b; fi; done",
        ];
        for code in cases {
            let result = check(code);
            assert_eq!(result.diagnostics.len(), 1, "must report: {code}");
        }
    }

    #[test]
    fn test_sc2135_comment_then_still_flagged_as_base() {
        // A `then` after `#` is still matched by the base regex. The predicate
        // does not model comments, so the finding is kept.
        let result = check("while true; do echo a; done # then");
        assert_eq!(result.diagnostics.len(), 1);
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
            "while true; do if x; then y; fi done",
            "while true; do if x; y; then z; fi; done",
            "while true; do if x; then y; then z; fi; done",
            "while true; do if x; then y; else z; else w; fi; done",
            "while true; do if x; then y;; fi; done",
            "while true; do if x; then y; fi & done",
            "while true; do if x; then y fi; done",
            "while true; do if x; then y; done",
        ];
        for code in cases {
            let result = check(code);
            assert!(!result.diagnostics.is_empty(), "must report: {code}");
        }
    }

    #[test]
    fn test_sc2135_then_inside_quoted_string_in_loop_body_with_nested_if_still_flagged() {
        // The base flags this quoted `then`; the predicate keeps it (quotes are
        // outside it), so the finding stays and the test documents that.
        let code = r#"while read l; do echo "x; then y"; if true; then echo b; fi; done"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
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
}
