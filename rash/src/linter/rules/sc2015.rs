// SC2015: Note that A && B || C is not if-then-else. C may run when A is true.
//
// A common mistake is thinking `A && B || C` means "if A then B else C".
// It actually means "(A and B) or C". If B fails, C will run even if A succeeded.
//
// Examples:
// Bad:
//   test && success || failure      // failure runs if success fails
//   [[ -f file ]] && cat file || cleanup  // wrong logic
//   command && build || rollback  // misleading
//
// Good:
//   if test; then success; else failure; fi  // Clear if-then-else
//   if [[ -f file ]]; then cat file; else cleanup; fi
//   if command; then build; else rollback; fi
//
// Why it's wrong:
//   true && false || cleanup        // Runs even though true succeeded
//   The || sees the false from && and runs
//
// Note: Use proper if-then-else for conditional logic to avoid surprises.
//
// Exempt (shellcheck 0.8.0 parity): a fallback of echo/exit/return/printf, or a
// bare assignment, is not flagged.

use crate::linter::{Diagnostic, LintResult, Severity, Span};
use regex::Regex;

/// `[[ ... ]]` and `(( ... ))` spans: their `&&` and `||` are test or arithmetic
/// operators, not command-list operators, so they are masked before the chain scan (#712).
static TEST_OR_ARITH_SPAN: std::sync::LazyLock<Regex> =
    std::sync::LazyLock::new(|| Regex::new(r"\[\[.*?\]\]|\(\(.*?\)\)").unwrap());

/// Masks `[[ ... ]]` and `(( ... ))` spans (same byte length) in an already masked line.
fn mask_test_and_arith(masked: &str) -> String {
    TEST_OR_ARITH_SPAN
        .replace_all(masked, |c: &regex::Captures<'_>| "_".repeat(c[0].len()))
        .into_owned()
}

static AND_OR_PATTERN: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
    // Match: command && command || command
    // Looking for pattern with both && and ||. `;` ends a chain, so a match never spans it.
    Regex::new(r"[^|&;]+&&(?:[^|&;]|\|[^|&;])+\|\|[^|&;]+").unwrap()
});

/// True when the fallback continues as a pipeline (`C | tee`, `C |& tee`), which
/// ShellCheck does not exempt. `rest` is the fallback text plus what follows the match.
fn fallback_is_pipeline(rest: &str) -> bool {
    let cleaned = rest
        .replace(">&", ">")
        .replace("<&", "<")
        .replace("&>", ">")
        .replace(">|", ">");
    let mut chars = cleaned.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            ';' | '&' => return false,
            '|' => return chars.peek() != Some(&'|'),
            _ => {}
        }
    }
    false
}

/// `NAME=value`, `NAME+=value`, `NAME[sub]=value` or `NAME[sub]+=value`: the name
/// before `=` (with any `+` and `[subscript]` removed) is a shell identifier.
fn is_assignment(word: &str) -> bool {
    let Some((name, _)) = word.split_once('=') else {
        return false;
    };
    let name = name.strip_suffix('+').unwrap_or(name);
    let base = match name.split_once('[') {
        None => name,
        Some((base, _)) if name.ends_with(']') => base,
        Some(_) => return false,
    };
    is_identifier(base)
}

fn is_identifier(s: &str) -> bool {
    let mut chars = s.chars();
    chars
        .next()
        .is_some_and(|c| c == '_' || c.is_ascii_alphabetic())
        && chars.all(|c| c == '_' || c.is_ascii_alphanumeric())
}

/// Words of a fallback as `(masked, original)` pairs at the same byte offset.
fn fallback_words<'a>(masked: &'a str, original: &'a str) -> Vec<(&'a str, &'a str)> {
    let base = masked.as_ptr() as usize;
    masked
        .split_whitespace()
        .map(|w| {
            let off = w.as_ptr() as usize - base;
            (w, original.get(off..off + w.len()).unwrap_or(""))
        })
        .collect()
}

/// Index just past the assignment word at `i`. An array `X=( ... )` spans words up to
/// the one that ends in `)`.
fn skip_assignment(words: &[(&str, &str)], i: usize) -> usize {
    let value = words[i].0.split_once('=').map_or("", |(_, v)| v);
    let mut next = i + 1;
    if value.starts_with('(') && !value.ends_with(')') {
        while next < words.len() && !words[next - 1].0.ends_with(')') {
            next += 1;
        }
    }
    next
}

/// A redirection word: `>x`, `2>&1`, `&>f`, or a bare `>` / `2>` whose target is the next word.
fn is_redirection(word: &str) -> bool {
    let rest = word.trim_start_matches(|c: char| c.is_ascii_digit());
    rest.starts_with(['<', '>']) || word.starts_with("&>")
}

/// True when a redirection's target is the following word (`>`, `2>`, `>&`).
fn redirect_takes_next(word: &str) -> bool {
    word.trim_start_matches(|c: char| c.is_ascii_digit())
        .trim_start_matches(['<', '>', '&', '|'])
        .is_empty()
}

