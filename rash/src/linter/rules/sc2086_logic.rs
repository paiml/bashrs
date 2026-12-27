//! SC2086 Pure Logic - Double quote detection
//!
//! Extracted for EXTREME TDD testability.

use regex::Regex;
use std::collections::HashSet;

/// Check if line should be skipped (comments or assignments)
pub fn should_skip_line(line: &str) -> bool {
    // Skip comments
    if line.trim_start().starts_with('#') {
        return true;
    }

    // Skip assignments: keyword form, bare single word, or NAME=value before a space
    if is_keyword_assignment(line) || is_bare_assignment_word(line) || is_prefix_assignment(line) {
        return true;
    }

    false
}

/// `VAR=value rest` where `=` precedes the first space (not a test expression).
fn is_prefix_assignment(line: &str) -> bool {
    if line.contains("if [") || line.contains("[ ") {
        return false;
    }
    match (line.find('='), line.find(' ')) {
        (Some(eq), Some(sp)) => eq < sp,
        _ => false,
    }
}

/// True if the line is a single `NAME=value` word (e.g. `X=$RANDOM`).
fn is_bare_assignment_word(line: &str) -> bool {
    let t = line.trim();
    is_assign_word(t) && !t.contains(char::is_whitespace)
}

/// True if `w` starts with `NAME=`.
fn is_assign_word(w: &str) -> bool {
    w.find('=').is_some_and(|p| is_name(&w[..p]))
}

/// True for a shell variable name.
fn is_name(name: &str) -> bool {
    let mut cs = name.chars();
    cs.next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && cs.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// True if `w` starts with `NAME=`, `NAME+=`, `NAME[sub]=` or `NAME[sub]+=`. Wider than
/// `is_assign_word`, which the per-line rule keeps as it was; this one only decides whether
/// the first word of a continuation line is in command position.
fn is_prefix_assign_word(w: &str) -> bool {
    let Some(p) = w.find('=') else {
        return false;
    };
    let target = w[..p].strip_suffix('+').unwrap_or(&w[..p]);
    match target.split_once('[') {
        Some((name, sub)) => sub.ends_with(']') && is_name(name),
        None => is_name(target),
    }
}

/// True for `local|export|readonly|declare [-flags] NAME=value` lines.
fn is_keyword_assignment(line: &str) -> bool {
    let mut words = line.split_whitespace();
    let kw = matches!(
        words.next(),
        Some("local" | "export" | "readonly" | "declare" | "typeset")
    );
    kw && words
        .find(|w| !w.starts_with('-'))
        .is_some_and(is_assign_word)
}

/// Find the position of $ character before a variable
pub fn find_dollar_position(line: &str, var_start: usize) -> usize {
    line[..var_start].rfind('$').unwrap_or(var_start)
}

/// Calculate end column for variable span, including closing brace if present
pub fn calculate_end_column(line: &str, var_end: usize, is_braced: bool) -> usize {
    if is_braced {
        let after_var = &line[var_end..];
        if let Some(brace_pos) = after_var.find('}') {
            var_end + brace_pos + 2 // +1 for }, +1 for 1-indexing
        } else {
            var_end + 1 // Fallback
        }
    } else {
        var_end + 1 // Simple $VAR case
    }
}

/// Check if variable is in arithmetic context (inside $(( )) or (( )))
/// Issue #107: Also handles C-style for loops, standalone (( )), while/if (( ))
pub fn is_in_arithmetic_context(line: &str, dollar_pos: usize, var_end: usize) -> bool {
    let before = &line[..dollar_pos];
    let after = &line[var_end..];

    // Case 1: Command substitution arithmetic $(( ))
    if before.contains("$((") && after.contains("))") {
        return true;
    }

    // Case 2: Standalone arithmetic (( )) - for loops, while, if, statements
    // Look for (( that is NOT preceded by $ (to distinguish from $(( ))
    if let Some(paren_pos) = before.rfind("((") {
        // Verify it's standalone (( not $((
        let is_standalone = if paren_pos > 0 {
            !before[..paren_pos].ends_with('$')
        } else {
            true
        };

        if is_standalone && after.contains("))") {
            return true;
        }
    }

    false
}

/// F048: Extract C-style for loop variable names from source
/// C-style for loops: for ((i=0; i<n; i++)) define numeric loop variables
/// These variables are always numeric, so SC2086 should not flag them
pub fn get_cstyle_for_loop_vars(source: &str) -> HashSet<String> {
    #[allow(clippy::unwrap_used)] // Compile-time regex
    static CSTYLE_FOR: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
        Regex::new(r"\bfor\s*\(\(\s*([A-Za-z_][A-Za-z0-9_]*)\s*=").unwrap()
    });

    let mut vars = HashSet::new();
    for cap in CSTYLE_FOR.captures_iter(source) {
        if let Some(m) = cap.get(1) {
            vars.insert(m.as_str().to_string());
        }
    }
    vars
}

