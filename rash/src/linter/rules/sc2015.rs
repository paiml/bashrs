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
    mask.open.clear();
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
    /// Start offsets of the `$( )` bodies open on this line, innermost last.
    open: Vec<usize>,
    /// Byte spans `(start, end)` of the outermost `$( )` bodies closed on this line.
    subst_spans: Vec<(usize, usize)>,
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
            if ctx == Ctx::Subst(0) {
                // `(` is one byte, so the body starts right after it.
                self.open.push(out.len() + 1);
            }
            self.stack.push(ctx);
        }
        out.push(c);
    }

    /// Inside `$( )`: everything is masked except the `)` that closes it.
    fn subst(&mut self, out: &mut String, c: char, prev: char, depth: usize) {
        if c == ')' && depth == 0 {
            self.stack.pop();
            let end = out.len();
            out.push(c);
            self.close_body(end);
            return;
        }
        push_mask(out, c);
        if let Some(ctx) = opener(c, prev) {
            if ctx == Ctx::Subst(0) {
                self.open.push(out.len());
            }
            self.stack.push(ctx);
        } else {
            self.subst_paren(c, prev, depth);
        }
    }

    /// Records the body that closes at `end` when it is the outermost `$( )` on this line.
    fn close_body(&mut self, end: usize) {
        if let Some(start) = self.open.pop() {
            if self.open.is_empty() {
                self.subst_spans.push((start, end));
            }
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
                push_mask(out, c);
                self.open.push(out.len());
                self.stack.push(Ctx::Subst(0));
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

fn diagnostic_for(line_num: usize, start: usize, end: usize) -> Diagnostic {
    Diagnostic::new(
        "SC2015",
        Severity::Info,
        "Note that 'A && B || C' is not if-then-else. C may run when A is true. Use 'if A; then B; else C; fi' for proper conditional logic".to_string(),
        Span::new(line_num, start + 1, line_num, end + 1),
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

    let lines: Vec<&str> = source.lines().collect();
    let (masks, subst_spans) = mask_lines(&lines, &bodies, carry, &mut mask);

    // A chain continued over lines (`a &&` / `b || c`, or a trailing backslash) is one chain (#709).
    // Each logical line is the physical lines joined, so the chain is checked once, on its first line.
    let mut i = 0;
    while i < lines.len() {
        let Some(first) = masks[i].as_ref() else {
            i += 1;
            continue;
        };
        let mut raw = lines[i].to_string();
        let mut masked = first.clone();
        let mut last = i;
        while continues(&masked) && last + 1 < lines.len() {
            let Some(next) = masks[last + 1].as_ref() else {
                break;
            };
            if next.trim_start().starts_with('#') {
                break;
            }
            drop_continuation(&mut raw);
            drop_continuation(&mut masked);
            raw.push(' ');
            masked.push(' ');
            raw.push_str(lines[last + 1]);
            masked.push_str(next);
            last += 1;
        }
        scan_groups(i + 1, &raw, &mask_test_and_arith(&masked), 0, &mut result);
        i = last + 1;
    }

    check_substitutions(&lines, &subst_spans, &mut result);

    result
}

/// Per line: the masked text (`None` for a heredoc body) and its `$( )` body spans.
type MaskedLines = (Vec<Option<String>>, Vec<Vec<(usize, usize)>>);

/// Masks every line in order. Also returns, per line, the `$( )` body spans the masker
/// recorded (#717); a heredoc body yields no masked text and no spans.
fn mask_lines(
    lines: &[&str],
    bodies: &std::collections::HashSet<usize>,
    carry: bool,
    mask: &mut Mask,
) -> MaskedLines {
    let mut masks = Vec::with_capacity(lines.len());
    let mut spans = Vec::with_capacity(lines.len());
    for (idx, line) in lines.iter().enumerate() {
        masks.push(masked_line(mask, line, carry, bodies.contains(&(idx + 1))));
        spans.push(std::mem::take(&mut mask.subst_spans));
    }
    (masks, spans)
}

/// The outer scan sees `$( )` bodies only as masked text, so each body is a command list
/// of its own and is scanned here, with its columns offset into the line (#717).
fn check_substitutions(lines: &[&str], spans: &[Vec<(usize, usize)>], result: &mut LintResult) {
    for (idx, line_spans) in spans.iter().enumerate() {
        for &(start, end) in line_spans {
            let body = &lines[idx][start..end];
            // `$(( ))` is arithmetic, not a command list.
            if body.starts_with('(') {
                continue;
            }
            let masked_body = mask_test_and_arith(&mask_quoted(body));
            // `top` keeps #1011's behaviour: the early return applies to a body (#717).
            check_line(idx + 1, body, &masked_body, true, start, result);
        }
    }
}

/// True when a masked line ends in an operator or an unquoted backslash, so the chain goes on.
fn continues(masked: &str) -> bool {
    let t = masked.trim_end();
    t.ends_with("&&") || t.ends_with("||") || t.ends_with('\\')
}

/// Replaces a trailing unquoted backslash with a space, keeping the byte length.
fn drop_continuation(s: &mut String) {
    let end = s.trim_end().len();
    if s[..end].ends_with('\\') {
        s.replace_range(end - 1..end, " ");
    }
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

/// Index of the `}` that closes the `{` at `open`, counting nested groups.
fn close_brace(chars: &[(usize, char)], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (j, &(_, c)) in chars.iter().enumerate().skip(open) {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(j);
                }
            }
            _ => {}
        }
    }
    None
}

/// Byte ranges `(open, close)` of the outermost `{ ... }` groups in a masked line.
/// A group opens at a `{` that starts a word and is followed by whitespace, so a
/// parameter expansion `${` and a brace expansion `{a,b}` are not groups.
fn brace_groups(masked: &str) -> Vec<(usize, usize)> {
    let chars: Vec<(usize, char)> = masked.char_indices().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let prev = if i == 0 { '\0' } else { chars[i - 1].1 };
        let spaced = chars.get(i + 1).is_some_and(|&(_, n)| n.is_whitespace());
        if chars[i].1 == '{' && starts_word(prev) && spaced {
            if let Some(j) = close_brace(&chars, i) {
                out.push((chars[i].0, chars[j].0));
                i = j + 1;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// Scans a masked line for chains. A `{ ... }` group is one command for the outer
/// chain (#716): its contents are masked there and scanned on their own. `base` is
/// the byte offset of `raw` within the physical line, for the diagnostic columns.
fn scan_groups(line_num: usize, raw: &str, masked: &str, base: usize, result: &mut LintResult) {
    let groups = brace_groups(masked);
    let mut outer = masked.to_string();
    for &(open, close) in &groups {
        outer.replace_range(open + 1..close, &"_".repeat(close - open - 1));
    }
    check_line(line_num, raw, &outer, base == 0, base, result);
    for &(open, close) in &groups {
        let inner = open + 1..close;
        scan_groups(
            line_num,
            &raw[inner.clone()],
            &masked[inner],
            base + open + 1,
            result,
        );
    }
}

/// Scans one masked line for `&& ... || ...` chains that are not exempt.
/// `base` is the byte offset of `line` within its physical line, for diagnostic columns.
/// `top` is true only for the physical line: a brace group's contents start
/// with their own keyword, so the control-flow early return does not apply there.
fn check_line(
    line_num: usize,
    line: &str,
    masked: &str,
    top: bool,
    base: usize,
    result: &mut LintResult,
) {
    let trimmed = line.trim_start();
    // Comments, and proper control flow (if/elif/while), are never chains.
    if top
        && (trimmed.starts_with('#')
            || trimmed.starts_with("if ")
            || trimmed.starts_with("elif ")
            || trimmed.starts_with("while "))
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
            result.add(diagnostic_for(line_num, base + start, base + end));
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
        // #709: a chain continued over two lines is one chain, reported on its first line.
        let joined = check("a &&\n  b || c");
        assert_eq!(
            joined.diagnostics.len(),
            1,
            "joined by &&: {:?}",
            joined.diagnostics
        );
        assert_eq!(joined.diagnostics[0].span.start_line, 1);
        let backslash = check("a && b \\\n  || c");
        assert_eq!(
            backslash.diagnostics.len(),
            1,
            "backslash: {:?}",
            backslash.diagnostics
        );
        assert_eq!(backslash.diagnostics[0].span.start_line, 1);
        let exempt = check("a && b ||\n  echo no");
        assert_eq!(
            exempt.diagnostics.len(),
            0,
            "exempt fallback: {:?}",
            exempt.diagnostics
        );
    }
}