/// Command name of one word: quotes, redirection and directory removed. Redirection is split
/// on the masked word, so a `<` or `>` inside quotes is literal (`"echo>foo"` is `echo>foo`).
fn command_name(masked_word: &str, original_word: &str) -> String {
    let masked_head = masked_word.split(['<', '>']).next().unwrap_or("");
    let word = original_word.get(..masked_head.len()).unwrap_or("");
    // `\echo` runs `echo`: a leading backslash is quote removal, as in ShellCheck.
    let word = word.strip_prefix('\\').unwrap_or(word);
    let word = word.trim_matches(['"', '\'']);
    word.rsplit('/').next().unwrap_or("").to_string()
}

/// Name of the command a fallback runs, skipping leading assignments, redirections and
/// `command`/`builtin` prefixes. `None` when the fallback has no command word.
/// Structure is read from `masked` (quoted text is `_`); names come from `original`.
fn fallback_command(masked: &str, original: &str) -> Option<String> {
    let words = fallback_words(masked, original);
    let mut i = 0;
    let mut saw_prefix = false;
    while i < words.len() {
        let (m, o) = words[i];
        // A word that starts with `#` in `original` is a masked trailing comment: the chain ends here.
        if o.starts_with('#') {
            break;
        }
        if is_assignment(m) {
            i = skip_assignment(&words, i);
        } else if is_redirection(m) {
            i += if redirect_takes_next(m) { 2 } else { 1 };
        } else if !saw_prefix && matches!(command_name(m, o).as_str(), "command" | "builtin") {
            // Only one `command`/`builtin` prefix is skipped, as in ShellCheck 0.8.0.
            saw_prefix = true;
            i += 1;
        } else {
            return Some(command_name(m, o));
        }
    }
    // A bare `command`/`builtin` runs that command, so it is not exempt.
    saw_prefix.then(|| "command".to_string())
}

/// The fallback command text: from the start of `tail` (just after the chain's last `||`)
/// up to the next `;`, or up to the `)` that closes a subshell around the chain.
fn fallback_body(tail: &str) -> &str {
    let mut depth = 0usize;
    for (idx, c) in tail.char_indices() {
        match c {
            ';' => return &tail[..idx],
            '(' => depth += 1,
            ')' if depth == 0 => return &tail[..idx],
            ')' => depth -= 1,
            _ => {}
        }
    }
    tail
}

/// ShellCheck 0.8.0 does not flag `A && B || C` when C is a single error-reporting or
/// terminating command (the usual "A && B || die" idiom) or a bare assignment.
/// `masked_tail` and `original_tail` are the line from just after the chain's `||`
/// (quotes masked, or not).
fn fallback_is_exempt(masked_tail: &str, original_tail: &str) -> bool {
    let body = fallback_body(masked_tail);
    let lead = body.len() - body.trim_start().len();
    let (masked, original) = (&body[lead..], &original_tail[lead..body.len()]);
    if fallback_is_pipeline(masked) {
        return false;
    }
    // `! cmd` negates the fallback: ShellCheck does not report it (#714).
    if masked
        .strip_prefix('!')
        .is_some_and(|r| r.starts_with(char::is_whitespace))
    {
        return true;
    }
    match fallback_command(masked, original) {
        None => true,
        Some(cmd) => matches!(cmd.as_str(), "echo" | "exit" | "return" | "printf"),
    }
}

/// Whether the command list starting at `s` ends in `&& ... ||`: its last operator is `||`
/// and the one before it is `&&`. That is the shape ShellCheck reports; `A && B || C || D`
/// and `A && B || C && D` are not (#713). The list ends at `;` or a lone `&`; a lone `|` (pipeline) is part of it (#715).
fn ends_and_then_or(s: &str) -> bool {
    let mut ops: Vec<char> = Vec::new();
    let mut rest = s;
    loop {
        if let Some(r) = rest.strip_prefix("&&") {
            ops.push('&');
            rest = r;
        } else if let Some(r) = rest.strip_prefix("||") {
            ops.push('|');
            rest = r;
        } else {
            match rest.chars().next() {
                None | Some(';' | '&') => break,
                Some(c) => rest = &rest[c.len_utf8()..],
            }
        }
    }
    let n = ops.len();
    n >= 2 && ops[n - 1] == '|' && ops[n - 2] == '&'
}

/// Copy of `line` with quoted text, backtick spans, `$( )` bodies and a trailing `#` comment
/// masked by `_` (same byte length), so `;`, `|` and `&` inside them cannot split or join a chain.
fn mask_quoted(line: &str) -> String {
    mask_line(&mut Mask::default(), line)
}

/// Masks one physical line with a masker that may already be inside a quote from an
/// earlier line (#711). A comment and an escape end at the newline; quotes do not.
fn mask_line(mask: &mut Mask, line: &str) -> String {
    mask.comment = false;
    mask.escaped = false;
    mask.prev = '\0';
    let mut out = String::with_capacity(line.len());
    for c in line.chars() {
        mask.step(&mut out, c);
    }
    out
}