/// PMAT-654: names assigned only integer literals (`n=1`) anywhere in the file.
/// A name that is also a for/read target, or has any non-literal assignment, is excluded.
pub fn get_integer_literal_vars(source: &str) -> HashSet<String> {
    #[allow(clippy::unwrap_used)] // Compile-time regex
    static ASSIGN: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
        Regex::new(
            r"^(?:export\s+|local\s+|declare\s+(?:-[a-zA-Z]+\s+)?)?([A-Za-z_][A-Za-z0-9_]*)=(\S*)",
        )
        .unwrap()
    });
    #[allow(clippy::unwrap_used)] // Compile-time regex
    static LITERAL: std::sync::LazyLock<Regex> =
        std::sync::LazyLock::new(|| Regex::new(r"^-?[0-9]+$").unwrap());
    #[allow(clippy::unwrap_used)] // Compile-time regex
    static REBIND: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
        Regex::new(r"\b(?:for|read)\s+(?:-[a-zA-Z]+\s+)*([A-Za-z_][A-Za-z0-9_]*)").unwrap()
    });

    let mut literal = HashSet::new();
    let mut other = HashSet::new();
    for line in source.lines() {
        let t = line.trim();
        if t.starts_with('#') {
            continue;
        }
        if let Some(c) = ASSIGN.captures(t) {
            let name = c[1].to_string();
            if LITERAL.is_match(&c[2]) {
                literal.insert(name);
            } else {
                other.insert(name);
            }
        }
        for c in REBIND.captures_iter(t) {
            other.insert(c[1].to_string());
        }
    }
    literal.difference(&other).cloned().collect()
}

/// Issue #105: Check if variable is inside [[ ]] (bash extended test)
/// In [[ ]], word splitting and glob expansion do NOT occur on unquoted variables
/// This is safe: [[ -n $var ]] (no word splitting inside [[ ]])
/// This is NOT safe: [ -n $var ] (word splitting occurs in [ ])
pub fn is_in_double_bracket_context(line: &str, dollar_pos: usize, var_end: usize) -> bool {
    let before = &line[..dollar_pos];
    let after = &line[var_end..];

    // Check for [[ before and ]] after
    // Must be [[ not [ (single bracket still has word splitting)
    if let Some(open_pos) = before.rfind("[[") {
        // Make sure it's not a single bracket by checking the character before
        let is_double = if open_pos > 0 {
            // Check there's no [ immediately before (would be [[[)
            !before[..open_pos].ends_with('[')
        } else {
            true
        };

        if is_double && after.contains("]]") {
            return true;
        }
    }

    false
}

/// Check if variable is immediately surrounded by double quotes (simple or braced)
fn is_immediately_quoted(before_context: &str, after_context: &str) -> bool {
    // Simple case: "$VAR"
    if before_context.ends_with('"') && after_context.starts_with('"') {
        return true;
    }
    // Braced case: "${VAR}"
    if after_context.starts_with('}') {
        if let Some(brace_pos) = after_context.find('}') {
            let after_brace = &after_context[brace_pos + 1..];
            if before_context.ends_with('"') && after_brace.starts_with('"') {
                return true;
            }
        }
    }
    false
}

/// Count unescaped double quotes in a string
fn count_unescaped_quotes(s: &str) -> usize {
    let mut count = 0;
    let mut escaped = false;
    for ch in s.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == '"' {
            count += 1;
        }
    }
    count
}

/// Check if variable is inside a quoted string based on quote parity
fn is_inside_quoted_string(before_context: &str, after_context: &str) -> bool {
    let quote_count = count_unescaped_quotes(before_context);
    if quote_count.is_multiple_of(2) {
        return false;
    }
    // For braced variables, check after the closing brace
    if after_context.starts_with('}') {
        if let Some(brace_pos) = after_context.find('}') {
            return after_context[brace_pos + 1..].contains('"');
        }
    }
    after_context.contains('"')
}

/// Check if variable is already quoted
#[contract("linter-lexer-context-v1", equation = "quoted")]
pub fn is_already_quoted(line: &str, dollar_pos: usize, var_end: usize) -> bool {
    let before_context = &line[..dollar_pos];
    let after_context = &line[var_end..];

    is_immediately_quoted(before_context, after_context)
        || is_inside_quoted_string(before_context, after_context)
}

/// Format variable text for display
pub fn format_var_text(var_name: &str, is_braced: bool) -> String {
    if is_braced {
        format!("${{{}}}", var_name)
    } else {
        format!("${}", var_name)
    }
}

/// Format quoted variable for fix suggestion
pub fn format_quoted_var(var_name: &str, is_braced: bool) -> String {
    format!("\"{}\"", format_var_text(var_name, is_braced))
}

/// Check if line has any arithmetic context markers
pub fn line_has_arithmetic_markers(line: &str) -> bool {
    line.contains("$((") || line.contains("((")
}

