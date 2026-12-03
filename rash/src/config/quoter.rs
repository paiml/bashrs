//! CONFIG-002: Quote Variable Expansions
//!
//! Detects and fixes unquoted variable expansions that can lead to:
//! - Word splitting
//! - Glob expansion
//! - Injection vulnerabilities
//!
//! Transforms:
//! - `export DIR=$HOME/my projects` → `export DIR="${HOME}/my projects"`
//! - `cd $PROJECT_DIR` → `cd "${PROJECT_DIR}"`
//! - `FILES=$(ls *.txt)` → `FILES="$(ls *.txt)"`

use super::{ConfigIssue, Severity};
use regex::Regex;
use std::collections::HashMap;

/// Pattern to match unquoted variable expansions
/// Matches: $VAR or ${VAR} not already inside quotes
fn create_unquoted_var_pattern() -> Regex {
    // Match $VAR and ${VAR} only. The braced form needs its closing brace, so an
    // operator form such as ${VAR:-word} is not split (#769).
    Regex::new(r"\$\{[A-Za-z_][A-Za-z0-9_]*\}|\$[A-Za-z_][A-Za-z0-9_]*").unwrap()
}

/// Delimiter of a heredoc opened on `line`, and whether it is quoted. A quoted word
/// (`<<'EOF'`, `<<"EOF"`, `<<\EOF`) makes the body literal text (#766). A bare word (`<<EOF`)
/// makes it expand. A bare `<<` on a `((` line is a shift, not a heredoc.
fn heredoc_delimiter(line: &str) -> Option<(String, bool)> {
    let rest = line.split_once("<<")?.1.trim_start_matches('-');
    // A quoted quote-form word runs to its closing quote; any other word runs to whitespace
    // or a shell operator character.
    let (word, quoted) = if let Some(r) = rest.strip_prefix('\\') {
        (word_to_operator(r), true)
    } else if let Some(r) = rest.strip_prefix('\'').or_else(|| rest.strip_prefix('"')) {
        (r[..r.find(['\'', '"'])?].to_string(), true)
    } else if line.contains("((") {
        return None;
    } else {
        (word_to_operator(rest), false)
    };
    (!word.is_empty()).then_some((word, quoted))
}

/// The leading word of `text`, up to whitespace or one of `;&|<>()`.
fn word_to_operator(text: &str) -> String {
    text.split(|c: char| c.is_whitespace() || ";&|<>()".contains(c))
        .next()
        .unwrap_or("")
        .to_string()
}

/// How a line relates to a heredoc body.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum HeredocLine {
    Code,
    QuotedBody,
    UnquotedBody,
}

/// Tracks heredoc bodies. The opener line is code and is still analysed. A quoted body is
/// literal and skipped. An unquoted body expands, so its lines are not run through the
/// quote scan: an apostrophe or `#` there is plain text (#766 follow-up).
fn heredoc_line(line: &str, end: &mut Option<(String, bool)>) -> HeredocLine {
    if let Some((delim, quoted)) = end.clone() {
        if line.trim_start_matches('\t') == delim {
            *end = None;
        }
        return if quoted {
            HeredocLine::QuotedBody
        } else {
            HeredocLine::UnquotedBody
        };
    }
    if !line.trim().starts_with('#') {
        *end = heredoc_delimiter(line);
    }
    HeredocLine::Code
}

/// True when byte `pos` on a heredoc body line is inside double quotes or right after one.
/// Only double quotes count: an apostrophe and a `#` are plain text on a body line, and a
/// backslash escapes the character after it.
fn body_pos_double_quoted(line: &str, pos: usize) -> bool {
    let mut double = false;
    let mut after_quote = false;
    let mut escaped = false;
    for (i, c) in line.char_indices() {
        if i >= pos {
            break;
        }
        after_quote = false;
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == '"' {
            double = !double;
            after_quote = true;
        }
    }
    double || after_quote
}

/// Records the expansions on an unquoted heredoc body line. A match inside double quotes, or
/// one that is arithmetic or special in code, is skipped as on a code line (#957 review).
/// Quote state of the body is not otherwise tracked.
fn unquoted_body_line(
    line: &str,
    line_num: usize,
    var_pattern: &Regex,
    variables: &mut Vec<UnquotedVariable>,
) {
    for mat in var_pattern.find_iter(line) {
        let start = mat.start();
        if body_pos_double_quoted(line, start) || is_special_context(line, start) {
            continue;
        }
        variables.push(UnquotedVariable {
            line: line_num,
            column: mat.start(),
            variable: mat.as_str().to_string(),
            context: line.to_string(),
        });
    }
}