/// Lexical context of the masker. `Top` is unquoted shell text (the empty stack); every
/// other context is a span whose content is masked. Spans nest: `$( )` may hold quotes,
/// and double quotes may hold `$( )` or backticks.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Ctx {
    #[default]
    Top,
    /// Inside `$( )`; the payload counts unclosed bare `(` inside it.
    Subst(usize),
    Dq,
    Sq,
    Bt,
}

#[derive(Default)]
struct Mask {
    stack: Vec<Ctx>,
    comment: bool,
    escaped: bool,
    /// Raw previous input char (`\0` at line start, `\\` after an escaped char).
    prev: char,
}

/// `#` starts a comment only where a word starts: after whitespace, a shell metacharacter,
/// or at the start of the line.
fn starts_word(prev: char) -> bool {
    prev == '\0' || prev.is_whitespace() || ";&|()<>".contains(prev)
}

/// The span opened by `c` in unquoted text (`prev` is the char before it): `"`, `'`,
/// a backtick, or `$(`.
fn opener(c: char, prev: char) -> Option<Ctx> {
    match c {
        '"' => Some(Ctx::Dq),
        '\'' => Some(Ctx::Sq),
        '`' => Some(Ctx::Bt),
        '(' if prev == '$' => Some(Ctx::Subst(0)),
        _ => None,
    }
}

impl Mask {
    fn top(&self) -> Ctx {
        self.stack.last().copied().unwrap_or_default()
    }

    fn set_top(&mut self, ctx: Ctx) {
        if let Some(t) = self.stack.last_mut() {
            *t = ctx;
        }
    }

    fn step(&mut self, out: &mut String, c: char) {
        let prev = std::mem::replace(&mut self.prev, c);
        if self.comment {
            push_mask(out, c);
        } else if self.escaped {
            // The char after a backslash is literal: it cannot open, close or split anything.
            self.escaped = false;
            self.prev = '\\';
            push_mask(out, c);
        } else if c == '\\' && self.top() != Ctx::Sq {
            // Backslash is literal inside single quotes only.
            self.escaped = true;
            if self.top() == Ctx::Top {
                out.push(c);
            } else {
                push_mask(out, c);
            }
        } else {
            self.dispatch(out, c, prev);
        }
    }

    fn dispatch(&mut self, out: &mut String, c: char, prev: char) {
        match self.top() {
            Ctx::Top => self.code(out, c, prev),
            Ctx::Subst(depth) => self.subst(out, c, prev, depth),
            Ctx::Dq => self.dq(out, c, prev),
            Ctx::Sq => close_span(&mut self.stack, out, c, '\''),
            Ctx::Bt => close_span(&mut self.stack, out, c, '`'),
        }
    }

    /// Unquoted shell text: quotes and `$(` open spans; a word-initial `#` starts a comment.
    fn code(&mut self, out: &mut String, c: char, prev: char) {
        if c == '#' && starts_word(prev) {
            self.comment = true;
            push_mask(out, c);
            return;
        }
        if let Some(ctx) = opener(c, prev) {
            self.stack.push(ctx);
        }
        out.push(c);
    }

    /// Inside `$( )`: everything is masked except the `)` that closes it.
    fn subst(&mut self, out: &mut String, c: char, prev: char, depth: usize) {
        if c == ')' && depth == 0 {
            self.stack.pop();
            out.push(c);
            return;
        }
        push_mask(out, c);
        if let Some(ctx) = opener(c, prev) {
            self.stack.push(ctx);
        } else {
            self.subst_paren(c, prev, depth);
        }
    }

    /// Bare parentheses and comments inside `$( )` (quotes and `$(` are handled by `opener`).
    fn subst_paren(&mut self, c: char, prev: char, depth: usize) {
        match c {
            ')' => self.set_top(Ctx::Subst(depth - 1)),
            '(' => self.set_top(Ctx::Subst(depth + 1)),
            '#' if starts_word(prev) => self.comment = true,
            _ => {}
        }
    }

    /// Inside double quotes: `"` closes; `$(` and backticks open nested spans.
    fn dq(&mut self, out: &mut String, c: char, prev: char) {
        match c {
            '"' => {
                self.stack.pop();
                out.push(c);
            }
            '(' if prev == '$' => {
                self.stack.push(Ctx::Subst(0));
                push_mask(out, c);
            }
            '`' => {
                self.stack.push(Ctx::Bt);
                push_mask(out, c);
            }
            _ => push_mask(out, c),
        }
    }
}

/// Single-quote or backtick span: the closing delimiter ends it, the rest is masked.
fn close_span(stack: &mut Vec<Ctx>, out: &mut String, c: char, close: char) {
    if c == close {
        stack.pop();
        out.push(c);
    } else {
        push_mask(out, c);
    }
}