/// Unquoted variable info
pub struct UnquotedVar {
    pub var_name: String,
    pub col: usize,
    pub end_col: usize,
    pub is_braced: bool,
}

/// Get the variable pattern regex
#[allow(clippy::unwrap_used)] // Compile-time regex
pub fn get_var_pattern() -> Regex {
    // Positional parameters $1..$9 word-split like any other unquoted expansion (shellcheck 0.8.0 SC2086).
    Regex::new(r#"(?m)(?P<pre>[^"']|^)\$(?:\{(?P<brace>[A-Za-z_][A-Za-z0-9_]*)\}|(?P<simple>[A-Za-z_][A-Za-z0-9_]*|[1-9]))"#).unwrap()
}

/// Whether the expansion at a column of a line is quoted, where the view of the whole file knows
/// (#1457). Elsewhere the quotes on the line are counted.
pub type KnownQuoting = std::collections::HashMap<usize, bool>;

/// True if the variable sits in a context where SC2086 does not apply.
fn is_exempt_context(
    line: &str,
    dollar_pos: usize,
    var_end: usize,
    is_arithmetic: bool,
    known: &KnownQuoting,
) -> bool {
    let quoted = known.get(&(dollar_pos + 1)).copied();
    (is_arithmetic && is_in_arithmetic_context(line, dollar_pos, var_end))
        || quoted.unwrap_or_else(|| is_already_quoted(line, dollar_pos, var_end))
        || is_in_double_bracket_context(line, dollar_pos, var_end)
        || case_subject_range(line).is_some_and(|(s, e)| dollar_pos >= s && dollar_pos < e)
}

/// True if the `$` at `dollar_pos` is a whole word in command-name position: the first word of a
/// simple command (line start, or after `;` `&` `|` `(`, or after a reserved word or `exec` that
/// starts a command), e.g. `$cmd --flag` (bashrs#671), `if x; then $cmd` (bashrs#1291).
/// `prior` is the text of the logical line before this physical line (empty if the line stands
/// alone), or `None` if it is not known.
fn is_command_name_word(
    line: &str,
    dollar_pos: usize,
    var_end: usize,
    is_braced: bool,
    prior: Option<&str>,
) -> bool {
    let before = line[..dollar_pos].trim_end();
    // A `(` opens a subshell only when it is not part of `$(` or `((` (substitution/arithmetic).
    let subshell_open = before
        .strip_suffix('(')
        .is_some_and(|p| !p.ends_with(['$', '(']));
    // In `find . -exec rm {} \; $arg` the `;` is a plain character.
    let escaped = before
        .strip_suffix([';', '&', '|', '('])
        .is_some_and(|p| is_backslash_escaped(p, p.len()));
    let text = format!("{}{}", prior.unwrap_or_default(), &line[..dollar_pos]);
    let pattern = in_pattern(&text);
    let text = mask_quoted(&text);
    // After `IFS=\;` or `x=$(a b)\;`, or on a line whose start is not known, the word may still be
    // a command name.
    let last = split_last_blank_word(trim_blank_end(&text)).1;
    let unsure = escaped && (prior.is_none() || last.contains(['=', ')', '}', ']', '`']));
    let after_operator =
        (!escaped || unsure) && (subshell_open || before.ends_with([';', '&', '|']));
    let starts = !in_redirection_target(&text) && leads_command(&text, prior.is_some());
    let at_command_start =
        before.is_empty() || (!ends_in_redirection(before) && (after_operator || starts));
    let rest = &line[var_end..];
    let after = if is_braced {
        rest.strip_prefix('}')
    } else {
        Some(rest)
    };
    // The word ends at a blank, or at a `;` `&` `|` that ends its command (`$cmd; echo hi`). The
    // first word of a line that may go on with a command is not silenced by the latter.
    let ends_command = !unsure && !pattern && (!before.is_empty() || starts);
    at_command_start
        && after.is_some_and(|a| {
            a.is_empty()
                || a.starts_with(char::is_whitespace)
                || (ends_command && a.starts_with([';', '&', '|']))
        })
}

/// True if `text` ends inside the target of a redirection: `>/tmp/` before `$x` in `>/tmp/$x`.
fn in_redirection_target(text: &str) -> bool {
    let (before, word) = split_last_blank_word(text);
    !word.is_empty()
        && (word.contains(['<', '>'])
            || before.ends_with(['<', '>'])
            || ends_in_redirection(before))
}

/// True if `text` opens an extended glob such as `@(a|b)`, or a `${x:-a;b}` that is not closed
/// before the next one. There `;` `&` `|` may end no command, so they are not taken for an end.
fn in_pattern(text: &str) -> bool {
    ["@(", "!(", "+(", "*(", "?("]
        .iter()
        .any(|p| text.contains(p))
        || text.split("${").skip(1).any(|s| !s.contains('}'))
}

/// `text` with each quoted string and each escaped character replaced by `%`, so `"$cmd" $arg`
/// still has a word before `$arg` and a quoted `;` or `then` is not taken for syntax. `%` is not a
/// name character: `"a"=1` is a command word, not an assignment.
fn mask_quoted(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut quote = Quote::None;
    let mut prev = ' ';
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Quote::Single | Quote::AnsiC, '\'') | (Quote::Double, '"') => quote = Quote::None,
            (Quote::Single, _) => {}
            (_, '\\') => {
                chars.next();
                out.push('%');
            }
            (Quote::None, '\'' | '"') => {
                quote = match c {
                    '"' => Quote::Double,
                    _ if prev == '$' => Quote::AnsiC,
                    _ => Quote::Single,
                };
                out.push('%');
            }
            (Quote::None, _) => out.push(c),
            _ => {}
        }
        prev = c;
    }
    out
}