/// Analyze source for unquoted variable expansions
pub fn analyze_unquoted_variables(source: &str) -> Vec<UnquotedVariable> {
    let mut variables = Vec::new();
    let var_pattern = create_unquoted_var_pattern();
    let mut heredoc_end: Option<(String, bool)> = None;

    for (line_num, line) in source.lines().enumerate() {
        let line_num = line_num + 1;

        match heredoc_line(line, &mut heredoc_end) {
            HeredocLine::QuotedBody => continue,
            HeredocLine::UnquotedBody => {
                unquoted_body_line(line, line_num, &var_pattern, &mut variables);
                continue;
            }
            HeredocLine::Code => {}
        }

        // Skip comments and lines without variable expansions
        if line.trim().starts_with('#') || !line.contains('$') {
            continue;
        }

        unquoted_in_line(line, line_num, &var_pattern, &mut variables);
    }

    variables
}

/// Records the unquoted expansions on one line (split out to keep complexity under the gate)
fn unquoted_in_line(
    line: &str,
    line_num: usize,
    var_pattern: &Regex,
    variables: &mut Vec<UnquotedVariable>,
) {
    for cap in var_pattern.captures_iter(line) {
        let var_match = cap.get(0).unwrap();
        let start = var_match.start();

        // Check if already quoted, or in a context where quoting is not needed
        if is_already_quoted(line, start)
            || is_special_context(line, start)
            || in_literal_or_comment(line, start)
        {
            continue;
        }

        variables.push(UnquotedVariable {
            line: line_num,
            column: start,
            variable: var_match.as_str().to_string(),
            context: line.to_string(),
        });
    }
}

/// True when byte `pos` is inside single quotes, or after an unquoted `#` that
/// starts a trailing comment (#765). Double quotes are tracked so a `#` or `'`
/// inside them does not change state. Outside single quotes a backslash escapes
/// the next character, which is skipped and counts as non-blank for the comment
/// test; inside single quotes a backslash is literal text.
fn in_literal_or_comment(line: &str, pos: usize) -> bool {
    let mut scan = QuoteScan::default();
    for (i, c) in line.char_indices() {
        if i >= pos {
            break;
        }
        if scan.feed(c) {
            return true;
        }
    }
    scan.single
}

/// Quote and escape state of a left-to-right scan of one line.
#[derive(Default)]
struct QuoteScan {
    single: bool,
    double: bool,
    escaped: bool,
    prev: Option<char>,
}

impl QuoteScan {
    /// Advances past `c`; true when `c` is a `#` that starts a trailing comment.
    fn feed(&mut self, c: char) -> bool {
        // The character after an escaping backslash is skipped; the pair is non-blank.
        if self.escaped {
            self.escaped = false;
            self.prev = Some('\\');
            return false;
        }
        if c == '\\' && !self.single {
            self.escaped = true;
            self.prev = Some(c);
            return false;
        }
        match c {
            '\'' if !self.double => self.single = !self.single,
            '"' if !self.single => self.double = !self.double,
            '#' if !self.single && !self.double && self.prev.is_none_or(char::is_whitespace) => {
                return true;
            }
            _ => {}
        }
        self.prev = Some(c);
        false
    }
}

/// Check if a variable at position is already quoted: inside a double-quoted string
/// by the same scan as the comment test (#765), or immediately after a `"`.
fn is_already_quoted(line: &str, pos: usize) -> bool {
    let mut scan = QuoteScan::default();
    for (i, c) in line.char_indices() {
        if i >= pos {
            break;
        }
        scan.feed(c);
    }

    // Inside double quotes: an escaped `\"` or a `"` in single quotes does not count
    if scan.double {
        return true;
    }

    // Check if immediately preceded by quote
    if pos > 0 && line.chars().nth(pos - 1) == Some('"') {
        return true;
    }

    false
}