fn push_mask(out: &mut String, c: char) {
    for _ in 0..c.len_utf8() {
        out.push('_');
    }
}

/// One physical line of a chain: (offset where its text starts in the joined chain, line number,
/// byte offset of that text in the physical line). A chain is joined with one space per line.
type Seg = (usize, usize, usize);

/// Physical (line, 1-based column) of a byte offset in a joined chain. A match is reported on the
/// physical line where it starts, not on the chain's first line.
fn locate(segs: &[Seg], offset: usize) -> (usize, usize) {
    let (joined_start, line_num, phys) = segs
        .iter()
        .rev()
        .find(|s| s.0 <= offset)
        .copied()
        .unwrap_or(segs[0]);
    (line_num, phys + (offset - joined_start) + 1)
}

fn diagnostic_for(segs: &[Seg], start: usize, end: usize) -> Diagnostic {
    let (start_line, start_col) = locate(segs, start);
    let (end_line, end_col) = locate(segs, end);
    Diagnostic::new(
        "SC2015",
        Severity::Info,
        "Note that 'A && B || C' is not if-then-else. C may run when A is true. Use 'if A; then B; else C; fi' for proper conditional logic".to_string(),
        Span::new(start_line, start_col, end_line, end_col),
    )
}

pub fn check(source: &str) -> LintResult {
    let mut result = LintResult::new();
    // A heredoc body is data, quoted delimiter or not: no command runs there (#710).
    let bodies = crate::linter::quoting::heredoc_body_lines(source);

    // Quote state carries from line to line, so a quoted multi-line string is data (#711).
    // A file with an unterminated quote falls back to per-line masking (fail-safe).
    let carry = crate::linter::quoting::unterminated_quote(source).is_none();
    // A heredoc body is data, quoted or not, and its apostrophes must not open a quote (#710).
    let mut mask = Mask::default();
    // A chain continued over lines (`&&`, `||` or a backslash) is examined whole, from its
    // first physical line, so `a &&` / `b || c` is one chain (#709).
    let mut open: Option<OpenChain> = None;

    for (idx, line) in source.lines().enumerate() {
        let line_num = idx + 1;
        let Some(masked) = masked_line(&mut mask, line, carry, bodies.contains(&line_num)) else {
            flush_chain(&mut open, &mut result);
            continue;
        };
        let (text, continues) = continuation(line);
        let masked_text = masked.get(..text.len()).unwrap_or(masked.as_str());
        match open.take() {
            None if !continues => {
                check_line(
                    &[(0, line_num, 0)],
                    line,
                    &mask_test_and_arith(&masked),
                    &mut result,
                );
            }
            None => {
                open = Some((
                    vec![(0, line_num, 0)],
                    text.to_string(),
                    masked_text.to_string(),
                ))
            }
            // Bash reads on across a blank or comment line after `&&` or `||`: the chain stays open.
            Some(open_chain) if is_blank_or_comment(line) && ends_in_operator(&open_chain.2) => {
                open = Some(open_chain);
            }
            Some((mut segs, mut joined, mut masked_joined)) => {
                let lead = text.len() - text.trim_start().len();
                segs.push((joined.len() + 1, line_num, lead));
                joined.push(' ');
                joined.push_str(text.trim_start());
                masked_joined.push(' ');
                masked_joined.push_str(masked_text.trim_start());
                if continues {
                    open = Some((segs, joined, masked_joined));
                } else {
                    check_line(
                        &segs,
                        &joined,
                        &mask_test_and_arith(&masked_joined),
                        &mut result,
                    );
                }
            }
        }
    }
    flush_chain(&mut open, &mut result);

    result
}

/// A chain still open at the end of a physical line: first line number, original text, masked text.
type OpenChain = (Vec<Seg>, String, String);

/// Examines a chain that ends at a line which does not continue, or at a heredoc body.
fn flush_chain(open: &mut Option<OpenChain>, result: &mut LintResult) {
    if let Some((segs, joined, masked_joined)) = open.take() {
        check_line(&segs, &joined, &mask_test_and_arith(&masked_joined), result);
    }
}

/// A blank line, or a comment line, which bash reads through inside an open `&&` / `||` chain.
fn is_blank_or_comment(line: &str) -> bool {
    let t = line.trim();
    t.is_empty() || t.starts_with('#')
}

/// The masked text of an open chain ends in `&&` or `||` (a backslash continuation does not).
fn ends_in_operator(masked: &str) -> bool {
    let c = masked.trim_end();
    c.ends_with("&&") || c.ends_with("||")
}