/// Reserved words, and `exec`, after which the next word is a command name on one line
/// (bashrs#1291).
const LINE_COMMAND_STARTERS: [&str; 10] = [
    "then", "do", "else", "elif", "if", "while", "until", "exec", "{", "!",
];

/// True if `word` is one of `LINE_COMMAND_STARTERS` other than `exec`; `word` is a starter or empty.
fn is_reserved(word: &str) -> bool {
    !word.is_empty() && word != "exec"
}

/// True for a word that goes on with an open clause: none can come after a pipe, so `a | then` is
/// not shell.
fn continues_clause(word: &str) -> bool {
    ["then", "do", "else", "elif"].contains(&word)
}

/// True if the word after `word` is a command name. `exec` runs its next word whatever it is, so
/// with a `plain_word` there (`exec x=1 $arg`, `exec exec $arg`) `$arg` is an argument.
fn runs_next_word(word: &str, plain_word: bool) -> bool {
    LINE_COMMAND_STARTERS.contains(&word) && !(word == "exec" && plain_word)
}

/// True if `text` ends in `>&`, `<&` or `>|`: the word after one is its target.
fn ends_in_redirection(text: &str) -> bool {
    let before = [">&", "<&", ">|"]
        .iter()
        .find_map(|op| text.strip_suffix(op));
    before.is_some_and(|p| !is_backslash_escaped(p, p.len()))
}

/// Whether a command starts right after `text`, if `text` is empty or ends in `;` `&` `|` `(`; `next`
/// is the starter that follows it, or empty. `None` if `text` ends in a word.
fn starts_command(text: &str, next: &str, new_command: bool) -> Option<bool> {
    if text.is_empty() {
        return Some(new_command);
    }
    if ends_in_redirection(text) {
        return Some(false);
    }
    // A subshell or `$(`, but not an array `a=(` or arithmetic `((`.
    if let Some(p) = text.strip_suffix('(') {
        return Some(!p.ends_with(['=', '(']));
    }
    let after_pipe = text.ends_with('|') || text.ends_with("|&");
    (after_pipe || text.ends_with([';', '&'])).then(|| !(after_pipe && continues_clause(next)))
}

/// True if the word after `text` (the bytes before it, quotes masked) is a command
/// name: nothing precedes it, or a `;` `&` `|` ends the command before it, or the last word is one
/// of `LINE_COMMAND_STARTERS` that is itself in command position (`if x; then $cmd`, `exec $cmd`,
/// `x=1 exec $cmd`). In `echo then $cmd` the `then` is an argument, so `$cmd` is one too.
/// `new_command`: a command is known to start at the beginning of `text`.
fn leads_command(text: &str, new_command: bool) -> bool {
    let mut text = trim_blank_end(text);
    // The starter to the right of `text`; empty while that is the variable itself.
    let mut next = "";
    // A run of starters is short; past this many hops the word is judged as an argument, which
    // keeps a long line of repeated keywords from costing a walk per variable.
    for _ in 0..8 {
        let rest = without_prefix_assignments(text);
        let assigned = rest.len() < text.len();
        // In `x=1 then $arg` the `then` is a plain command name, not a reserved word.
        if assigned && is_reserved(next) {
            return false;
        }
        if let Some(starts) = starts_command(rest, next, new_command) {
            return starts;
        }
        let word = match split_last_blank_word(rest).1 {
            w @ ("{" | "!") => w,
            _ => last_word(rest),
        };
        if !runs_next_word(word, assigned || !next.is_empty()) {
            return false;
        }
        next = word;
        text = trim_blank_end(&rest[..rest.len() - word.len()]);
    }
    false
}

/// True if the `$` at `dollar_pos` is escaped by an odd run of backslashes (`\$x` is literal).
fn is_backslash_escaped(line: &str, dollar_pos: usize) -> bool {
    let run = line[..dollar_pos]
        .bytes()
        .rev()
        .take_while(|&b| b == b'\\')
        .count();
    run % 2 == 1
}