/// Check if variable is in a special context where quoting is not needed
/// True when byte `pos` lies inside a `$(( ... ))` or `(( ... ))` span on `line` (#770).
/// An unterminated span runs to the end of the line.
fn in_arithmetic_span(line: &str, pos: usize) -> bool {
    let mut search = 0;
    while let Some(rel) = line[search..].find("((") {
        let open = search + rel;
        let start = if open > 0 && line.as_bytes()[open - 1] == b'$' {
            open - 1
        } else {
            open
        };
        match line[open + 2..].find("))") {
            Some(rel_close) => {
                let end = open + 2 + rel_close + 2;
                if pos >= start && pos < end {
                    return true;
                }
                search = end;
            }
            None => return pos >= start,
        }
    }
    false
}

fn is_special_context(line: &str, pos: usize) -> bool {
    let line_trimmed = line.trim();

    // In arithmetic context: inside a $(( )) or (( )) span only (#770), not anywhere on the line
    if in_arithmetic_span(line, pos) {
        return true;
    }

    // In array index: arr[$i]
    if pos > 0 && line.chars().nth(pos - 1) == Some('[') {
        return true;
    }

    // After 'export' without assignment (just exporting, not assigning)
    if line_trimmed.starts_with("export ") && !line.contains('=') {
        return true;
    }

    false
}

/// Represents an unquoted variable found in the source
#[derive(Debug, Clone, PartialEq)]
pub struct UnquotedVariable {
    pub line: usize,
    pub column: usize,
    pub variable: String,
    pub context: String,
}

/// Generate CONFIG-002 issues for unquoted variables
pub fn detect_unquoted_variables(variables: &[UnquotedVariable]) -> Vec<ConfigIssue> {
    variables
        .iter()
        .map(|var| ConfigIssue {
            rule_id: "CONFIG-002".to_string(),
            severity: Severity::Warning,
            message: format!(
                "Unquoted variable expansion: '{}' can cause word splitting and glob expansion",
                var.variable
            ),
            line: var.line,
            column: var.column,
            suggestion: Some(format!("Quote the variable: \"{}\"", var.variable)),
        })
        .collect()
}

/// Quote all unquoted variables in source
pub fn quote_variables(source: &str) -> String {
    let variables = analyze_unquoted_variables(source);

    if variables.is_empty() {
        return source.to_string();
    }

    // Build a map of line numbers to variables on that line
    let mut lines_to_fix: HashMap<usize, Vec<&UnquotedVariable>> = HashMap::new();
    for var in &variables {
        lines_to_fix.entry(var.line).or_default().push(var);
    }

    let mut result = Vec::new();

    for (line_num, line) in source.lines().enumerate() {
        let line_num = line_num + 1;

        if let Some(_vars_on_line) = lines_to_fix.get(&line_num) {
            // Check if this is an export/assignment line
            if is_assignment_line(line) {
                // For assignment lines, quote the entire RHS value
                let fixed_line = quote_assignment_line(line);
                result.push(fixed_line);
            } else {
                // For command lines, quote individual variables
                let fixed_line = quote_command_line(line);
                result.push(fixed_line);
            }
        } else {
            result.push(line.to_string());
        }
    }

    result.join("\n")
}