/// Text of a physical line and whether it continues onto the next one: it ends
/// in `&&`, `||` or an unquoted backslash. Comment lines never continue.
fn continuation(line: &str) -> (&str, bool) {
    let t = line.trim_end();
    if t.trim_start().starts_with('#') {
        return (t, false);
    }
    // Judge the operator on the code: a trailing comment is masked (same byte
    // length), so `&&` inside `# note &&` does not join the next line.
    let masked = mask_quoted(t);
    let code = masked.trim_end();
    if code.ends_with("&&") || code.ends_with("||") {
        return (t, true);
    }
    // An odd run of trailing backslashes ends in a real continuation; an even run is escaped
    // pairs. The masked code keeps one `\` per odd run, so its trailing run counts the parity.
    let run = code.len() - code.trim_end_matches('\\').len();
    if run % 2 == 1 {
        if let Some(raw) = t.strip_suffix('\\') {
            return (raw, true);
        }
    }
    (t, false)
}

/// Masks one line for the chain scan; `None` for a heredoc body, which is data.
/// The masker is reset where a body starts, and per line when quotes do not carry.
fn masked_line(mask: &mut Mask, line: &str, carry: bool, body: bool) -> Option<String> {
    if body || !carry {
        *mask = Mask::default();
    }
    if body {
        return None;
    }
    Some(mask_line(mask, line))
}