/// True if `dollar_pos` lies in the word list of `for NAME in WORDS` (shellcheck does not
/// flag it: the list is split on purpose), outside any command substitution.
fn in_for_in_word_list(line: &str, dollar_pos: usize) -> bool {
    static FOR_IN: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
        Regex::new(r"^\s*for\s+\w+\s+in\s+(?P<list>[^;]*)").expect("valid regex")
    });
    let Some(list) = FOR_IN.captures(line).and_then(|c| c.name("list")) else {
        return false;
    };
    if dollar_pos < list.start() || dollar_pos >= list.end() {
        return false;
    }
    let before = &line[list.start()..dollar_pos];
    !(before.contains("$(") || before.contains('`'))
}

/// Byte range of the subject word(s) of a `case SUBJECT in` on this line, if any.
/// shellcheck does not flag SC2086 there: a case subject is neither split nor globbed.
fn case_subject_range(line: &str) -> Option<(usize, usize)> {
    let trimmed = line.trim_start();
    let rest = trimmed.strip_prefix("case")?;
    if !rest.starts_with([' ', '\t']) {
        return None;
    }
    let start = line.len() - rest.len();
    let end = start + rest.find(" in")?;
    Some((start, end))
}

/// True if the 1-based column `col` starts the first word of `line`.
fn is_first_word(line: &str, col: usize) -> bool {
    line.get(..col.saturating_sub(1))
        .is_some_and(|before| before.trim_matches(is_blank).is_empty())
}

/// Quoting at a point in the script, carried from one physical line to the next.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Quote {
    #[default]
    None,
    Single,
    Double,
    AnsiC,
}

/// Scan one physical line that starts in `state`, where `prev` is the byte before it in the
/// logical line (a space when the line starts a new one).
///
/// Returns the quoting at the end of the line and whether the line ends in a backslash-newline
/// that joins the next line. A backslash is literal in `'...'`, and one in a comment or at the
/// end of `$'...'` joins nothing.
fn scan_line(line: &str, mut state: Quote, mut prev: u8) -> (Quote, bool) {
    let mut bytes = line.bytes();
    while let Some(b) = bytes.next() {
        match (state, b) {
            (Quote::Single | Quote::AnsiC, b'\'') | (Quote::Double, b'"') => state = Quote::None,
            (Quote::Single, _) => {}
            (Quote::AnsiC, b'\\') => {
                bytes.next();
            }
            (_, b'\\') => {
                if bytes.next().is_none() {
                    return (state, true);
                }
            }
            (Quote::None, b'\'') if prev == b'$' => state = Quote::AnsiC,
            (Quote::None, b'\'') => state = Quote::Single,
            (Quote::None, b'"') => state = Quote::Double,
            (Quote::None, b'#') if matches!(prev, b' ' | b'\t' | b';' | b'&' | b'|' | b'(') => {
                return (Quote::None, false);
            }
            _ => {}
        }
        prev = b;
    }
    (state, false)
}

/// Find unquoted variables in a line that starts a command
pub fn find_unquoted_vars(
    line: &str,
    pattern: &Regex,
    cstyle_vars: &HashSet<String>,
) -> Vec<UnquotedVar> {
    find_unquoted_vars_in(line, pattern, cstyle_vars, Some(""), &KnownQuoting::new())
}

/// Find unquoted variables in a line that may go on with the one before it; `prior`: see
/// `is_command_name_word`.
fn find_unquoted_vars_in(
    line: &str,
    pattern: &Regex,
    cstyle_vars: &HashSet<String>,
    prior: Option<&str>,
    known: &KnownQuoting,
) -> Vec<UnquotedVar> {
    let mut result = Vec::new();
    let is_skipped = should_skip_line(line);
    if is_skipped && !known.values().any(|quoted| !quoted) {
        return result;
    }
    let is_arithmetic = line_has_arithmetic_markers(line);

    // Resume the scan just past each `$` (not past the whole match): the pattern's `pre` group
    // consumes the byte before `$`, so a match that ends in a name char (`$1` in `$1$foo`) would
    // otherwise swallow the `pre` byte that the next `$` needs.
    let mut from = 0;
    while let Some(cap) = pattern.captures_at(line, from) {
        let var_capture = match cap.name("brace").or_else(|| cap.name("simple")) {
            Some(v) => v,
            None => break,
        };
        let var_name = var_capture.as_str();
        let dollar_pos = find_dollar_position(line, var_capture.start());
        from = dollar_pos + 1;
        let col = dollar_pos + 1;
        let is_braced = cap.name("brace").is_some();
        let end_col = calculate_end_column(line, var_capture.end(), is_braced);

        let var_end = var_capture.end();
        if is_backslash_escaped(line, dollar_pos) || in_for_in_word_list(line, dollar_pos) {
            continue;
        }
        // An argument, says the view of the whole file, whatever the line looks like.
        let is_argument = known.get(&col) == Some(&false);
        if is_skipped && !is_argument {
            continue;
        }
        if is_exempt_context(line, dollar_pos, var_end, is_arithmetic, known)
            || (!is_argument && is_command_name_word(line, dollar_pos, var_end, is_braced, prior))
            || cstyle_vars.contains(var_name)
        {
            continue;
        }

        result.push(UnquotedVar {
            var_name: var_name.to_string(),
            col,
            end_col,
            is_braced,
        });
    }
    result
}