/// True when the line starts with `NAME=`, `export NAME=` or `local NAME=` (#768).
/// A test such as `[ $a = b ]` contains `=` but is a command, not an assignment.
fn is_assignment_line(line: &str) -> bool {
    let t = line.trim();
    let t = t
        .strip_prefix("export ")
        .or_else(|| t.strip_prefix("local "))
        .unwrap_or(t)
        .trim_start();
    let Some(eq) = t.find('=') else {
        return false;
    };
    let name = &t[..eq];
    let mut chars = name.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Quote the RHS of an assignment line
fn quote_assignment_line(line: &str) -> String {
    // Find the = sign
    if let Some(eq_pos) = line.find('=') {
        let lhs = &line[..=eq_pos];
        let rhs = &line[eq_pos + 1..];

        // If RHS already starts and ends with quotes, keep it
        if (rhs.starts_with('"') && rhs.ends_with('"'))
            || (rhs.starts_with('\'') && rhs.ends_with('\''))
        {
            return line.to_string();
        }

        // A trailing comment, a second command or a background `&` is not part of the value.
        // Wrapping the RHS would move it inside the quotes (#767), so the line is left alone.
        if has_unquoted_separator(rhs) {
            return line.to_string();
        }

        // Convert $VAR to ${VAR} in the RHS before quoting
        let rhs_with_braces = add_braces_to_variables(rhs);

        // Quote the entire RHS
        format!("{}\"{}\"", lhs, rhs_with_braces)
    } else {
        line.to_string()
    }
}

/// True when `text` holds a top-level command separator: `;`, `&`, `|`, or a `#` comment that
/// starts a word (#767). A plain space inside a value (`$HOME/my projects`) is not one.
/// Quotes and escapes come from `QuoteScan`. A `$(...)`, `$((...))` or backtick span is
/// tracked by depth, so a separator inside it is not a top-level one (#767 review).
fn has_unquoted_separator(text: &str) -> bool {
    // A leading `=` before the text makes a `#` at its start part of the word.
    let mut scan = QuoteScan {
        prev: Some('='),
        ..QuoteScan::default()
    };
    let mut span = SubstSpan::default();
    for c in text.chars() {
        // Quote state before this character: a paren inside double quotes is text, so it
        // must not change the span depth (#767 review).
        let escaped = scan.escaped;
        let prev = scan.prev;
        let quoted = scan.single || scan.double;
        let top = !escaped && span.is_top() && !quoted;
        let comment = scan.feed(c);
        if top && (comment || matches!(c, ';' | '&' | '|')) {
            return true;
        }
        if !escaped && !quoted {
            span.feed(c, prev);
        }
    }
    false
}

/// Nesting of `$(...)`, `$((...))` and backtick spans on one line (outside single quotes).
/// One open construct on the span stack. Only `Sub` makes a position non-top.
#[derive(Clone, Copy, PartialEq)]
enum Open {
    /// `$(` or `$((`: a command or arithmetic substitution.
    Sub,
    /// A plain `(` nested inside a substitution.
    Paren,
    /// `${`: a parameter expansion. Parentheses in it are text (`${x%(}`), not nesting (#974).
    Param,
}

#[derive(Default)]
struct SubstSpan {
    stack: Vec<Open>,
    backtick: bool,
}

impl SubstSpan {
    /// True when the position is outside every substitution and backtick span.
    fn is_top(&self) -> bool {
        !self.stack.contains(&Open::Sub) && !self.backtick
    }

    /// Advances past `c`; `prev` is the character before it.
    fn feed(&mut self, c: char, prev: Option<char>) {
        let last = self.stack.last().copied();
        match c {
            '`' => self.backtick = !self.backtick,
            // Only `${` opens a parameter expansion; a bare `{` inside one is text.
            '{' if prev == Some('$') => self.stack.push(Open::Param),
            '}' if last == Some(Open::Param) => {
                self.stack.pop();
            }
            '(' if prev == Some('$') => self.stack.push(Open::Sub),
            '(' if matches!(last, Some(Open::Sub | Open::Paren)) => self.stack.push(Open::Paren),
            ')' if matches!(last, Some(Open::Sub | Open::Paren)) => {
                self.stack.pop();
            }
            // A `)` inside an unclosed `${` cannot close the expansion; recover by popping
            // back to the enclosing substitution so it still ends the `$(`.
            ')' if last == Some(Open::Param) && self.stack.contains(&Open::Sub) => {
                while let Some(o) = self.stack.pop() {
                    if o == Open::Sub {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
}

/// Convert $VAR to ${VAR} (add braces if missing)
fn add_braces_to_variables(text: &str) -> String {
    let var_pattern = Regex::new(r"\$([A-Za-z_][A-Za-z0-9_]*)").unwrap();
    // In replacement strings, $ is special, so $$ = literal $, and $1 = capture group 1
    var_pattern.replace_all(text, "$${$1}").to_string()
}

/// Quote variables in a command line
fn quote_command_line(line: &str) -> String {
    let var_pattern = create_unquoted_var_pattern();
    let mut result = line.to_string();

    // Find all variables and quote them
    let matches: Vec<_> = var_pattern.find_iter(line).collect();

    // Replace from right to left to maintain positions
    for mat in matches.iter().rev() {
        let var = mat.as_str();
        let start = mat.start();
        let end = mat.end();

        // Skip if already quoted, literal in single quotes, or in a comment
        if is_already_quoted(line, start) || in_literal_or_comment(line, start) {
            continue;
        }

        // Create quoted version
        let quoted = if var.starts_with("${") {
            format!("\"{}\"", var)
        } else {
            let var_name = var.trim_start_matches('$');
            format!("\"${{{}}}\"", var_name)
        };

        // Replace
        let before = &result[..start];
        let after = &result[end..];
        result = format!("{}{}{}", before, quoted, after);
    }

    result
}

#[cfg(test)]
#[path = "quoter_tests_config_002.rs"]
mod tests_extracted;