/// Scans one masked line for `&& ... || ...` chains that are not exempt.
fn check_line(segs: &[Seg], line: &str, masked: &str, result: &mut LintResult) {
    let trimmed = line.trim_start();
    // Comments, and proper control flow (if/elif/while), are never chains.
    if trimmed.starts_with('#')
        || trimmed.starts_with("if ")
        || trimmed.starts_with("elif ")
        || trimmed.starts_with("while ")
    {
        return;
    }

    // Examine every chain on the line; one exempt chain must not hide another.
    // Matching runs on the masked copy so quoted or commented text cannot split a chain.
    let mut pos = 0;
    while let Some(m) = AND_OR_PATTERN.find(&masked[pos..]) {
        let (start, end) = (pos + m.start(), pos + m.end());
        // The fallback starts after the chain's last `||`; the match itself is a prefix of it.
        let fallback = start + masked[start..end].rfind("||").unwrap_or(0) + 2;
        // Only a list whose last operator is `||`, right after an `&&`, is `A && B || C` (#713).
        if !ends_and_then_or(&masked[start..]) {
            pos = end;
        } else if !fallback_is_exempt(&masked[fallback..], &line[fallback..]) {
            result.add(diagnostic_for(segs, start, end));
            pos = end;
        } else {
            // Resume at the last `||`, so a following `&& ... || ...` chain is still examined.
            pos = fallback;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sc2015_and_or_pattern() {
        let code = r#"test && success || failure"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
        assert_eq!(result.diagnostics[0].code, "SC2015");
        assert_eq!(result.diagnostics[0].severity, Severity::Info);
        assert!(result.diagnostics[0].message.contains("not if-then-else"));
    }

    #[test]
    fn test_sc2015_file_check() {
        let code = r#"[[ -f file ]] && cat file || handle_missing"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
    }

    #[test]
    fn test_sc2015_command_check() {
        let code = r#"command && echo "ok" || cleanup"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
    }

    #[test]
    fn test_sc2015_complex_commands() {
        let code = r#"grep pattern file && process data || handle_error"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
    }

    #[test]
    fn test_sc2015_if_statement_ok() {
        let code = r#"if test; then success; else failure; fi"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2015_if_with_and_ok() {
        let code = r#"if command && other; then action; fi"#;
        let result = check(code);
        // Inside if statement, && || is fine
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2015_only_and_ok() {
        let code = r#"test && success && another"#;
        let result = check(code);
        // Only &&, no ||
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2015_only_or_ok() {
        let code = r#"test || fallback || default"#;
        let result = check(code);
        // Only ||, no &&
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2015_multiple_issues() {
        let code = r#"
check1 && ok1 || fail1
check2 && ok2 || fail2
"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 2);
    }

    #[test]
    fn test_sc2015_parity_echo_exit_return_printf_fallback_exempt() {
        // shellcheck 0.8.0 does not flag these fallbacks (error-handling idiom)
        for c in [
            "foo && bar || echo b",
            "foo && bar || exit 1",
            "foo && bar || return 1",
            "foo && bar || printf x",
            "[ -f x ] && echo a || echo b >&2",
        ] {
            assert_eq!(check(c).diagnostics.len(), 0, "{c}");
        }
    }

    #[test]
    fn test_sc2015_parity_other_fallback_still_flagged() {
        for c in [
            "foo && bar || true",
            "foo && bar || :",
            "foo && bar || cd d",
            "foo && bar || continue",
        ] {
            assert_eq!(check(c).diagnostics.len(), 1, "{c}");
        }
    }

    #[test]
    fn test_sc2015_pipeline_fallback_still_flagged() {
        // shellcheck 0.8.0 flags these: the fallback is a pipeline, not a single command
        for c in [
            "foo && bar || echo b | tee log",
            "foo && bar || echo b 2>&1 | tee log",
            "foo && bar || echo b |& tee log",
            "foo && bar || exit | x",
        ] {
            assert_eq!(check(c).diagnostics.len(), 1, "{c}");
        }
    }

    #[test]
    fn test_sc2015_list_fallback_exempt() {
        // shellcheck 0.8.0 does not flag when the exempt command is followed by & / && / ||
        for c in [
            "foo && bar || echo b &",
            "foo && bar || echo b && baz",
            "foo && bar || echo b || baz",
        ] {
            assert_eq!(check(c).diagnostics.len(), 0, "{c}");
        }
    }

    #[test]
    fn test_sc2015_every_chain_on_line_examined() {
        assert_eq!(
            check("foo && bar || echo ok; baz && qux || rm -f x")
                .diagnostics
                .len(),
            1
        );
        assert_eq!(
            check("foo && bar || echo ok; baz && qux || echo z")
                .diagnostics
                .len(),
            0
        );
        assert_eq!(check("a && b || c1; d && e || c2").diagnostics.len(), 2);
    }

    #[test]
    fn test_sc2015_parity_extra_exempt_forms() {
        for c in [
            "foo && bar || /bin/echo b",
            "foo && bar || \"echo\" b",
            "foo && bar || echo>&2 b",
            "foo && bar || command echo b",
            "foo && bar || builtin echo b",
            "foo && bar || X=1",
            "foo && bar || X=1 echo b",
        ] {
            assert_eq!(check(c).diagnostics.len(), 0, "{c}");
        }
    }

    #[test]
    fn test_sc2015_extra_forms_not_over_exempt() {
        for c in [
            "foo && bar || X=1 true",
            "foo && bar || command cleanup",
            "foo && bar || /bin/cleanup",
            "foo && bar || cleanup &",
            "foo && bar || cleanup | tee",
        ] {
            assert_eq!(check(c).diagnostics.len(), 1, "{c}");
        }
    }

    #[test]
    fn test_sc2015_quote_aware_chain_flagged() {
        // ';' or '|' inside quotes or $(...) does not end the chain (shellcheck 0.8.0 flags these)
        for c in [
            r#"foo && echo "a;b" || cleanup"#,
            "foo && x=$(a; b) || cleanup",
            r#"foo && bar || MSG="a echo" cleanup"#,
            r#"foo && bar || echo "a;b" | tee log"#,
            "foo && bar || echo ok && baz || cleanup",
        ] {
            assert!(!check(c).diagnostics.is_empty(), "{c}");
        }
    }

    #[test]
    fn test_sc2015_quoted_pipe_and_noclobber_exempt() {
        // shellcheck 0.8.0 exempts these: the '|' is quoted or is '>|' redirection
        for c in [
            r#"foo && bar || echo "a | b""#,
            "foo && bar || echo 'x|y'",
            "foo && bar || echo err >| /tmp/err.log",
            r#"foo && bar || X="a b" echo hi"#,
        ] {
            assert_eq!(check(c).diagnostics.len(), 0, "{c}");
        }
    }

    #[test]
    fn test_sc2015_non_assignment_and_bare_prefix_flagged() {
        // '=' inside a non-assignment word, and a bare command/builtin, are not exempt
        for c in [
            "foo && bar || ((count+=1))",
            "foo && bar || ./script=1",
            "foo && bar || command",
            "foo && bar || builtin",
        ] {
            assert_eq!(check(c).diagnostics.len(), 1, "{c}");
        }
    }

    #[test]
    fn test_sc2015_leading_redirect_exempt() {
        // shellcheck 0.8.0 skips leading redirections before the exempt command
        for c in [
            "foo && bar || >&2 echo hi",
            "foo && bar || 2>&1 echo hi",
            "foo && bar || >err echo hi",
            "foo && bar || 2>/dev/null echo hi",
            "foo && bar || > err echo hi",
        ] {
            assert_eq!(check(c).diagnostics.len(), 0, "{c}");
        }
    }

    #[test]
    fn test_sc2015_leading_redirect_not_over_exempt() {
        for c in [
            "foo && bar || >err cleanup",
            "foo && bar || 2>&1 cleanup",
            "foo && bar || > err cleanup",
        ] {
            assert_eq!(check(c).diagnostics.len(), 1, "{c}");
        }
    }

    #[test]
    fn test_sc2015_subshell_fallback_exempt() {
        // shellcheck 0.8.0 reads the fallback up to the ')' that closes the subshell
        for c in [
            "(foo && bar || exit)",
            "(foo && bar || echo)",
            "(foo && bar || echo a) | tee log",
        ] {
            assert_eq!(check(c).diagnostics.len(), 0, "{c}");
        }
    }

    #[test]
    fn test_sc2015_subshell_fallback_not_over_exempt() {
        for c in [
            "(foo && bar || cleanup)",
            "(foo && bar || echo b | tee log)",
        ] {
            assert_eq!(check(c).diagnostics.len(), 1, "{c}");
        }
    }

    #[test]
    fn test_sc2015_array_assignment_fallback_exempt() {
        for c in [
            "foo && bar || X=(1 2)",
            "foo && bar || X=( 1 2 )",
            "foo && bar || X=()",
            "foo && bar || arr[0]=1",
            "foo && bar || arr[$i]+=(1 2)",
        ] {
            assert_eq!(check(c).diagnostics.len(), 0, "{c}");
        }
    }

    #[test]
    fn test_sc2015_array_assignment_not_over_exempt() {
        for c in [
            "foo && bar || X=(1 2) cleanup",
            "foo && bar || arr[0]=1 cleanup",
            "foo && bar || arr[0]x=1 cleanup",
        ] {
            assert_eq!(check(c).diagnostics.len(), 1, "{c}");
        }
    }

    #[test]
    fn test_sc2015_quoted_command_prefix_exempt() {
        // a quoted command word is still the command: "command" and "echo" are shell words
        for c in [
            "foo && bar || \"command\" echo hi",
            "foo && bar || 'command' echo hi",
            "foo && bar || \"builtin\" echo hi",
        ] {
            assert_eq!(check(c).diagnostics.len(), 0, "{c}");
        }
    }

    #[test]
    fn test_sc2015_quoted_command_prefix_not_over_exempt() {
        assert_eq!(
            check("foo && bar || \"command\" cleanup").diagnostics.len(),
            1
        );
    }

    #[test]
    fn test_sc2015_trailing_comment_fallback_exempt() {
        // shellcheck 0.8.0 reports 0 for these: the trailing comment is not a command
        for c in [
            "foo && bar || X=1 # comment",
            "foo && bar || X=\"a b\" # c",
            "foo && bar || X=1 Y=2 # c",
            "foo && bar || echo b # c",
        ] {
            assert_eq!(check(c).diagnostics.len(), 0, "{c}");
        }
    }

    #[test]
    fn test_sc2015_trailing_comment_after_command_still_flagged() {
        // the comment does not hide a real fallback command before it
        for c in ["foo && bar || cleanup # c", "foo && bar || command # c"] {
            assert_eq!(check(c).diagnostics.len(), 1, "{c}");
        }
    }

    #[test]
    fn test_sc2015_backslash_escape_chain_flagged() {
        // A backslash escapes the next char: `\"` and `\'` do not open quotes, `\;` does not split
        for c in [
            r#"foo && echo "a\";b" || cleanup"#,
            r#"foo && echo \" || cleanup"#,
            r#"foo && echo \' || cleanup"#,
            r#"foo && echo a\;b || cleanup"#,
        ] {
            assert_eq!(check(c).diagnostics.len(), 1, "{c}");
        }
    }

    #[test]
    fn test_sc2015_backslash_escape_not_split_exempt() {
        // An escaped `|` is literal, not a pipeline; `\echo` is the command echo
        for c in [
            r#"foo && bar || echo "a\" | b""#,
            r#"foo && bar || echo a\|b"#,
            r#"foo && bar || \echo b"#,
        ] {
            assert_eq!(check(c).diagnostics.len(), 0, "{c}");
        }
    }

    #[test]
    fn test_sc2015_quoted_redirect_char_flagged() {
        // '<' or '>' inside quotes is literal: the quoted word is not `echo` with a redirect
        for c in [
            r#"foo && bar || "echo>foo""#,
            "foo && bar || 'echo>foo'",
            r#"foo && bar || "echo<foo""#,
        ] {
            assert_eq!(check(c).diagnostics.len(), 1, "{c}");
        }
    }

    #[test]
    fn test_sc2015_nested_quotes_in_subst_chain_flagged() {
        // shellcheck 0.8.0 flags these: quotes inside $( ) and backticks do not end the chain
        for c in [
            r#"foo && echo "$(echo "a;b")" || cleanup"#,
            r#"foo && x=$(echo ")") || cleanup"#,
            "foo && x=$(echo '(') || cleanup",
            "foo && echo `a; b` || cleanup",
        ] {
            assert_eq!(check(c).diagnostics.len(), 1, "{c}");
        }
    }

    #[test]
    fn test_sc2015_unquoted_redirect_still_exempt() {
        for c in ["foo && bar || echo>foo", r#"foo && bar || "echo">foo"#] {
            assert_eq!(check(c).diagnostics.len(), 0, "{c}");
        }
    }

    #[test]
    fn test_sc2015_stacked_prefix_flagged() {
        // shellcheck 0.8.0 strips only one command/builtin prefix, so a second one is the command
        for c in [
            "foo && bar || command command echo hi",
            "foo && bar || command builtin echo hi",
            "foo && bar || builtin command echo hi",
        ] {
            assert_eq!(check(c).diagnostics.len(), 1, "{c}");
        }
    }

    #[test]
    fn test_sc2015_single_prefix_still_exempt() {
        for c in [
            "foo && bar || command echo hi",
            "foo && bar || builtin echo hi",
        ] {
            assert_eq!(check(c).diagnostics.len(), 0, "{c}");
        }
    }

    #[test]
    fn test_sc2015_nested_quotes_in_subst_fallback_exempt() {
        // shellcheck 0.8.0 exempts these: the '|' sits inside a quoted $( ) or backtick span
        for c in [
            r#"foo && bar || echo "$(echo "a | b")""#,
            "foo && bar || echo `a | b`",
        ] {
            assert_eq!(check(c).diagnostics.len(), 0, "{c}");
        }
    }

    #[test]
    fn test_sc2015_semicolon_hash_is_comment() {
        // In bash, '#' starts a comment at the start of a word, so `;#` ends the code
        assert_eq!(
            check("foo && bar;#baz && qux || cleanup").diagnostics.len(),
            0
        );
    }

    #[test]
    fn test_sc2015_in_function() {
        let code = r#"
my_func() {
    validate && process || error
}
"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
    }

    #[test]
    fn test_sc2015_multiline_string_ok() {
        assert_eq!(check("msg='\na && b || c\n'").diagnostics.len(), 0);
        let r = check("msg='x\ny'\na && b || c");
        assert_eq!(r.diagnostics.len(), 1);
        assert_eq!(r.diagnostics[0].span.start_line, 3);
    }

    #[test]
    fn test_sc2015_test_and_arith_operators_ok() {
        assert_eq!(check("[[ a && b || c ]]").diagnostics.len(), 0);
        assert_eq!(check("(( a && b || c ))").diagnostics.len(), 0);
        assert_eq!(check("[[ -f x ]] && b || c").diagnostics.len(), 1);
    }

    #[test]
    fn test_sc2015_negated_fallback_ok() {
        assert_eq!(check("a && b || ! c").diagnostics.len(), 0);
        assert_eq!(check("a && b || c").diagnostics.len(), 1);
    }

    #[test]
    fn test_sc2015_longer_chain_parity() {
        assert_eq!(check("a && b || c || d").diagnostics.len(), 0);
        assert_eq!(check("a && b || c && d").diagnostics.len(), 0);
        assert_eq!(check("a && b && c || d").diagnostics.len(), 1);
    }

    #[test]
    fn test_sc2015_heredoc_body_ok() {
        assert_eq!(check("cat <<X\na && b || c\nX").diagnostics.len(), 0);
        assert_eq!(check("cat <<-X\n\ta && b || c\n\tX").diagnostics.len(), 0);
        assert_eq!(
            check("cat <<X\na && b || c\nX\nd && e || f")
                .diagnostics
                .len(),
            1
        );
    }

    #[test]
    fn test_sc2015_pipeline_in_middle() {
        assert_eq!(check("a && b | c || d").diagnostics.len(), 1);
        assert_eq!(check("a || b | c").diagnostics.len(), 0);
        assert_eq!(check("a && b & c || d").diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2015_continued_chain() {
        let first = |src: &str| {
            let r = check(src);
            (
                r.diagnostics.len(),
                r.diagnostics.first().map(|d| d.span.start_line),
            )
        };
        assert_eq!(first("a &&\n  b || c"), (1, Some(1)));
        assert_eq!(first("a && b \\\n  || c"), (1, Some(1)));
        assert_eq!(check("a && b ||\n  echo no").diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2015_comment_ending_in_operator_is_not_a_continuation() {
        // A comment ends at the newline, so `&&` inside it does not join line 2.
        let r = check("a # note &&\nb && c || d");
        assert_eq!(r.diagnostics.len(), 1);
        assert_eq!(r.diagnostics.first().map(|d| d.span.start_line), Some(2));
    }

    #[test]
    fn test_sc2015_odd_backslash_run_continues() {
        // `x \\\` is an escaped backslash then a real continuation: line 2 joins line 1.
        let first = |src: &str| {
            let r = check(src);
            (
                r.diagnostics.len(),
                r.diagnostics.first().map(|d| d.span.start_line),
            )
        };
        assert_eq!(first("x \\\\\\\n&& b || c"), (1, Some(1)));
        // An even run is an escaped backslash, not a continuation: line 2 stands alone.
        assert_eq!(first("x \\\\\na && b || c"), (1, Some(2)));
    }

    #[test]
    fn test_sc2015_blank_or_comment_keeps_operator_chain_open() {
        // Bash reads on across blank and comment lines after && or ||.
        let first = |src: &str| {
            let r = check(src);
            (
                r.diagnostics.len(),
                r.diagnostics.first().map(|d| d.span.start_line),
            )
        };
        assert_eq!(first("a &&\n\n  b || c"), (1, Some(1)));
        assert_eq!(first("a &&\n# note\nb || c"), (1, Some(1)));
    }

    #[test]
    fn test_sc2015_joined_chain_reports_physical_position() {
        // The match sits on physical line 2, so its position equals the standalone line's position.
        let standalone = check("b; c && d || e").diagnostics[0].span.start_col;
        let r = check("a &&\nb; c && d || e");
        assert_eq!(r.diagnostics.len(), 1);
        let span = &r.diagnostics[0].span;
        assert_eq!((span.start_line, span.start_col), (2, standalone));
    }
}