#[cfg(test)]
#[path = "sc2086_logic_tests.rs"]
mod tests;

/// Words after which the next word is a command name, not an argument.
const COMMAND_STARTERS: [&str; 13] = [
    "then", "do", "else", "elif", "if", "while", "until", "time", "in", "coproc", "exec",
    "command", "builtin",
];

/// Command starters after which `time` is an ordinary command name (shellcheck judges the word
/// after `command time -p` and `exec time -p`; it does not after `builtin time -p`).
const TIME_IS_A_COMMAND_AFTER: [&str; 2] = ["command", "exec"];

/// Bytes that end a command or open a group, so the word after one is a command name.
const COMMAND_BREAKS: [char; 7] = [';', '&', '|', '(', ')', '{', '!'];

/// `text` without what stands inside `'...'` and `"..."`; a string left open drops the rest.
fn without_strings(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut quote = None;
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(q), _) if c == q => quote = None,
            (Some('\''), _) => {}
            (_, '\\') => {
                chars.next();
            }
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(c),
            (None, _) => out.push(c),
        }
    }
    out
}

/// The last `open` in `text` has no `close` after it: a `[[ ]]` or `(( ))` is still open, and
/// inside one there is no word splitting. The caller passes text without its strings, so a
/// `]]` inside quotes closes nothing.
fn is_open(text: &str, open: &str, close: &str) -> bool {
    text.rfind(open)
        .is_some_and(|at| !text[at + open.len()..].contains(close))
}

/// Command substitutions open at a point in the script, with the quoting inside them, carried
/// from line to line. A `"` inside `$( )` starts a new string, so each level keeps its own
/// quoting; nothing is judged while a substitution is open.
#[derive(Clone, Copy, Default)]
struct Nest {
    /// Open `$(` and, inside one, plain `(`.
    depth: u32,
    /// Bit `n` is the double-quote state that level `n` was opened in.
    outer_double: u64,
    /// Open `${`: a `#` inside one is an operator or a word, never a comment.
    brace: u32,
    backtick: bool,
    single: bool,
    double: bool,
}

impl Nest {
    /// Levels past this are not told apart: their quoting is not remembered, and the
    /// substitution stays open until the depth comes back down.
    ///
    /// Limit: `$'a\'b'` is read as a plain single-quoted string, so the quote state is wrong
    /// from there until a later line brings the count of `'` back to even, which may be many
    /// lines on. That can hide findings; no case is known where it adds one.
    const MAX_DEPTH: u32 = 63;

    fn is_open(self) -> bool {
        self.depth > 0 || self.backtick
    }

    fn open(&mut self) {
        if self.depth < Self::MAX_DEPTH {
            self.outer_double |= u64::from(self.double) << self.depth;
            self.double = false;
        }
        self.depth = self.depth.saturating_add(1);
    }

    fn close(&mut self) {
        self.depth -= 1;
        if self.depth < Self::MAX_DEPTH {
            self.double = self.outer_double >> self.depth & 1 == 1;
            self.outer_double &= !(1 << self.depth);
        }
    }

    /// The state after `line`.
    fn after(mut self, line: &str) -> Self {
        let mut prev = b' ';
        let mut bytes = line.bytes();
        while let Some(b) = bytes.next() {
            if b == b'\\' && !self.single {
                bytes.next();
            } else if self.starts_comment(b, prev) {
                break;
            } else {
                self.step(b, prev);
            }
            prev = b;
        }
        self
    }

    /// A comment starts after a blank inside `$( )` too, but not inside a quote or `${ }`.
    fn starts_comment(self, b: u8, prev: u8) -> bool {
        b == b'#' && !self.single && !self.double && self.brace == 0 && matches!(prev, b' ' | b'\t')
    }

    /// One byte that is neither a backslash escape nor the start of a comment.
    fn step(&mut self, b: u8, prev: u8) {
        match b {
            b'\'' if !self.double => self.single = !self.single,
            _ if self.single => {}
            b'"' => self.double = !self.double,
            b'`' => self.backtick = !self.backtick,
            _ => self.nest(b, prev),
        }
    }

    /// One byte outside single quotes that may open or close `${ }` or `$( )`.
    fn nest(&mut self, b: u8, prev: u8) {
        match b {
            b'{' if prev == b'$' => self.brace = self.brace.saturating_add(1),
            b'}' if self.brace > 0 => self.brace -= 1,
            b'(' if prev == b'$' || (self.depth > 0 && !self.double) => self.open(),
            b')' if self.depth > 0 && !self.double => self.close(),
            _ => {}
        }
    }
}

/// The characters that separate words: bash and dash split on space and tab
/// (newline ends the command). U+00A0, U+3000 and the like are word characters.
fn is_blank(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n')
}

fn trim_blank_end(text: &str) -> &str {
    text.trim_end_matches(is_blank)
}

/// The word after `joined` (the logical line so far) can be judged as an argument.
///
/// False where it may be a command name (after `;`, `&`, `|`, `(`, `)`, `{`, `!` or a reserved
/// word, glued to one of those bytes or not: `;then` is `; then`) and where a command
/// substitution is open or was used, because quoting inside `$( )` and backticks is not
/// tracked here. False means no finding is added.
fn is_argument_position(joined: &str) -> bool {
    let before = trim_blank_end(joined);
    if before.is_empty() || before.contains("$(") || before.contains('`') {
        return false;
    }
    let bare = without_strings(before);
    if before.ends_with(COMMAND_BREAKS) || is_open(&bare, "[[", "]]") || is_open(&bare, "((", "))")
    {
        return false;
    }
    // `NAME=value` words alone are prefix assignments: the word after them is the command
    // name, as it would be without them.
    let command = without_prefix_assignments(&bare);
    if command.is_empty() || command.ends_with(COMMAND_BREAKS) {
        return false;
    }
    !COMMAND_STARTERS.contains(&last_word(command))
}

/// The last word of `text`, split on blanks and command breaks.
fn last_word(text: &str) -> &str {
    text.rsplit(|c: char| is_blank(c) || COMMAND_BREAKS.contains(&c))
        .next()
        .unwrap_or(text)
}

/// True for a redirection with its target attached: `>f`, `>>f`, `<f`, `2>f`.
fn is_redirection_word(w: &str) -> bool {
    let op = w.trim_start_matches(|c: char| c.is_ascii_digit());
    let target = op.trim_start_matches(['<', '>']);
    target.len() < op.len() && !target.is_empty()
}

/// `text` without the `NAME=value` words and `>file` redirections it ends with, and without a
/// `-p` that follows `time`: the word after any of these is still the command name.
fn without_prefix_assignments(text: &str) -> &str {
    let mut rest = trim_blank_end(text);
    if let Some(timed) = through_reserved_time(rest) {
        return timed;
    }
    loop {
        if let Some(shorter) = without_last_redirection(rest) {
            rest = shorter;
            continue;
        }
        let word = last_word(rest);
        let before = trim_blank_end(&rest[..rest.len() - word.len()]);
        let operator = last_word(before);
        if is_redirection_operator(operator) && !word.is_empty() {
            // `> file`: the operator and its target are two words.
            rest = trim_blank_end(&before[..before.len() - operator.len()]);
        } else if is_prefix_assign_word(word) || is_redirection_word(word) {
            rest = before;
        } else {
            return rest;
        }
    }
}

/// `text` up to and including `time` if it ends in `time -p` and that `time` is the reserved
/// word, which it is only in command position: in `nice time -p` it is an argument of `nice`.
fn through_reserved_time(text: &str) -> Option<&str> {
    let timed = trim_blank_end(text.strip_suffix(" -p")?);
    let head = timed.strip_suffix("time")?;
    if last_word(timed) != "time" {
        return None;
    }
    let command = without_prefix_assignments(head);
    // After `command` and `exec` the word `time` is looked up as a command, not reserved.
    let starter = last_word(command);
    let reserved = command.is_empty()
        || command.ends_with(COMMAND_BREAKS)
        || (COMMAND_STARTERS.contains(&starter) && !TIME_IS_A_COMMAND_AFTER.contains(&starter));
    reserved.then_some(timed)
}

/// `text` without the redirection it ends with, if its last blank-separated word is one
/// (`>f`, `2>&1`, `&>f`, `>|f`, `<<<x`) or is the target of one (`> f`, `&> f`). The `&` and
/// `|` in these belong to the operator and do not end the command.
fn without_last_redirection(text: &str) -> Option<&str> {
    let (before, word) = split_last_blank_word(text);
    if redirection_target(word).is_some_and(|t| !t.is_empty()) {
        return Some(before);
    }
    let (earlier, operator) = split_last_blank_word(before);
    (!word.is_empty() && redirection_target(operator) == Some("")).then_some(earlier)
}

/// `text` split before its last blank-separated word; the first part has no trailing blanks.
fn split_last_blank_word(text: &str) -> (&str, &str) {
    // Blanks are one byte each (see `is_blank`), so `at` is always a character boundary.
    let at = text
        .char_indices()
        .rev()
        .find(|(_, c)| is_blank(*c))
        .map_or(0, |(i, c)| i + c.len_utf8());
    (trim_blank_end(&text[..at]), &text[at..])
}

/// What follows the operator if `w` starts with a redirection operator: optional fd digits or
/// `&`, one or more of `<` `>`, then an optional `|`. `None` if `w` is not a redirection.
fn redirection_target(w: &str) -> Option<&str> {
    let op = w.trim_start_matches(|c: char| c.is_ascii_digit());
    let op = op.strip_prefix('&').unwrap_or(op);
    let target = op.trim_start_matches(['<', '>']);
    (target.len() < op.len()).then(|| target.strip_prefix('|').unwrap_or(target))
}

/// True for a redirection operator that stands alone: `>`, `>>`, `<`, `2>`.
fn is_redirection_operator(w: &str) -> bool {
    let op = w.trim_start_matches(|c: char| c.is_ascii_digit());
    !op.is_empty() && op.chars().all(|c| c == '<' || c == '>')
}

/// Longest joined logical line that is kept. Past it the first word of a continuation line is
/// not judged, so a file of nothing but continuation lines costs linear time.
const MAX_JOINED: usize = 4096;

/// Physical lines joined by backslash-newline, so the first word of a continuation line is
/// judged in its logical line (bashrs#1259).
#[derive(Default)]
pub struct LogicalLines {
    /// The logical line so far, without the continuation backslashes.
    joined: String,
    /// Quoting at the end of the previous physical line.
    quote: Quote,
    /// The previous physical line joins this one.
    continued: bool,
    /// The logical line began inside a string or touches an open command substitution, or
    /// outgrew `MAX_JOINED`: its text is not kept.
    unjudged: bool,
    /// Command substitutions open at the end of the previous physical line.
    nest: Nest,
    /// Last byte of the previous physical line of this logical line, kept even when its
    /// text is not: it decides whether a leading `#` starts a comment.
    last: u8,
}

impl LogicalLines {
    /// Unquoted variables of the next physical `line`, with columns on that line.
    ///
    /// Read alone, the first word of a continuation line looks like a command name. Where the
    /// line starts outside any string, the joined text says whether that word is an argument;
    /// if it is, the finding is added. Findings of the line read alone are never removed.
    /// A heredoc body line (`heredoc_body`) is text: it joins nothing and changes no quoting.
    pub fn unquoted_vars(
        &mut self,
        line: &str,
        heredoc_body: bool,
        pattern: &Regex,
        cstyle_vars: &HashSet<String>,
        known: &KnownQuoting,
    ) -> Vec<UnquotedVar> {
        let prior = match (self.continued, self.unjudged) {
            (false, _) => Some(""),
            (true, false) => Some(self.joined.as_str()),
            (true, true) => None,
        };
        let mut found = find_unquoted_vars_in(line, pattern, cstyle_vars, prior, known);
        if heredoc_body {
            return found;
        }
        let start = self.quote;
        let judged = self.continued
            && !self.unjudged
            && start == Quote::None
            && is_argument_position(&self.joined);
        if judged && !found.iter().any(|uv| is_first_word(line, uv.col)) {
            found.splice(0..0, self.first_word(line, pattern, cstyle_vars));
        }
        self.advance(line, start);
        found
    }

    /// The first word of `line` as an unquoted variable of the joined logical line, if it is one.
    fn first_word(
        &self,
        line: &str,
        pattern: &Regex,
        cstyle_vars: &HashSet<String>,
    ) -> Option<UnquotedVar> {
        if !line.trim_start_matches(is_blank).starts_with('$') {
            return None;
        }
        let offset = self.joined.len();
        let logical = format!("{}{line}", self.joined);
        let mut uv = find_unquoted_vars(&logical, pattern, cstyle_vars)
            .into_iter()
            .find(|uv| uv.col > offset && is_first_word(line, uv.col - offset))?;
        uv.col -= offset;
        uv.end_col -= offset;
        Some(uv)
    }

    /// Take `line`, which started in `start`, into the state for the next line.
    fn advance(&mut self, line: &str, start: Quote) {
        let prev = if self.continued { self.last } else { b' ' };
        let (end, continues) = scan_line(line, start, prev);
        let nested = self.nest.is_open();
        self.nest = self.nest.after(line);
        self.quote = end;
        if !continues {
            self.joined.clear();
            self.continued = false;
            self.unjudged = false;
            return;
        }
        let body = line.strip_suffix('\\').unwrap_or(line);
        self.last = body.as_bytes().last().copied().unwrap_or(prev);
        self.unjudged |= !self.continued && start != Quote::None;
        self.unjudged |= nested || self.nest.is_open();
        self.unjudged |= self.joined.len() + body.len() > MAX_JOINED;
        if self.unjudged {
            self.joined.clear();
        } else {
            self.joined.push_str(body);
        }
        self.continued = true;
    }
}
