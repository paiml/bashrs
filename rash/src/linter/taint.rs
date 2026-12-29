//! Intra-file taint analysis for the path-safety rules (SEC010, SEC014).
//!
//! # Why this exists (GH-227)
//!
//! SEC010 used to fire whenever a line contained a `$` and any of a dozen
//! generic substrings (`DIR`, `FILE`, `PATH`, `NAME`, …) appeared **anywhere**
//! on that line. `mkdir -p "$OUT_DIR"` was an `Error` even when `OUT_DIR` had
//! been assigned a string literal three lines above — the substring `DIR`
//! matched, and there was no dataflow of any kind. SEC014 had no dataflow
//! either. Meanwhile a *real* inline `case` guard did not clear the finding,
//! and a function *named* `validate_path` whose body was `:` did.
//!
//! This module supplies the missing precondition: a path finding is reported
//! only when the path expression can actually be influenced by input from
//! outside the script.
//!
//! # Scope
//!
//! Deliberately bounded: ONE file, ONE ordered pass over physical lines, no
//! fixpoint, no worklist, no path sensitivity. Guard and validator recognition
//! are two bounded pre-passes. See `KNOWN LIMITATIONS` at the bottom.

use crate::linter::case_guard::checked_names;
use crate::linter::shell_words::{Script, ScriptCommand, ShellWord, WordRole, WRAPPER_COMMANDS};
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

/// Maximum number of lines scanned looking for a guard block's closer.
const GUARD_BLOCK_CAP: usize = 60;

/// Maximum number of lines scanned for a function body.
const FUNCTION_BODY_CAP: usize = 200;

/// Environment variables whose value the script owner controls, or that cannot
/// carry a traversal payload in practice. Superset of SEC010's old
/// `SAFE_VAR_PATTERNS` (issue #73).
const SAFE_ENV_VARS: &[&str] = &[
    "PWD",
    "OLDPWD",
    "HOME",
    "TMPDIR",
    "PATH",
    "SHELL",
    "TERM",
    "LANG",
    "LC_ALL",
    "USER",
    "LOGNAME",
    "HOSTNAME",
    "UID",
    "EUID",
    "PPID",
    "SHLVL",
    "LINENO",
    "RANDOM",
    "SECONDS",
    "IFS",
    "BASH_SOURCE",
    "BASH_VERSION",
    "FUNCNAME",
    "PS1",
];

/// Shell metadata expansions that carry no attacker-controlled payload.
const SHELL_META: &[&str] = &["#", "?", "$", "!", "-"];

/// Expansions that are, by construction, filled from outside the script.
const EXTERNAL_SPECIALS: &[&str] = &["OPTARG", "REPLY"];

/// Single-character expansions we are willing to lex as a name.
const SPECIAL_CHARS: &[u8] = b"@*#?$!-";

/// Commands whose stdout is data fetched from outside the machine.
const EXTERNAL_DATA_CMDS: &[&str] = &[
    "curl", "wget", "nc", "ncat", "ssh", "scp", "git", "aws", "gcloud", "kubectl", "jq",
];

pub(crate) fn is_external_cmd_name(name: &str) -> bool {
    EXTERNAL_DATA_CMDS.contains(&name)
}

/// Commands that write external input straight into shell variables.
const READ_COMMANDS: &[&str] = &["read", "readarray", "mapfile"];

/// `read` options that consume the following token as their argument.
const READ_OPTS_WITH_ARG: &[&str] = &["-p", "-d", "-n", "-N", "-t", "-u", "-i"];

/// Characters that end one statement and begin the next.
const STATEMENT_SEPARATORS: &[char] = &[';', '&', '|', '\n', '(', ')', '{', '}'];

/// Words that may introduce a statement without being its command.
const STATEMENT_KEYWORDS: &[&str] = &["if", "then", "do", "while", "until", "time", "!"];

/// Keywords that open a conditional or loop body.
const BLOCK_OPENERS: &[&str] = &["if", "case", "while", "until", "for"];

/// Keywords that close one.
const BLOCK_CLOSERS: &[&str] = &["fi", "esac", "done"];

/// How much external influence a value may carry.
///
/// Ordered: `Clean < Ambient < External`. Propagation takes the maximum.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum TaintKind {
    /// Transitively derived from string literals only, or sanitised by a
    /// dominating guard.
    #[default]
    Clean,
    /// Never assigned in this file: an environment variable, or one set by a
    /// `source`d file. Real but *unproven* external influence.
    Ambient,
    /// Definitely external: positional parameters, `$@`/`$*`, `read`,
    /// `getopts`/`$OPTARG`, `$REPLY`, network command substitution.
    External,
}

/// Result of the taint pass: for every variable, the ordered list of line
/// indices at which its taint changed.
#[derive(Debug, Clone, Default)]
pub struct TaintMap {
    /// `var -> [(effective_from_line_idx, kind)]`, sorted by line index.
    changes: HashMap<String, Vec<(usize, TaintKind)>>,
    /// 0-based indices of lines that belong to a function definition.
    in_function: HashSet<usize>,
    /// 0-based lines that begin inside an open single/double quote from an earlier line.
    quoted_start: Vec<bool>,
}

impl TaintMap {
    /// Taint of `var` as line `line_idx` (0-based) executes.
    pub fn var_taint(&self, line_idx: usize, var: &str) -> TaintKind {
        match self.recorded(line_idx, var) {
            Some(kind) => kind,
            None => contextual_intrinsic(var, self.in_function.contains(&line_idx)),
        }
    }

    /// Highest taint among every variable expansion appearing in `line`.
    ///
    /// `Clean` means nothing on this line can be externally influenced.
    pub fn line_taint(&self, line_idx: usize, line: &str) -> TaintKind {
        let names = if self.quoted_start.get(line_idx).copied().unwrap_or(false) {
            raw_var_names(line)
        } else {
            var_names(line)
        };
        names
            .into_iter()
            .map(|name| {
                // GH-359: an assignment earlier on this same line (`local d=…;
                // mkdir "$d"`) already governs the later use, so read the
                // taint as it stands after the line, not before it.
                let at = if assigns_on_line(line, &name) {
                    line_idx + 1
                } else {
                    line_idx
                };
                self.var_taint(at, &name)
            })
            .max()
            .unwrap_or_default()
    }

    /// Highest taint among the variables interpolated into a slash-separated
    /// path fragment — SEC014's shape, e.g. `"/data/$X/$Y"`.
    pub fn path_taint(&self, line_idx: usize, args: &str) -> TaintKind {
        args.split('/')
            .filter(|part| part.contains('$'))
            .flat_map(var_names)
            .map(|name| self.var_taint(line_idx, &name))
            .max()
            .unwrap_or_default()
    }

    fn recorded(&self, line_idx: usize, var: &str) -> Option<TaintKind> {
        let history = self.changes.get(var)?;
        let pos = history.partition_point(|(from, _)| *from <= line_idx);
        history.get(pos.checked_sub(1)?).map(|(_, kind)| *kind)
    }
}

/// Whether `line` contains `name=` as an assignment (not `==`, not a suffix of
/// a longer name) ahead of a later use of `$name`.
fn assigns_on_line(line: &str, name: &str) -> bool {
    let bytes = line.as_bytes();
    let pat = format!("{name}=");
    let mut from = 0;
    while let Some(rel) = line.get(from..).and_then(|t| t.find(&pat)) {
        let pos = from + rel;
        let end = pos + pat.len();
        let boundary = pos == 0 || !is_name_byte(bytes[pos - 1]);
        if boundary && bytes.get(end) != Some(&b'=') {
            return true;
        }
        from = end;
    }
    false
}

/// Mutable state carried down the file by [`analyze`].
#[derive(Debug, Default)]
struct Ctx {
    current: HashMap<String, TaintKind>,
    changes: HashMap<String, Vec<(usize, TaintKind)>>,
    /// `var -> conditional construct its last assignment sat in`. Two
    /// assignments merge only when they are branches of the *same* construct.
    blocks: HashMap<String, Option<usize>>,
    /// Whether the line currently being applied sits in a function body.
    in_function: bool,
}

impl Ctx {
    /// Record that `name` has taint `kind` from line `from` onward.
    fn set(&mut self, name: String, kind: TaintKind, from: usize) {
        if self.current.get(&name) == Some(&kind) {
            return;
        }
        self.current.insert(name.clone(), kind);
        self.changes.entry(name).or_default().push((from, kind));
    }

    fn get(&self, name: &str) -> TaintKind {
        match self.current.get(name) {
            Some(kind) => *kind,
            None => contextual_intrinsic(name, self.in_function),
        }
    }
}

/// Run the taint pass over a whole script.
///
/// One ordered pass over the physical lines, plus three bounded pre-passes
/// (heredoc regions, function bodies, guards). Total and panic-free.
pub fn analyze(source: &str) -> TaintMap {
    let lines: Vec<&str> = source.lines().collect();
    let heredoc_body = crate::linter::heredoc::quoted_heredoc_lines(source);
    let in_function = function_body_lines(&lines);
    let validators = collect_validator_functions(&lines);
    let script = Script::new(source);
    let mut untaints = guard_untaints(&lines, &in_function);
    for (idx, name) in checked_names(&script) {
        // `$1` in a function is another `$1`.
        let is_parameter = positional_taint(&name).is_some();
        let is_used = |l: &usize| lines.get(*l).is_some_and(|l| var_names(l).contains(&name));
        if !(is_parameter && in_function.iter().any(is_used)) {
            untaints.entry(idx).or_default().push(name);
        }
    }
    let blocks = block_ids(&lines, &heredoc_body);
    let quoted_start = line_starts_quoted(source);

    let mut ctx = Ctx::default();
    let mut open_array: Option<String> = None;
    for (idx, line) in lines.iter().enumerate() {
        if heredoc_body.contains(&(idx + 1)) || line.trim_start().starts_with('#') {
            continue;
        }
        ctx.in_function = in_function.contains(&idx);
        let sq = quoted_start.get(idx).copied().unwrap_or(false);
        let blk = blocks.get(idx).copied().flatten();
        let has_later_rparen = lines
            .get(idx + 1..)
            .is_some_and(|rest| rest.iter().any(|l| l.contains(')')));
        apply_line_or_array(
            &mut ctx,
            &script,
            line,
            idx + 1,
            blk,
            sq,
            has_later_rparen,
            &mut open_array,
        );
        apply_validator_call(&mut ctx, line, &validators, idx + 1);
        apply_untaints(&mut ctx, untaints.get(&idx), idx + 1);
        apply_parameter_change(&mut ctx, line, idx + 1);
    }

    TaintMap {
        changes: ctx.changes,
        in_function,
        quoted_start,
    }
}

fn apply_validator_call(
    ctx: &mut Ctx,
    line: &str,
    validators: &HashSet<String>,
    from: usize,
) -> bool {
    match validator_call_var(line, validators) {
        Some(var) => {
            ctx.set(var, TaintKind::Clean, from);
            true
        }
        None => false,
    }
}

/// `shift` and `set --` put a new value into `$1`: a check of the old one proves nothing.
fn apply_parameter_change(ctx: &mut Ctx, line: &str, from: usize) {
    let code = code_only(line);
    let changes = |s: &str| matches!(command_word(s), Some(("shift" | "set", _)));
    if !statements(&code).any(changes) {
        return;
    }
    // In `shift; cp "$1" x` it counts for this line too.
    let code = bare_code(line);
    let mut behind = statements(&code).skip_while(|s| !changes(s)).skip(1);
    let is_used = behind.any(|s| s.contains('$'));
    let from = if is_used { from - 1 } else { from };
    let checked: Vec<String> = ctx.current.keys().cloned().collect();
    for name in checked {
        if let Some(kind) = positional_taint(&name) {
            ctx.set(name, kind, from);
        }
    }
}

fn apply_untaints(ctx: &mut Ctx, vars: Option<&Vec<String>>, from: usize) {
    for var in vars.into_iter().flatten() {
        ctx.set(var.clone(), TaintKind::Clean, from);
    }
}

// ---------------------------------------------------------------------------
// taint of a single reference
// ---------------------------------------------------------------------------

/// Taint of a name the file never assigns, at a point that may be inside a
/// function body.
///
/// A function's `$1` comes from its *caller*, which this pass does not resolve.
/// Calling it `External` would be a claim we cannot support — and, with graded
/// severity, would break builds on a guess. It is downgraded to `Ambient`.
fn contextual_intrinsic(name: &str, in_function: bool) -> TaintKind {
    let kind = intrinsic_taint(name);
    if in_function && kind == TaintKind::External && positional_taint(name).is_some() {
        return TaintKind::Ambient;
    }
    kind
}

/// Taint of a name that the file never assigns.
fn intrinsic_taint(name: &str) -> TaintKind {
    if let Some(kind) = positional_taint(name) {
        return kind;
    }
    if SHELL_META.contains(&name) {
        return TaintKind::Clean;
    }
    if EXTERNAL_SPECIALS.contains(&name) || name.starts_with('!') {
        // `${!x}` is indirect expansion: unresolvable, so assume the worst.
        return TaintKind::External;
    }
    if is_safe_env_var(name) {
        return TaintKind::Clean;
    }
    TaintKind::Ambient
}

fn positional_taint(name: &str) -> Option<TaintKind> {
    if name == "@" || name == "*" {
        return Some(TaintKind::External);
    }
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if name == "0" {
        return Some(TaintKind::Clean);
    }
    Some(TaintKind::External)
}

fn is_safe_env_var(name: &str) -> bool {
    name.starts_with("XDG_") || SAFE_ENV_VARS.contains(&name)
}

// ---------------------------------------------------------------------------
// lexing variable expansions
// ---------------------------------------------------------------------------

/// Every variable name expanded in `text`, ignoring quoting (unquoted raw scan).
pub(crate) fn raw_var_names(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'$' {
            i += 1;
            continue;
        }
        match read_var_at(bytes, i) {
            Some((name, next)) => {
                out.push(name);
                i = if bytes.get(i + 1) == Some(&b'{') {
                    i + 2
                } else {
                    next
                };
            }
            None => i += 1,
        }
    }
    out
}

fn has_complex_braced_expansion(text: &str) -> bool {
    let mut rest = text;
    while let Some(pos) = rest.find("${") {
        rest = &rest[pos + 2..];
        let Some((body, after)) = rest.split_once('}') else {
            return true;
        };
        if body.is_empty() || !body.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            return true;
        }
        rest = after;
    }
    false
}

fn step_quote_state(
    bytes: &[u8],
    i: usize,
    sq: &mut bool,
    dq: &mut bool,
    sub: &mut Vec<bool>,
) -> Option<usize> {
    match (*sq, *dq, bytes[i]) {
        (true, _, c) => {
            *sq = c != b'\'';
            Some(i + 1)
        }
        (false, _, b'\\') if i + 1 < bytes.len() => Some(i + 2),
        (false, false, b'\'') => {
            *sq = true;
            Some(i + 1)
        }
        (false, _, b'"') => {
            *dq = !*dq;
            Some(i + 1)
        }
        (false, _, b'$') if bytes[i..].starts_with(b"$(") => {
            sub.push(*dq);
            *dq = false;
            Some(i + 2)
        }
        (false, false, b'(') => {
            sub.push(false);
            Some(i + 1)
        }
        (false, false, b')') => {
            if let Some(p) = sub.pop() {
                *dq = p;
            }
            Some(i + 1)
        }
        _ => None,
    }
}

fn is_heredoc_delim_end(b: Option<&u8>) -> bool {
    b.is_none_or(|c| {
        c.is_ascii_whitespace() || matches!(c, b';' | b'|' | b'&' | b'>' | b'<' | b'#')
    })
}

fn is_simple_heredoc_opener(after_ltlt: &str) -> bool {
    let s = after_ltlt
        .strip_prefix('-')
        .unwrap_or(after_ltlt)
        .trim_start_matches([' ', '\t']);
    let bytes = s.as_bytes();
    match bytes.first() {
        Some(&q @ (b'\'' | b'"')) => {
            let Some(close) = bytes[1..].iter().position(|&b| b == q) else {
                return false;
            };
            let has_dq_escape = q == b'"' && bytes[1..=close].contains(&b'\\');
            close > 0 && !has_dq_escape && is_heredoc_delim_end(bytes.get(close + 2))
        }
        Some(_) => {
            let start = usize::from(bytes[0] == b'\\');
            let Some(&first) = bytes.get(start) else {
                return false;
            };
            if !(first.is_ascii_alphabetic() || first == b'_') {
                return false;
            }
            let mut end = start + 1;
            while bytes
                .get(end)
                .is_some_and(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
            {
                end += 1;
            }
            is_heredoc_delim_end(bytes.get(end))
        }
        None => false,
    }
}

fn has_risky_heredoc_line(
    line: &str,
    next_heredoc: Option<crate::linter::quoting::HeredocLine>,
) -> bool {
    let no_hs = line.replace("<<<", "");
    let Some(pos) = no_hs.find("<<") else {
        return false;
    };
    no_hs[pos + 2..].contains("<<")
        || next_heredoc.is_some_and(|h| h == crate::linter::quoting::HeredocLine::None)
        || !is_simple_heredoc_opener(&no_hs[pos + 2..])
}

fn line_starts_quoted(source: &str) -> Vec<bool> {
    let regions = crate::linter::quoting::QuotedRegions::analyze(source);
    let unclosed = regions.unclosed_from();
    let unterm_q = regions
        .unterminated_quote()
        .map(|u| u.line.saturating_sub(1));
    let mut risky_prev = false;
    source
        .lines()
        .enumerate()
        .map(|(idx, line)| {
            let l = regions.layout().get(idx);
            let open_here = l.is_some_and(|l| l.open_construct);
            let res = risky_prev
                || open_here
                || unclosed.is_some_and(|u| idx >= u)
                || unterm_q.is_some_and(|u| idx >= u);
            let unparsed_heredoc =
                has_risky_heredoc_line(line, regions.layout().get(idx + 1).map(|n| n.heredoc));
            let line_continues = line.trim_end_matches('\r').ends_with('\\');
            if (line.contains("${") && line.contains('\''))
                || line.contains("=~")
                || line.contains('`')
                || line.trim_end_matches('\r').ends_with("$\\")
                || ((line.contains("$(") || open_here)
                    && (word_pos(line, "case").is_some()
                        || line.contains("esac")
                        || line.contains("[[")
                        || line_continues))
                || word_pos(line, "coproc").is_some()
                || unparsed_heredoc
            {
                risky_prev = true;
            }
            res
        })
        .collect()
}

fn needs_raw_var_fallback(text: &str) -> bool {
    text.trim_start().starts_with('\'')
        || text.contains("$'")
        || text.contains("=~")
        || text.contains("[[")
        || has_complex_braced_expansion(text)
        || text.contains('`')
        || word_pos(text, "case").is_some()
        || word_pos(text, "eval").is_some()
        || word_pos(text, "trap").is_some()
}

/// Every variable name expanded in `text`, in order of appearance.
pub(crate) fn var_names(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    if needs_raw_var_fallback(text) {
        return raw_var_names(text);
    }
    let mut out = Vec::new();
    let mut i = 0;
    let (mut sq, mut dq, mut sub) = (false, false, Vec::new());
    while i < bytes.len() {
        if let Some(next) = step_quote_state(bytes, i, &mut sq, &mut dq, &mut sub) {
            i = next;
            continue;
        }
        if bytes[i] == b'$' {
            if let Some((name, next)) = read_var_at(bytes, i) {
                out.push(name);
                i = next;
                continue;
            }
        }
        i += 1;
    }
    if sq || dq || !sub.is_empty() {
        return raw_var_names(text);
    }
    out
}

/// Read the expansion starting at `i` (which must be a `$`).
fn read_var_at(bytes: &[u8], i: usize) -> Option<(String, usize)> {
    let start = i + 1;
    match bytes.get(start) {
        None => None,
        Some(b'{') => read_braced(bytes, start + 1),
        Some(b'(') => None,
        Some(_) => read_plain(bytes, start),
    }
}

fn read_plain(bytes: &[u8], start: usize) -> Option<(String, usize)> {
    let first = *bytes.get(start)?;
    if first.is_ascii_digit() {
        let end = scan_while(bytes, start, |b| b.is_ascii_digit());
        return Some((slice_string(bytes, start, end), end));
    }
    if first.is_ascii_alphabetic() || first == b'_' {
        let end = scan_while(bytes, start, is_name_byte);
        return Some((slice_string(bytes, start, end), end));
    }
    if SPECIAL_CHARS.contains(&first) {
        return Some((slice_string(bytes, start, start + 1), start + 1));
    }
    None
}

/// Read a `${…}` expansion; `start` is the byte after the `{`.
fn read_braced(bytes: &[u8], start: usize) -> Option<(String, usize)> {
    let close = scan_while(bytes, start, |b| b != b'}');
    if close >= bytes.len() {
        return None;
    }
    let name = brace_name(&slice_string(bytes, start, close))?;
    Some((name, close + 1))
}

/// Extract the variable name from the inside of a `${…}` expansion.
fn brace_name(inner: &str) -> Option<String> {
    let indirect = inner.starts_with('!');
    let body = inner.trim_start_matches(['!', '#']);
    let name: String = body
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    if name.is_empty() {
        return None;
    }
    if indirect {
        return Some(format!("!{name}"));
    }
    Some(name)
}

fn scan_while(bytes: &[u8], start: usize, pred: impl Fn(u8) -> bool) -> usize {
    let mut end = start;
    while end < bytes.len() && pred(bytes[end]) {
        end += 1;
    }
    end
}

fn slice_string(bytes: &[u8], start: usize, end: usize) -> String {
    String::from_utf8_lossy(&bytes[start..end]).into_owned()
}

fn is_name_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn is_valid_name(word: &str) -> bool {
    let mut chars = word.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

// ---------------------------------------------------------------------------
// code / literal / comment separation
//
// GH-227 regression: matching a control keyword against the raw text of a line
// makes the *mention* of that keyword — in an `echo`, in a comment, in a `trap`
// string — indistinguishable from running it. Everything that decides whether a
// guard rejects its input therefore looks at code only.
// ---------------------------------------------------------------------------

/// `text` with comments dropped and every string literal blanked.
fn code_only(text: &str) -> String {
    scan_text(text, true)
}

/// `text` with comments dropped, literals intact — for pattern matching, where
/// the *contents* of `*".."*` are the thing being looked for.
fn bare_code(text: &str) -> String {
    scan_text(text, false)
}

/// Quoting is resolved one physical line at a time, matching the rest of this
/// pass; an unbalanced quote cannot then swallow the remainder of a block.
fn scan_text(text: &str, blank_literals: bool) -> String {
    text.split('\n')
        .map(|line| scan_line(line, blank_literals))
        .collect::<Vec<_>>()
        .join("\n")
}

fn scan_line(line: &str, blank_literals: bool) -> String {
    let mut out = String::with_capacity(line.len());
    let mut quote: Option<char> = None;
    for c in line.chars() {
        match quote {
            Some(q) => quote = scan_in_quote(&mut out, c, q, blank_literals),
            None => {
                if !scan_in_code(&mut out, c, &mut quote, blank_literals) {
                    break;
                }
            }
        }
    }
    out
}

/// Consume one character inside a literal; returns the quote state after it.
fn scan_in_quote(out: &mut String, c: char, quote: char, blank: bool) -> Option<char> {
    if c == quote {
        out.push(if blank { '\u{1}' } else { c });
        return None;
    }
    if !blank {
        out.push(c);
    }
    Some(quote)
}

/// Consume one character outside a literal; returns false when a comment starts
/// and the rest of the line is dropped.
fn scan_in_code(out: &mut String, c: char, quote: &mut Option<char>, blank: bool) -> bool {
    if c == '#' && starts_word(out) {
        return false;
    }
    if c == '"' || c == '\'' {
        *quote = Some(c);
        if !blank {
            out.push(c);
        }
        return true;
    }
    out.push(c);
    true
}

fn starts_word(out: &str) -> bool {
    match out.chars().last() {
        None => true,
        Some(c) => c.is_whitespace(),
    }
}

/// The statements of a chunk of code, in order.
fn statements(code: &str) -> std::str::Split<'_, &'static [char]> {
    code.split(STATEMENT_SEPARATORS)
}

/// The command word of a statement and its first argument.
fn command_word(stmt: &str) -> Option<(&str, Option<&str>)> {
    let mut words = stmt
        .split_whitespace()
        .skip_while(|w| STATEMENT_KEYWORDS.contains(w));
    Some((words.next()?, words.next()))
}

/// The first word of every statement in `code` that is one of `words`.
fn count_keywords(code: &str, words: &[&str]) -> usize {
    statements(code)
        .filter_map(|stmt| stmt.split_whitespace().next())
        .filter(|word| words.contains(word))
        .count()
}

// ---------------------------------------------------------------------------
// statement recognisers
// ---------------------------------------------------------------------------

fn apply_external_only_assignments(
    ctx: &mut Ctx,
    script: &Script<'_>,
    line: &str,
    from: usize,
    starts_quoted: bool,
) {
    let mut scratch = Ctx {
        current: ctx.current.clone(),
        in_function: ctx.in_function,
        ..Ctx::default()
    };
    apply_read(&mut scratch, script, line, from, None, starts_quoted);
    apply_param_assigns(&mut scratch, line, from);
    apply_for_loop(&mut scratch, line, from);
    apply_assignment(&mut scratch, line, from, None, starts_quoted);
    for (name, kind) in scratch.current {
        if kind == TaintKind::External {
            ctx.set(name, TaintKind::External, from);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_line_or_array(
    ctx: &mut Ctx,
    script: &Script<'_>,
    line: &str,
    from: usize,
    block: Option<usize>,
    starts_quoted: bool,
    has_later_rparen: bool,
    open_array: &mut Option<String>,
) {
    if let Some(arr_name) = open_array.clone() {
        let (body, tail) = split_array_close(line);
        let fresh = compute_rhs_fresh(ctx, body, starts_quoted);
        let merged = ctx.get(&arr_name).max(fresh);
        ctx.set(arr_name, merged, from);
        apply_external_only_assignments(ctx, script, body, from, starts_quoted);
        if let Some(rest) = tail {
            *open_array = None;
            if !rest.trim().is_empty() {
                apply_line(ctx, script, rest, from, block, starts_quoted);
                *open_array = (!starts_quoted && has_later_rparen && !rest.contains("=~"))
                    .then(|| opened_array_var(rest))
                    .flatten();
            }
        }
        return;
    }
    apply_line(ctx, script, line, from, block, starts_quoted);
    *open_array = (!starts_quoted && has_later_rparen && !line.contains("=~"))
        .then(|| opened_array_var(line))
        .flatten();
}

fn split_array_close(line: &str) -> (&str, Option<&str>) {
    let bytes = line.as_bytes();
    let mut scan = StmtScan::default();
    let mut i = 0;
    while i < bytes.len() {
        let (top, next) = scan.step(bytes, i);
        if top && bytes[i] == b')' {
            return (
                line.get(..i).unwrap_or(line),
                Some(line.get(i + 1..).unwrap_or("")),
            );
        }
        if top && bytes[i] == b'#' && (i == 0 || bytes[i - 1].is_ascii_whitespace()) {
            return (line.get(..i).unwrap_or(line), None);
        }
        i = next;
    }
    (line, None)
}

fn opened_array_var_stmt(stmt: &str) -> Option<String> {
    let words = split_statement_words(stmt);
    let mut in_declarer = false;
    let mut seen_assign = false;
    let mut skip_redir_target = false;
    let mut last_open: Option<String> = None;
    for &w in strip_case_header(&words) {
        match classify_assign_word(w, &mut in_declarer, seen_assign, &mut skip_redir_target) {
            AssignWordAction::Skip => {}
            AssignWordAction::Stop => break,
            AssignWordAction::Assign((name, rhs, _)) => {
                seen_assign = true;
                let bytes = rhs.as_bytes();
                if bytes.first() == Some(&b'(')
                    && crate::linter::shell_words::find_close_simple(bytes, 0, b'(', b')')
                        == bytes.len()
                {
                    last_open = Some(name);
                }
            }
        }
    }
    last_open
}

fn opened_array_var(line: &str) -> Option<String> {
    let mut cur = line;
    let mut last_open: Option<String> = None;
    while !cur.is_empty() {
        let stmt = first_statement(cur);
        if let Some(name) = opened_array_var_stmt(stmt) {
            last_open = Some(name);
        }
        cur = next_statement_tail(cur);
    }
    last_open
}

fn parse_param_assign_at(rest: &str) -> Option<(&str, &str)> {
    let bytes = rest.as_bytes();
    let mut end = 0;
    while end < bytes.len() && is_name_byte(bytes[end]) {
        end += 1;
    }
    if end == 0 || bytes[0].is_ascii_digit() {
        return None;
    }
    let name = &rest[..end];
    let mut after = &rest[end..];
    if let Some(sub) = after.strip_prefix('[') {
        let close = sub.find(']')?;
        after = &sub[close + 1..];
    }
    let rhs_all = after
        .strip_prefix(":=")
        .or_else(|| after.strip_prefix('=').filter(|r| !r.starts_with('=')))?;
    let rhs = rhs_all.split_once('}').map_or(rhs_all, |(r, _)| r);
    Some((name, rhs))
}

fn apply_param_assigns(ctx: &mut Ctx, line: &str, from: usize) {
    let mut cur = line;
    while let Some(pos) = cur.find("${") {
        let after = &cur[pos + 2..];
        if let Some((name, rhs)) = parse_param_assign_at(after) {
            if compute_rhs_fresh(ctx, rhs, true) == TaintKind::External {
                ctx.set(name.to_string(), TaintKind::External, from);
            }
        }
        cur = after;
    }
}

fn apply_line(
    ctx: &mut Ctx,
    script: &Script<'_>,
    line: &str,
    from: usize,
    block: Option<usize>,
    starts_quoted: bool,
) {
    apply_read(ctx, script, line, from, block, starts_quoted);
    apply_param_assigns(ctx, line, from);
    let had_for = apply_for_loop(ctx, line, from);
    if had_for && !line.contains([';', '&', '|']) {
        return;
    }
    apply_assignment(ctx, line, from, block, starts_quoted);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StmtQuote {
    Single,
    Double,
    Ansi,
}

#[derive(Default)]
struct StmtScan {
    quote: Option<StmtQuote>,
    escaped: bool,
}

impl StmtScan {
    fn step(&mut self, bytes: &[u8], i: usize) -> (bool, usize) {
        let b = bytes[i];
        if self.escaped {
            self.escaped = false;
            return (false, i + 1);
        }
        match self.quote {
            Some(StmtQuote::Single) => {
                if b == b'\'' {
                    self.quote = None;
                }
                (false, i + 1)
            }
            Some(StmtQuote::Ansi) => {
                if b == b'\\' {
                    self.escaped = true;
                } else if b == b'\'' {
                    self.quote = None;
                }
                (false, i + 1)
            }
            Some(StmtQuote::Double) => self.step_double(bytes, i, b),
            None => self.step_bare(bytes, i, b),
        }
    }

    fn step_double(&mut self, bytes: &[u8], i: usize, b: u8) -> (bool, usize) {
        if b == b'\\' {
            self.escaped = true;
            return (false, i + 1);
        }
        if b == b'"' {
            self.quote = None;
            return (false, i + 1);
        }
        if b == b'$' && bytes.get(i + 1) == Some(&b'(') {
            let end = crate::linter::shell_words::find_close_paren(bytes, i + 1);
            return (false, end.saturating_add(1).min(bytes.len()));
        }
        if b == b'$' && bytes.get(i + 1) == Some(&b'{') {
            let end = crate::linter::shell_words::find_close_brace_pub(bytes, i + 1, true);
            return (false, end.saturating_add(1).min(bytes.len()));
        }
        if b == b'`' {
            let end = crate::linter::shell_words::skip_backtick_pub(bytes, i);
            return (false, end.min(bytes.len()));
        }
        (false, i + 1)
    }

    fn step_bare(&mut self, bytes: &[u8], i: usize, b: u8) -> (bool, usize) {
        match b {
            b'\\' => {
                self.escaped = true;
                (false, i + 1)
            }
            b'$' if bytes.get(i + 1) == Some(&b'\'') => {
                self.quote = Some(StmtQuote::Ansi);
                (false, i + 2)
            }
            b'$' if bytes.get(i + 1) == Some(&b'(') => {
                let end = crate::linter::shell_words::find_close_paren(bytes, i + 1);
                (false, end.saturating_add(1).min(bytes.len()))
            }
            b'$' if bytes.get(i + 1) == Some(&b'{') => {
                let end = crate::linter::shell_words::find_close_brace_pub(bytes, i + 1, false);
                (false, end.saturating_add(1).min(bytes.len()))
            }
            b'`' => {
                let end = crate::linter::shell_words::skip_backtick_pub(bytes, i);
                (false, end.min(bytes.len()))
            }
            b'(' => {
                let end = crate::linter::shell_words::find_close_simple(bytes, i, b'(', b')');
                (false, end.saturating_add(1).min(bytes.len()))
            }
            b'\'' => {
                self.quote = Some(StmtQuote::Single);
                (false, i + 1)
            }
            b'"' => {
                self.quote = Some(StmtQuote::Double);
                (false, i + 1)
            }
            _ => (true, i + 1),
        }
    }
}

/// GH-359: the value of an assignment ends at the first unquoted `;`, `&` or
/// `|` outside any `$( )`; the rest of the line is other commands whose
/// variables must not leak into the assigned value.
fn first_statement(rhs: &str) -> &str {
    let bytes = rhs.as_bytes();
    let mut scan = StmtScan::default();
    let mut i = 0;
    while i < bytes.len() {
        let (top, next) = scan.step(bytes, i);
        if top
            && (matches!(bytes[i], b';' | b'&' | b'|')
                || (bytes[i] == b'#' && (i == 0 || bytes[i - 1].is_ascii_whitespace())))
        {
            return rhs.get(..i).unwrap_or(rhs);
        }
        i = next;
    }
    rhs
}

fn next_statement_tail(s: &str) -> &str {
    let first = first_statement(s);
    if first.len() >= s.len() || s.as_bytes().get(first.len()) == Some(&b'#') {
        return "";
    }
    s[first.len()..].trim_start_matches([';', '&', '|', ' ', '\t'])
}

fn split_statement_words(stmt: &str) -> Vec<&str> {
    let bytes = stmt.as_bytes();
    let mut scan = StmtScan::default();
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    let mut i = 0;
    while i < bytes.len() {
        let (top, next) = scan.step(bytes, i);
        if top && matches!(bytes[i], b' ' | b'\t') {
            if let Some(s) = start.take() {
                if let Some(w) = stmt.get(s..i) {
                    out.push(w);
                }
            }
        } else if top && bytes[i] == b')' {
            let s = start.take().unwrap_or(i);
            if let Some(w) = stmt.get(s..=i) {
                out.push(w);
            }
        } else if start.is_none() {
            start = Some(i);
        }
        i = next;
    }
    if let Some(s) = start {
        if let Some(w) = stmt.get(s..) {
            out.push(w);
        }
    }
    out
}

fn split_word_assignment(word: &str) -> Option<(String, &str, bool)> {
    let eq = word.find('=')?;
    if word.as_bytes().get(eq + 1) == Some(&b'=') {
        return None;
    }
    let raw_lhs = &word[..eq];
    let rhs = &word[eq + 1..];
    let (lhs_no_plus, is_append) = match raw_lhs.strip_suffix('+') {
        Some(l) => (l, true),
        None => (raw_lhs, false),
    };
    let (name, is_elem) = if let Some(br) = lhs_no_plus.find('[') {
        if !lhs_no_plus.ends_with(']') {
            return None;
        }
        (&lhs_no_plus[..br], true)
    } else {
        (lhs_no_plus, false)
    };
    is_valid_name(name).then(|| (name.to_string(), rhs, is_append || is_elem))
}

fn compute_rhs_fresh(ctx: &Ctx, rhs: &str, starts_quoted: bool) -> TaintKind {
    if is_sanitizer_rhs(rhs) {
        TaintKind::Clean
    } else if starts_quoted {
        raw_var_names(rhs)
            .into_iter()
            .map(|n| ctx.get(&n))
            .max()
            .unwrap_or_default()
            .max(cmd_sub_taint(rhs))
    } else {
        rhs_taint(ctx, rhs)
    }
}

fn record_word_assignment(
    ctx: &mut Ctx,
    (name, rhs, is_merge): (String, &str, bool),
    full_line: &str,
    from: usize,
    block: Option<usize>,
    starts_quoted: bool,
) {
    let fresh = compute_rhs_fresh(ctx, rhs, starts_quoted);
    let kind = if is_merge {
        ctx.get(&name).max(fresh)
    } else if block.is_some() || assignment_is_guarded(full_line, &name) {
        merged_kind(ctx, &name, fresh, block)
    } else {
        fresh
    };
    ctx.blocks.insert(name.clone(), block);
    ctx.set(name, kind, from);
}

enum AssignWordAction<'a> {
    Skip,
    Stop,
    Assign((String, &'a str, bool)),
}

fn is_assign_head_skip(w: &str) -> bool {
    STATEMENT_KEYWORDS.contains(&w)
        || matches!(
            w,
            "else" | "elif" | "{" | "(" | "!" | "command" | "builtin" | "-p"
        )
        || (w.ends_with(')') && !w.ends_with("\\)") && (!w.contains('=') || !w.contains('(')))
}

fn strip_fd_prefix(w: &str) -> &str {
    if let Some(rest) = w.strip_prefix('{') {
        if let Some((name, after)) = rest.split_once('}') {
            if is_valid_name(name) {
                return after;
            }
        }
    }
    let trimmed = w.trim_start_matches(|c: char| c.is_ascii_digit());
    trimmed.strip_prefix('&').unwrap_or(trimmed)
}

fn redir_word_needs_target(w: &str) -> Option<bool> {
    let trimmed = strip_fd_prefix(w);
    if !trimmed.starts_with(['>', '<']) {
        return None;
    }
    Some(matches!(
        trimmed,
        ">" | ">>" | ">|" | ">&" | "<" | "<>" | "<&" | "<<<" | "<<" | "<<-"
    ))
}

fn is_declarer_word(w: &str) -> bool {
    matches!(w, "export" | "local" | "readonly" | "declare" | "typeset")
}

fn try_skip_assign_prefix(
    w: &str,
    at_head: bool,
    in_declarer: &mut bool,
    skip_redir_target: &mut bool,
) -> Option<AssignWordAction<'static>> {
    if w.is_empty() || (at_head && is_assign_head_skip(w)) {
        return Some(AssignWordAction::Skip);
    }
    if at_head && matches!(w, "for" | "select") {
        return Some(AssignWordAction::Stop);
    }
    if *in_declarer {
        return w.starts_with('-').then_some(AssignWordAction::Skip);
    }
    if let Some(needs_target) = redir_word_needs_target(w) {
        *skip_redir_target = needs_target;
        return Some(AssignWordAction::Skip);
    }
    if is_declarer_word(w) {
        *in_declarer = true;
        return Some(AssignWordAction::Skip);
    }
    matches!(w, "command" | "builtin" | "-p" | "--").then_some(AssignWordAction::Skip)
}

fn classify_assign_word<'a>(
    raw_w: &'a str,
    in_declarer: &mut bool,
    seen_assign: bool,
    skip_redir_target: &mut bool,
) -> AssignWordAction<'a> {
    if *skip_redir_target {
        *skip_redir_target = false;
        return AssignWordAction::Skip;
    }
    let at_head = !seen_assign && !*in_declarer;
    let w = if at_head {
        raw_w.trim_start_matches(['(', '{'])
    } else {
        raw_w
    };
    if let Some(action) = try_skip_assign_prefix(w, at_head, in_declarer, skip_redir_target) {
        return action;
    }
    match split_word_assignment(w) {
        Some(parsed) => AssignWordAction::Assign(parsed),
        None if *in_declarer => AssignWordAction::Skip,
        None => AssignWordAction::Stop,
    }
}

fn strip_case_header<'a, 'b>(words: &'a [&'b str]) -> &'a [&'b str] {
    let Some(first) = words
        .iter()
        .position(|w| !is_assign_head_skip(w.trim_start_matches(['(', '{'])))
    else {
        return words;
    };
    if words[first].trim_start_matches(['(', '{']) != "case" {
        return words;
    }
    let Some(in_rel) = words[first + 1..].iter().position(|&w| w == "in") else {
        return words;
    };
    let after_in = first + 1 + in_rel + 1;
    words[after_in..]
        .iter()
        .position(|w| w.ends_with(')'))
        .map_or(words, |rel| &words[after_in + rel + 1..])
}

fn is_stmt_head_ignorable(w: &str) -> bool {
    w.is_empty() || is_assign_head_skip(w) || w == "--" || split_word_assignment(w).is_some()
}

fn stmt_head_cmd(words: &[&str]) -> Option<String> {
    let mut skip_target = false;
    for &raw_w in strip_case_header(words) {
        if skip_target {
            skip_target = false;
            continue;
        }
        let w = raw_w.trim_start_matches(['(', '{']);
        if is_stmt_head_ignorable(w) {
            continue;
        }
        if let Some(needs_target) = redir_word_needs_target(w) {
            skip_target = needs_target;
            continue;
        }
        return Some(w.replace(['\'', '"', '\\'], ""));
    }
    None
}

fn fallback_split_assignment(ctx: &mut Ctx, stmt: &str, from: usize, starts_quoted: bool) -> bool {
    let Some((name, rhs)) = split_assignment(stmt) else {
        return false;
    };
    if compute_rhs_fresh(ctx, rhs, starts_quoted) == TaintKind::External {
        ctx.set(name, TaintKind::External, from);
        return true;
    }
    false
}

fn apply_single_assignment(
    ctx: &mut Ctx,
    stmt: &str,
    full_line: &str,
    from: usize,
    block: Option<usize>,
    starts_quoted: bool,
) -> bool {
    let words = split_statement_words(stmt);
    let mut in_declarer = false;
    let mut seen_assign = false;
    let mut stopped_early = false;
    let mut skip_redir_target = false;
    for &raw_w in strip_case_header(&words) {
        match classify_assign_word(raw_w, &mut in_declarer, seen_assign, &mut skip_redir_target) {
            AssignWordAction::Skip => {}
            AssignWordAction::Stop => {
                stopped_early = true;
                break;
            }
            AssignWordAction::Assign(parsed) => {
                record_word_assignment(ctx, parsed, full_line, from, block, starts_quoted);
                seen_assign = true;
            }
        }
    }
    if (!seen_assign || stopped_early)
        && !matches!(
            stmt_head_cmd(&words).as_deref(),
            Some("for" | "select" | "read" | "readarray" | "mapfile")
        )
        && fallback_split_assignment(ctx, stmt, from, starts_quoted)
    {
        return true;
    }
    seen_assign
}

fn raw_assign_name_end(bytes: &[u8], eq: usize) -> usize {
    let eq = if eq > 0 && bytes[eq - 1] == b'+' {
        eq - 1
    } else {
        eq
    };
    if eq > 0 && bytes[eq - 1] == b']' {
        bytes[..eq].iter().rposition(|&b| b == b'[').unwrap_or(eq)
    } else {
        eq
    }
}

fn apply_raw_external_assignments(ctx: &mut Ctx, line: &str, from: usize) {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'=' {
            i += 1;
            continue;
        }
        if bytes.get(i + 1) == Some(&b'=') {
            i += 2;
            continue;
        }
        if let Some(name) = name_before(bytes, raw_assign_name_end(bytes, i)) {
            let rest = line.get(i + 1..).unwrap_or("");
            let seg = if rest.contains("$(") {
                rest
            } else {
                rest.split([';', '&', '|']).next().unwrap_or(rest)
            };
            if compute_rhs_fresh(ctx, seg, true) == TaintKind::External {
                ctx.set(name, TaintKind::External, from);
            }
        }
        i += 1;
    }
}

fn apply_assignment(
    ctx: &mut Ctx,
    line: &str,
    from: usize,
    block: Option<usize>,
    starts_quoted: bool,
) -> bool {
    let mut cur = line;
    let mut any = false;
    while !cur.is_empty() {
        let stmt = first_statement(cur);
        if apply_single_assignment(ctx, stmt, line, from, block, starts_quoted) {
            any = true;
        }
        cur = next_statement_tail(cur);
    }
    if starts_quoted {
        apply_raw_external_assignments(ctx, line, from);
    }
    any
}

/// Merge a conditional assignment with the taint the variable already carries,
/// so that the verdict no longer depends on which branch was written last
/// (GH-227: `if …; then P="$1"; else P=/default; fi` lost the taint entirely,
/// and swapping the branches brought it back).
///
/// Two conditions keep the merge honest:
///
/// * the file must have assigned the variable before — a *first* assignment
///   inside an `if` is judged on its own value, or `if …; then D="build"; fi`
///   would become `Ambient` and re-create the false positives GH-227 removed;
/// * the earlier assignment must belong to the same construct, so a reset at
///   the top of a loop body does not inherit a stale value from an unrelated
///   function.
fn merged_kind(ctx: &Ctx, name: &str, fresh: TaintKind, block: Option<usize>) -> TaintKind {
    match ctx.current.get(name) {
        Some(prior) if ctx.blocks.get(name) == Some(&block) => fresh.max(*prior),
        _ => fresh,
    }
}

/// An assignment reached only through `&&`/`||` runs conditionally too.
fn assignment_is_guarded(line: &str, name: &str) -> bool {
    let code = code_only(line);
    let head = match word_pos(&code, name) {
        Some(pos) => code.get(..pos).unwrap_or(""),
        None => code.as_str(),
    };
    head.contains("&&") || head.contains("||")
}

/// For every line, the index of the outermost conditional or loop it sits
/// inside — `None` at top level.
///
/// Heredoc bodies are data, and are not allowed to unbalance the nesting count.
fn block_ids(lines: &[&str], heredoc_body: &HashSet<usize>) -> Vec<Option<usize>> {
    let mut out = Vec::with_capacity(lines.len());
    let mut open: Option<usize> = None;
    let mut depth: usize = 0;
    for (idx, line) in lines.iter().enumerate() {
        if heredoc_body.contains(&(idx + 1)) {
            out.push(open);
            continue;
        }
        let code = code_only(line);
        let opens = count_keywords(&code, BLOCK_OPENERS);
        if open.is_none() && opens > 0 {
            open = Some(idx);
        }
        out.push(open);
        depth = (depth + opens).saturating_sub(count_keywords(&code, BLOCK_CLOSERS));
        if depth == 0 {
            open = None;
        }
    }
    out
}

const ASSIGN_DELIMS: &[u8] = b" \t;&|(){}";

fn split_assignment(line: &str) -> Option<(String, &str)> {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'=' {
            i += 1;
            continue;
        }
        if bytes.get(i + 1) == Some(&b'=') {
            i += 2;
            continue;
        }
        if let Some(name) = name_before(bytes, i) {
            return Some((name, line.get(i + 1..)?));
        }
        i += 1;
    }
    None
}

fn name_before(bytes: &[u8], eq: usize) -> Option<String> {
    let mut start = eq;
    while start > 0 && is_name_byte(bytes[start - 1]) {
        start -= 1;
    }
    if start == eq || bytes[start].is_ascii_digit() {
        return None;
    }
    if start > 0 && !ASSIGN_DELIMS.contains(&bytes[start - 1]) {
        return None;
    }
    Some(slice_string(bytes, start, eq))
}

fn rhs_taint(ctx: &Ctx, rhs: &str) -> TaintKind {
    let from_vars = var_names(rhs)
        .into_iter()
        .map(|name| ctx.get(&name))
        .max()
        .unwrap_or_default();
    from_vars.max(cmd_sub_taint(rhs))
}

const SAFE_SSH_PATH_CMDS: &[&str] = &[
    "mktemp",
    "cat",
    "head",
    "tail",
    "grep",
    "egrep",
    "fgrep",
    "cut",
    "tr",
    "wc",
    "sort",
    "uniq",
    "stat",
    "ls",
    "basename",
    "dirname",
    "readlink",
    "realpath",
    "sha256sum",
    "md5sum",
    "cksum",
    "file",
    "test",
    "[",
    "echo",
    "printf",
    "chmod",
    "chown",
    "ssh-keygen",
];

fn ssh_not_in_cmd_pos(rhs: &str, pos: usize) -> bool {
    let b = rhs.as_bytes();
    let mut tok_start = pos;
    while tok_start > 0
        && !b[tok_start - 1].is_ascii_whitespace()
        && !matches!(b[tok_start - 1], b'(' | b';' | b'|' | b'&')
    {
        tok_start -= 1;
    }
    let before = &rhs[..tok_start];
    let after_sep = match before.rfind(['(', ';', '|', '&']) {
        Some(sep) => before[sep + 1..].trim(),
        None => before.trim(),
    };
    let Some(first) = after_sep.split_whitespace().next() else {
        return false;
    };
    if first.contains(['\\', '"', '\'', '$', '*', '?', '[', '=', '<', '>']) {
        return false;
    }
    let base = first
        .strip_prefix("/usr/bin/")
        .or_else(|| first.strip_prefix("/bin/"))
        .unwrap_or(first);
    SAFE_SSH_PATH_CMDS.contains(&base)
}

fn ssh_occurrence_is_exempt(rhs: &str, pos: usize, end: usize) -> bool {
    if rhs.contains("${")
        || rhs.contains("IFS=")
        || rhs.contains('|')
        || rhs.contains(';')
        || rhs.contains('`')
        || rhs.contains("<<<")
        || rhs.matches("$(").count() > 1
    {
        return false;
    }
    let b = rhs.as_bytes();
    let dot_ssh_path = b.get(pos.wrapping_sub(1)) == Some(&b'.')
        && b.get(pos.wrapping_sub(2)) == Some(&b'/')
        && b.get(end) == Some(&b'/')
        && ssh_not_in_cmd_pos(rhs, pos);
    let slash_ssh_slash = b.get(pos.wrapping_sub(1)) == Some(&b'/')
        && b.get(end) == Some(&b'/')
        && b.get(end + 1).is_some_and(|c| {
            !c.is_ascii_whitespace() && !matches!(c, b')' | b'"' | b'\'' | b';' | b'&' | b'|')
        })
        && ssh_not_in_cmd_pos(rhs, pos);
    let direct_keygen = rhs
        .trim_start_matches(['$', '(', '"', '\'', ' ', '\t'])
        .starts_with("ssh-keygen")
        && rhs.get(pos..).is_some_and(|s| {
            s.strip_prefix("ssh-keygen").is_some_and(|rest| {
                rest.is_empty()
                    || (!rest.as_bytes()[0].is_ascii_alphanumeric()
                        && rest.as_bytes()[0] != b'_'
                        && rest.as_bytes()[0] != b'-')
            })
        });
    dot_ssh_path || slash_ssh_slash || direct_keygen
}

pub(crate) fn has_external_cmd(rhs: &str) -> bool {
    EXTERNAL_DATA_CMDS.iter().any(|cmd| {
        let mut from = 0;
        while let Some(rel) = rhs.get(from..).and_then(|s| word_pos(s, cmd)) {
            let (pos, end) = (from + rel, from + rel + cmd.len());
            if !(*cmd == "ssh" && ssh_occurrence_is_exempt(rhs, pos, end)) {
                return true;
            }
            from = end;
        }
        false
    })
}

/// A command substitution is external when it runs a command that pulls data
/// from off-box.
pub(crate) fn cmd_sub_taint(rhs: &str) -> TaintKind {
    if !rhs.contains("$(") && !rhs.contains('`') {
        return TaintKind::Clean;
    }
    if has_external_cmd(rhs)
        || rhs.contains("ENVIRON")
        || rhs.contains("SYMTAB")
        || word_pos(rhs, "printenv").is_some()
        || cat_reads_stdin(rhs)
    {
        return TaintKind::External;
    }
    TaintKind::Clean
}

/// `cat` with no file operand, `-`, `/dev/stdin` or `<&0` reads the script's
/// stdin, which is as external as `read` (GH-336). `cat "$file"` stays a file read.
fn cat_reads_stdin(rhs: &str) -> bool {
    let mut from = 0;
    while let Some(rel) = rhs.get(from..).and_then(|s| word_pos(s, "cat")) {
        let start = from + rel + 3;
        if cat_in_command_position(rhs, from + rel)
            && cat_args_read_stdin(rhs.get(start..).unwrap_or(""))
        {
            return true;
        }
        from = start;
    }
    false
}

/// `cat` only counts as a command when it opens the substitution or follows a
/// control operator, never as an argument or path segment (`dirname /opt/cat`).
fn cat_in_command_position(rhs: &str, pos: usize) -> bool {
    let mut before = &rhs[..pos];
    loop {
        if before.trim_end_matches([' ', '\t']).ends_with('\n') {
            return true;
        }
        before = before.trim_end();
        if before.is_empty() || before.ends_with(['(', '`', '|', ';', '&', '{']) {
            return true;
        }
        let word_start = before
            .rfind(|c: char| c.is_whitespace() || "(`|;&{".contains(c))
            .map_or(0, |i| i + 1);
        if !is_prefix_word(&before[word_start..]) {
            return false;
        }
        before = &before[..word_start];
    }
}

/// Words that leave the next word in command position: `!`, compound-command
/// keywords and `NAME=value` prefix assignments (`IFS= cat`).
fn is_prefix_word(w: &str) -> bool {
    if matches!(w, "!" | "then" | "do" | "else" | "elif" | "while" | "until") {
        return true;
    }
    w.split_once('=').is_some_and(|(name, _)| {
        name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

fn cat_args_read_stdin(after: &str) -> bool {
    let words = cat_arg_words(after);
    let mut operands = 0;
    let mut toks = words.iter().map(String::as_str);
    while let Some(t) = toks.next() {
        match cat_arg_kind(t, &mut toks) {
            CatArg::Stdin => return true,
            CatArg::Heredoc => return false,
            CatArg::Operand => operands += 1,
            CatArg::Ignored => {}
        }
    }
    operands == 0
}

enum CatArg {
    Stdin,
    Heredoc,
    Operand,
    Ignored,
}

/// Classify one word of `cat`'s argument list; a redirection consumes its
/// target (same word when unspaced, else the next word).
fn cat_arg_kind<'a>(t: &str, toks: &mut impl Iterator<Item = &'a str>) -> CatArg {
    if t == "-" || t == "/dev/stdin" {
        return CatArg::Stdin;
    }
    let rest = t.trim_start_matches(|c: char| c.is_ascii_digit());
    // Only fd 0 (or no fd) redirects stdin; `3<file` leaves cat reading stdin.
    let stdin_fd = rest.len() == t.len() || t[..t.len() - rest.len()].bytes().all(|b| b == b'0');
    let rest = rest
        .strip_prefix('&')
        .filter(|r| r.starts_with('>'))
        .unwrap_or(rest);
    if rest.starts_with("<<") {
        return CatArg::Heredoc;
    }
    if let Some(r) = rest.strip_prefix('<') {
        return cat_input_redirect(r, stdin_fd, toks);
    }
    if let Some(r) = rest.strip_prefix('>') {
        if r.trim_start_matches(['>', '&', '|']).is_empty() {
            toks.next();
        }
        return CatArg::Ignored;
    }
    if t.starts_with('-') {
        CatArg::Ignored
    } else {
        CatArg::Operand
    }
}

/// `<` redirect (`r` is the text after it): only fd 0 can take stdin away
/// from `cat`; the target is the rest of the word, else the next word.
fn cat_input_redirect<'a>(
    r: &str,
    stdin_fd: bool,
    toks: &mut impl Iterator<Item = &'a str>,
) -> CatArg {
    let fd_dup = r.starts_with('&');
    let target = r.trim_start_matches('&');
    let target = if target.is_empty() {
        toks.next().unwrap_or("")
    } else {
        target
    };
    if !stdin_fd {
        return CatArg::Ignored;
    }
    match (fd_dup, target) {
        (_, "/dev/stdin") | (true, "0") => CatArg::Stdin,
        (true, _) => CatArg::Ignored,
        _ => CatArg::Operand,
    }
}

/// Unquoted control operator ending `cat`'s arguments; `&` inside a redirection
/// (`<&0`, `2>&1`, `&>f`) is not one.
fn is_cat_terminator(c: char, prev: char, next: Option<char>) -> bool {
    match c {
        ')' | '`' | '|' | ';' => true,
        '&' => !matches!(prev, '<' | '>') && next != Some('>'),
        _ => false,
    }
}

/// Split the text after `cat` into shell words (quotes removed), stopping at
/// the first unquoted control operator: `)`, backtick, `|`, `;`, `&&`, `&`.
/// `&` inside a redirection (`<&0`, `2>&1`, `&>f`) is not an operator.
fn cat_arg_words(after: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut in_word = false;
    let mut quote: Option<char> = None;
    let mut prev = ' ';
    let mut chars = after.chars().peekable();
    while let Some(c) = chars.next() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => cur.push(c),
            None if c == '\'' || c == '"' => {
                quote = Some(c);
                in_word = true;
            }
            None if c.is_whitespace() => {
                if in_word {
                    words.push(std::mem::take(&mut cur));
                    in_word = false;
                }
            }
            None if is_cat_terminator(c, prev, chars.peek().copied()) => break,
            None => {
                cur.push(c);
                in_word = true;
            }
        }
        prev = c;
    }
    if in_word {
        words.push(cur);
    }
    words
}

/// Canonicalisation that makes a path safe regardless of where it came from
/// (issue #104).
fn is_sanitizer_rhs(rhs: &str) -> bool {
    rhs.contains("realpath")
        || rhs.contains("readlink -f")
        || rhs.contains("readlink --canonicalize")
}

fn apply_single_read(
    ctx: &mut Ctx,
    script: &Script<'_>,
    stmt: &str,
    from: usize,
    block: Option<usize>,
) -> bool {
    let Some(args) = read_command_args(stmt) else {
        return false;
    };
    let args = args.trim_start_matches(['\'', '"']);
    let kind = if is_safe_local_find_read(script, ctx, from) {
        TaintKind::Ambient
    } else {
        TaintKind::External
    };
    let masked = mask_quoted(args);
    let head = masked.split([';', '<', '|', '&']).next().unwrap_or("");
    let mut assigned = false;
    let mut skip_next = false;
    for token in head.split_whitespace() {
        if skip_next {
            skip_next = false;
            continue;
        }
        if token.starts_with('-') {
            skip_next = READ_OPTS_WITH_ARG.contains(&token);
            continue;
        }
        if !is_valid_name(token) {
            continue;
        }
        ctx.blocks.insert(token.to_string(), block);
        ctx.set(token.to_string(), kind, from);
        assigned = true;
    }
    assigned
}

fn apply_read(
    ctx: &mut Ctx,
    script: &Script<'_>,
    line: &str,
    from: usize,
    block: Option<usize>,
    starts_quoted: bool,
) -> bool {
    if starts_quoted {
        return apply_single_read(ctx, script, line, from, block);
    }
    let mut cur = line;
    let mut assigned = false;
    while !cur.is_empty() {
        let stmt = first_statement(cur);
        if apply_single_read(ctx, script, stmt, from, block) {
            assigned = true;
        }
        cur = next_statement_tail(cur);
    }
    assigned
}

const SAFE_PIPE_FILTERS: &[&str] = &["cut", "sort", "uniq", "tr", "awk", "grep", "rev"];
const FORBIDDEN_FIND_EXEC_FLAGS: &[&str] = &[
    "-execdir", "-ok", "-okdir", "-fprint", "-fprint0", "-fprintf", "-fls",
];

fn is_find_exec_cat(u: &ScriptCommand) -> bool {
    u.is_named("cat")
        && u.redirects.is_empty()
        && u.words().len() == 3
        && u.words()[1].literal == "{}"
        && matches!(u.words()[2].literal.as_str(), "+" | ";")
}

fn is_pure_single_quoted_word(raw: &str) -> bool {
    raw.len() >= 2
        && raw.starts_with('\'')
        && raw.ends_with('\'')
        && !raw[1..raw.len() - 1].contains('\'')
}

/// Walk backward over spaces, tabs, newlines, and `\` line continuations.
fn skip_ws_and_cont_back(bytes: &[u8], mut i: usize) -> usize {
    while i > 0 {
        match bytes[i - 1] {
            b' ' | b'\t' | b'\r' => i -= 1,
            b'\n' => {
                i -= 1;
                if i > 0 && bytes[i - 1] == b'\r' {
                    i -= 1;
                }
                if i > 0 && bytes[i - 1] == b'\\' {
                    i -= 1;
                }
            }
            _ => break,
        }
    }
    i
}

/// Return byte offset of `)` if `source[..before_pos]` ends with `)` + ws/cont + `|` + ws/cont.
fn preceding_subshell_close_before_pipe(source: &str, before_pos: usize) -> Option<usize> {
    let bytes = source.as_bytes().get(..before_pos)?;
    let pipe_end = skip_ws_and_cont_back(bytes, bytes.len());
    if pipe_end == 0 || bytes[pipe_end - 1] != b'|' {
        return None;
    }
    // Reject `||`
    if pipe_end >= 2 && bytes[pipe_end - 2] == b'|' {
        return None;
    }
    let paren_end = skip_ws_and_cont_back(bytes, pipe_end - 1);
    if paren_end == 0 || bytes[paren_end - 1] != b')' {
        return None;
    }
    Some(paren_end - 1)
}

fn bare_cmd_name(u: &ScriptCommand) -> Option<&str> {
    u.words()
        .first()
        .filter(|w| {
            w.role == WordRole::CommandName && w.expansions.is_empty() && w.substitutions.is_empty()
        })
        .map(|w| w.literal.as_str())
}

static RE_SHADOW_FIND_FUNC: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(
        r"(?:\bfunction\s+(?:find|cd|cat|cut|sort|uniq|tr|awk|grep|rev|read|sudo|doas|env|nice|nohup|timeout|stdbuf|ionice|chrt|taskset|setsid|xargs|command|builtin|time|busybox)\b|\b(?:find|cd|cat|cut|sort|uniq|tr|awk|grep|rev|read|sudo|doas|env|nice|nohup|timeout|stdbuf|ionice|chrt|taskset|setsid|xargs|command|builtin|time|busybox)\s*\(\s*\))",
    )
    .expect("valid regex")
});

fn has_dollar_quote(w: &ShellWord) -> bool {
    w.raw.contains("$'") || w.raw.contains("$\"")
}

fn trap_cmd_is_safe(o: &ScriptCommand) -> bool {
    let words = o.words();
    if words.len() < 3 {
        return false;
    }
    let head_ok = words[0].role == WordRole::CommandName
        && words[0].literal == "trap"
        && words[0].expansions.is_empty()
        && words[0].substitutions.is_empty();
    let sigs_ok = words[2..].iter().all(|w| {
        w.expansions.is_empty()
            && w.substitutions.is_empty()
            && !has_dollar_quote(w)
            && matches!(w.literal.as_str(), "EXIT" | "0")
    });
    const BAD_TRAP_TOKENS: &[&str] = &[
        "exec", "eval", "source", "alias", "enable", "function", "()", "PATH", "<", ">", "|", "`",
        "$(", "find", "read", "=",
    ];
    let action_ok = is_pure_single_quoted_word(&words[1].raw)
        && words[1].expansions.is_empty()
        && !has_dollar_quote(&words[1])
        && words[1].substitutions.is_empty()
        && BAD_TRAP_TOKENS
            .iter()
            .all(|tok| !words[1].literal.contains(tok));
    head_ok && sigs_ok && action_ok
}

fn word_has_dynamic_lhs(w: &ShellWord) -> bool {
    let lhs = w.raw.split_once('=').map_or(w.raw.as_str(), |(l, _)| l);
    lhs.contains('$') || lhs.contains('`') || has_dollar_quote(w)
}

fn cmd_writes_dynamic_var(o: &ScriptCommand) -> bool {
    let words = o.words();
    let Some(cmd_idx) = words.iter().position(|w| w.role == WordRole::CommandName) else {
        return false;
    };
    let base = words[cmd_idx]
        .literal
        .rsplit('/')
        .next()
        .unwrap_or(&words[cmd_idx].literal);
    let args = &words[cmd_idx + 1..];
    match base {
        "printf" => args.first().is_some_and(|w| {
            w.literal == "-v"
                || (w.literal.starts_with('-')
                    && !w.literal.starts_with("--")
                    && w.literal.contains('v'))
                || !w.expansions.is_empty()
                || !w.substitutions.is_empty()
                || has_dollar_quote(w)
        }),
        "declare" | "typeset" | "local" => args.iter().any(|w| {
            (w.literal.starts_with('-')
                && !w.literal.starts_with("--")
                && w.literal.contains(['n', 'f']))
                || word_has_dynamic_lhs(w)
        }),
        "export" => args
            .iter()
            .any(|w| w.literal.starts_with('-') || word_has_dynamic_lhs(w)),
        "readonly" | "unset" => args.iter().any(word_has_dynamic_lhs),
        "read" => args.iter().any(|w| {
            !w.expansions.is_empty() || !w.substitutions.is_empty() || has_dollar_quote(w)
        }),
        _ => false,
    }
}

pub(crate) fn word_touches_shell_env(lit: &str) -> bool {
    if matches!(
        lit,
        "PATH=/usr/bin:/bin" | "PATH=/bin:/usr/bin" | "PATH=/usr/sbin:/usr/bin:/sbin:/bin"
    ) {
        return false;
    }
    if lit.contains("BASH_FUNC_")
        || lit.starts_with("LD_")
        || lit
            .rsplit_once('=')
            .is_some_and(|(_, r)| r.starts_with("LD_"))
    {
        return true;
    }
    const SHELL_ENV_VARS: &[&str] = &[
        "PATH",
        "BASH_ENV",
        "ENV",
        "LD_PRELOAD",
        "CDPATH",
        "BASH_CMDS",
        "BASH_ALIASES",
        "ZDOTDIR",
        "SHELLOPTS",
        "BASHOPTS",
        "PS4",
        "PROMPT_COMMAND",
        "FPATH",
        "BASH_LOADABLES_PATH",
        "GLOBIGNORE",
    ];
    SHELL_ENV_VARS.iter().any(|&v| {
        lit == v
            || lit
                .strip_prefix(v)
                .is_some_and(|r| r.starts_with('=') || r.starts_with("+=") || r.starts_with('['))
            || lit.rsplit_once('=').is_some_and(|(_, rhs)| {
                rhs == v || rhs.strip_prefix(v).is_some_and(|r| r.starts_with('['))
            })
    })
}

fn word_expands_shell_env_assign(w: &ShellWord) -> bool {
    const ALWAYS_BAD: &[&str] = &[
        "BASH_ENV",
        "BASH_CMDS",
        "BASH_ALIASES",
        "LD_PRELOAD",
        "BASH_FUNC_",
        "SHELLOPTS",
        "BASHOPTS",
        "PROMPT_COMMAND",
        "BASH_LOADABLES_PATH",
        "ZDOTDIR",
        "LD_",
    ];
    if ALWAYS_BAD.iter().any(|k| w.raw.contains(k)) {
        return true;
    }
    w.raw.contains("${")
        && w.raw.contains('=')
        && ["PATH", "ENV", "CDPATH", "PS4", "FPATH", "GLOBIGNORE"]
            .iter()
            .any(|v| word_pos(&w.raw, v).is_some())
}

pub(crate) fn word_is_case_pattern_dangerous(w: &ShellWord) -> bool {
    !w.expansions.is_empty()
        || !w.substitutions.is_empty()
        || has_dollar_quote(w)
        || matches!(
            w.literal.as_str(),
            "eval"
                | "exec"
                | "source"
                | "alias"
                | "enable"
                | "hash"
                | "trap"
                | "export"
                | "declare"
                | "typeset"
                | "ln"
                | "python"
                | "python3"
        )
        || word_touches_shell_env(&w.literal)
        || word_expands_shell_env_assign(w)
}

fn word_is_shell_meta_dangerous(w: &ShellWord, wrapped: bool) -> bool {
    let dynamic_cmd = w.role == WordRole::CommandName
        && (!w.expansions.is_empty()
            || !w.substitutions.is_empty()
            || has_dollar_quote(w)
            || (w.raw != "[" && w.raw.contains(['*', '?', '['])));
    let bad_builtin = w.role != WordRole::RedirectTarget
        && matches!(
            w.literal.as_str(),
            "exec"
                | "alias"
                | "eval"
                | "source"
                | "enable"
                | "mapfile"
                | "readarray"
                | "coproc"
                | "hash"
                | "getopts"
                | "history"
                | "histexpand"
                | "fc"
                | "shopt"
        );
    let bad_dot = w.literal == "."
        && (matches!(w.role, WordRole::CommandName | WordRole::Reserved) || wrapped);
    let bad_env = word_touches_shell_env(&w.literal) || word_expands_shell_env_assign(w);
    dynamic_cmd || bad_builtin || bad_dot || bad_env
}

fn is_clean_env_shell_c(o: &ScriptCommand) -> bool {
    let words = o.words();
    let Some(sh_idx) = words.iter().enumerate().position(|(i, w)| {
        let base = w.literal.rsplit('/').next().unwrap_or(&w.literal);
        matches!(base, "sh" | "bash" | "dash" | "ksh")
            && words.get(i + 1).is_some_and(|f| {
                f.raw.starts_with('-') && !f.raw.starts_with("--") && f.raw.contains('c')
            })
            && words
                .get(i + 2)
                .is_some_and(|b| is_pure_single_quoted_word(&b.raw))
    }) else {
        return false;
    };
    let wrappers_ok = words.iter().enumerate().all(|(i, w)| {
        let base = w.literal.rsplit('/').next().unwrap_or(&w.literal);
        !WRAPPER_COMMANDS.contains(&base) || (i < sh_idx && matches!(base, "sudo" | "doas" | "env"))
    });
    let prefix_static = words[..=sh_idx]
        .iter()
        .all(|w| w.expansions.is_empty() && w.substitutions.is_empty() && !has_dollar_quote(w));
    wrappers_ok && prefix_static
}

pub(crate) fn cmd_is_shell_meta_dangerous(o: &ScriptCommand) -> bool {
    let wrapped = o
        .words()
        .first()
        .is_some_and(|f| f.role == WordRole::Reserved);
    let wrapper_saturated = o
        .words()
        .iter()
        .filter(|w| w.role == WordRole::Reserved)
        .count()
        >= 8;
    let has_any_wrapper = o.words().iter().any(|w| {
        let base = w.literal.rsplit('/').next().unwrap_or(&w.literal);
        WRAPPER_COMMANDS.contains(&base)
    });
    let has_non_sudo_wrapper = o.words().iter().any(|w| {
        let base = w.literal.rsplit('/').next().unwrap_or(&w.literal);
        WRAPPER_COMMANDS.contains(&base) && !matches!(base, "sudo" | "doas")
    });
    let wrapped_dynamic = (has_non_sudo_wrapper
        && !is_clean_env_shell_c(o)
        && o.words()
            .iter()
            .any(|w| !w.expansions.is_empty() || !w.substitutions.is_empty()))
        || (has_any_wrapper && o.words().iter().any(has_dollar_quote));
    let bad_trap = o
        .words()
        .iter()
        .any(|w| w.role != WordRole::RedirectTarget && w.literal == "trap")
        && !trap_cmd_is_safe(o);
    let bad_set_hist = o
        .words()
        .iter()
        .any(|w| w.role != WordRole::RedirectTarget && w.literal == "set")
        && o.words().iter().any(|w| {
            w.role != WordRole::RedirectTarget
                && w.literal.starts_with('-')
                && !w.literal.starts_with("--")
                && w.literal.contains('H')
        });
    if wrapper_saturated || wrapped_dynamic || bad_trap || bad_set_hist || cmd_writes_dynamic_var(o)
    {
        return true;
    }
    o.words()
        .iter()
        .any(|w| word_is_shell_meta_dangerous(w, wrapped))
}

fn is_safe_bin_override_path(default_path: &str) -> bool {
    const DISALLOWED_BINS: &[&str] = &[
        "sh", "bash", "dash", "zsh", "ksh", "env", "ln", "cp", "python", "python2", "python3",
        "perl", "ruby", "node", "awk", "sed", "find", "xargs",
    ];
    let Some((dir, bin)) = default_path.rsplit_once('/') else {
        return false;
    };
    matches!(dir, "/usr/sbin" | "/usr/bin" | "/sbin" | "/bin")
        && !bin.is_empty()
        && bin
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        && !DISALLOWED_BINS.contains(&bin)
}

fn is_safe_bin_override_cmd(o: &ScriptCommand, ctx: &Ctx, source: &str) -> bool {
    if !o.redirects.is_empty() {
        return false;
    }
    let words = o.words();
    let Some(first) = words.first() else {
        return false;
    };
    if first.role != WordRole::CommandName
        || !first.substitutions.is_empty()
        || first.expansions.len() != 1
        || has_dollar_quote(first)
    {
        return false;
    }
    let Some(inner) = first
        .raw
        .strip_prefix("\"${")
        .and_then(|s| s.strip_suffix("}\""))
    else {
        return false;
    };
    let Some((var, default_path)) = inner.split_once(":-") else {
        return false;
    };
    let var_ok = is_valid_name(var)
        && !word_touches_shell_env(var)
        && !ctx.current.contains_key(var)
        && source.matches(var).count() == 1;
    let args_ok = words.len() == 2
        && words[1].expansions.is_empty()
        && words[1].substitutions.is_empty()
        && !has_dollar_quote(&words[1])
        && matches!(words[1].literal.as_str(), "-t" | "-V" | "--version");
    var_ok && is_safe_bin_override_path(default_path) && args_ok
}

fn script_has_unsafe_proc_ref(script: &Script<'_>, joined: &str) -> bool {
    if !joined.contains("/proc") {
        return false;
    }
    if joined.contains("environ") || joined.contains("cmdline") || joined.contains("/fd") {
        return true;
    }
    if script
        .commands()
        .iter()
        .any(|o| matches!(bare_cmd_name(o), Some("cd" | "pushd")))
    {
        return true;
    }
    script.commands().iter().any(|o| {
        bare_cmd_name(o) == Some("find")
            && o.words().iter().any(|w| {
                raw_var_names(&w.raw).iter().any(|v| {
                    let pat = format!("{v}=");
                    joined
                        .lines()
                        .any(|l| l.contains(&pat) && l.contains("/proc"))
                })
            })
    })
}

fn step_simple_quote(bytes: &[u8], i: usize, sq: &mut bool, dq: &mut bool) -> Option<usize> {
    let b = bytes[i];
    if *sq {
        *sq = b != b'\'';
        return Some(i + 1);
    }
    if b == b'\\' && i + 1 < bytes.len() {
        return Some(i + 2);
    }
    if *dq {
        *dq = b != b'"';
        return Some(i + 1);
    }
    if b == b'\'' {
        *sq = true;
        return Some(i + 1);
    }
    if b == b'"' {
        *dq = true;
        return Some(i + 1);
    }
    None
}

fn is_risky_heredoc_at(
    line: &str,
    i: usize,
    count: usize,
    next_heredoc: Option<crate::linter::quoting::HeredocLine>,
) -> bool {
    count > 1
        || next_heredoc.is_some_and(|h| h == crate::linter::quoting::HeredocLine::None)
        || !is_simple_heredoc_opener(&line[i + 2..])
}

fn unquoted_heredoc_positions(line: &str) -> Vec<usize> {
    let bytes = line.as_bytes();
    let (mut i, mut sq, mut dq) = (0, false, false);
    let mut positions = Vec::new();
    while i < bytes.len() {
        if let Some(next) = step_simple_quote(bytes, i, &mut sq, &mut dq) {
            i = next;
        } else if bytes[i] == b'#' && (i == 0 || bytes[i - 1].is_ascii_whitespace()) {
            break;
        } else if bytes[i..].starts_with(b"<<<") {
            i += 3;
        } else if bytes[i..].starts_with(b"<<") {
            positions.push(i);
            i += 2;
        } else {
            i += 1;
        }
    }
    positions
}

fn unquoted_has_risky_heredoc(
    line: &str,
    next_heredoc: Option<crate::linter::quoting::HeredocLine>,
) -> bool {
    let positions = unquoted_heredoc_positions(line);
    positions.len() > 1
        || positions
            .first()
            .is_some_and(|&i| is_risky_heredoc_at(line, i, 1, next_heredoc))
}

fn source_has_risky_heredoc(source: &str) -> bool {
    if !source.contains("<<") {
        return false;
    }
    let regions = crate::linter::quoting::QuotedRegions::analyze(source);
    source.lines().enumerate().any(|(idx, line)| {
        let in_body = regions
            .layout()
            .get(idx)
            .is_some_and(|l| l.heredoc != crate::linter::quoting::HeredocLine::None);
        !in_body
            && unquoted_has_risky_heredoc(line, regions.layout().get(idx + 1).map(|n| n.heredoc))
    })
}

fn has_exotic_joined_syntax(s: &str) -> bool {
    if s.contains("=~")
        || s.contains("<(")
        || s.contains(">(")
        || s.contains("extglob")
        || word_pos(s, "shopt").is_some()
    {
        return true;
    }
    let has_extglob = ["+(", "@(", "*(", "?(", "!("].iter().any(|p| s.contains(p));
    let has_case = word_pos(s, "case").is_some();
    if has_extglob && (s.contains("[[") || has_case) {
        return true;
    }
    let has_sub = s.contains("$(") || s.contains('`');
    let same_line_brace_sub = s
        .lines()
        .any(|l| l.contains("${") && (l.contains("$(") || l.contains('`')));
    let sub_with_compound = has_sub && (has_case || s.contains("[["));
    let array_with_exotic = s.contains("=(") && (has_sub || s.contains("[[") || has_case);
    same_line_brace_sub || sub_with_compound || array_with_exotic
}

/// Fail-closed detector for exotic parser syntax that no benign recipe uses
/// alongside SEC010/SEC022 exemptions (`=~`, same-line `${...` + `$(` / `` ` ``,
/// `$(` with `case`/`[[`, `=(` with `$(`/`[[`/`case`, split line continuations,
/// `extglob` + `[[`/`case`, or risky heredocs).
pub(crate) fn source_has_exotic_parser_syntax(source: &str) -> bool {
    let joined = if source.contains("\\\n") || source.contains("\\\r\n") {
        std::borrow::Cow::Owned(source.replace("\\\r\n", "").replace("\\\n", ""))
    } else {
        std::borrow::Cow::Borrowed(source)
    };
    let split_op = joined.matches("$'").count() > source.matches("$'").count()
        || joined.matches("$\"").count() > source.matches("$\"").count()
        || joined.matches("<<").count() > source.matches("<<").count();
    split_op
        || source_has_risky_heredoc(source)
        || (joined.as_ref() != source && source_has_risky_heredoc(&joined))
        || has_exotic_joined_syntax(&joined)
}

fn script_allows_safe_find(script: &Script<'_>, ctx: &Ctx) -> bool {
    if source_has_exotic_parser_syntax(script.source()) {
        return false;
    }
    let joined = script.source().replace("\\\r\n", "").replace("\\\n", "");
    if script
        .commands_that_run()
        .any(|o| !is_safe_bin_override_cmd(o, ctx, &joined) && cmd_is_shell_meta_dangerous(o))
        || script
            .case_patterns()
            .iter()
            .any(word_is_case_pattern_dangerous)
    {
        return false;
    }
    let mut norm = joined.clone();
    while norm.contains("//") {
        norm = norm.replace("//", "/");
    }
    while norm.contains("/./") {
        norm = norm.replace("/./", "/");
    }
    !script_has_unsafe_proc_ref(script, &joined)
        && !norm.contains("/dev/stdin")
        && !norm.contains("/dev/fd")
        && !RE_SHADOW_FIND_FUNC.is_match(&joined)
}

fn has_forbidden_upstream_token(s: &str) -> bool {
    let mut norm = s.to_string();
    while norm.contains("//") {
        norm = norm.replace("//", "/");
    }
    while norm.contains("/./") {
        norm = norm.replace("/./", "/");
    }
    let bare = norm.trim_matches(['"', '\'']);
    norm.contains("..")
        || bare == "/dev"
        || (norm.contains("/dev/") && bare != "/dev/null")
        || norm.contains("/proc")
        || norm.contains("-files0-from")
}

fn upstream_cmd_clean(u: &ScriptCommand, ctx: &Ctx) -> bool {
    u.redirects.iter().all(|&(op, _)| op != b'<')
        && u.words().iter().all(|w| {
            w.substitutions.is_empty()
                && !has_external_cmd(&w.raw)
                && !has_forbidden_upstream_token(&w.raw)
                && !has_forbidden_upstream_token(&w.literal)
                && (is_pure_single_quoted_word(&w.raw)
                    || raw_var_names(&w.raw)
                        .iter()
                        .all(|v| ctx.get(v) != TaintKind::External))
        })
}

fn is_assign_word(raw: &str) -> bool {
    let Some((lhs, _)) = raw.split_once('=') else {
        return false;
    };
    let lhs = lhs.strip_suffix('+').unwrap_or(lhs);
    let lhs = lhs.split_once('[').map_or(lhs, |(name, _)| name);
    !lhs.is_empty()
        && lhs
            .as_bytes()
            .first()
            .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
        && lhs.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn has_other_same_line_assign(
    r: &ScriptCommand,
    code_cmds: &[&ScriptCommand],
    script: &Script<'_>,
    line_1based: usize,
) -> bool {
    code_cmds.iter().any(|o| {
        script.position(o.start()).0 == line_1based
            && o.start() != r.start()
            && o.words().iter().any(|w| {
                w.role == WordRole::AssignPrefix
                    || is_assign_word(&w.raw)
                    || matches!(
                        w.literal.as_str(),
                        "export"
                            | "local"
                            | "readonly"
                            | "declare"
                            | "typeset"
                            | "read"
                            | "readarray"
                            | "mapfile"
                            | "for"
                            | "select"
                    )
            })
    })
}

fn read_stage_clean(
    r: &ScriptCommand,
    code_cmds: &[&ScriptCommand],
    script: &Script<'_>,
    line_1based: usize,
) -> bool {
    let Some(read_idx) = r.words().iter().position(|w| {
        w.role == WordRole::CommandName
            && w.expansions.is_empty()
            && w.substitutions.is_empty()
            && w.literal == "read"
    }) else {
        return false;
    };
    let prefix_ok = r.words()[..read_idx].iter().all(|w| {
        (w.role == WordRole::Reserved && matches!(w.literal.as_str(), "while" | "until"))
            || (w.role == WordRole::AssignPrefix
                && w.raw.starts_with("IFS=")
                && w.expansions.is_empty()
                && w.substitutions.is_empty())
    });
    let read_has_fd_opt = r.words()[read_idx + 1..].iter().any(|w| {
        w.literal == "-u"
            || (w.literal.starts_with('-') && w.literal.contains('u'))
            || !w.expansions.is_empty()
            || !w.substitutions.is_empty()
            || has_dollar_quote(w)
    });
    if !prefix_ok
        || !r.redirects.is_empty()
        || r.stage == 0
        || read_has_fd_opt
        || has_other_same_line_assign(r, code_cmds, script, line_1based)
    {
        return false;
    }
    !code_cmds.iter().copied().any(|o| {
        o.parent == r.parent
            && o.start() > r.start()
            && o.words().iter().any(|w| {
                matches!(w.literal.as_str(), "done" | "}") || matches!(w.raw.as_str(), "done" | "}")
            })
            && o.redirects.iter().any(|&(op, _)| op == b'<')
    })
}

#[derive(Default)]
struct ParenScan {
    sq: bool,
    dq: bool,
    escaped: bool,
    opens: Vec<usize>,
    nested: Vec<bool>,
}

impl ParenScan {
    fn step_bare(&mut self, b: u8, i: usize) {
        match b {
            b'\\' => self.escaped = true,
            b'\'' => self.sq = true,
            b'"' => self.dq = true,
            b'(' => {
                if let Some(top) = self.nested.last_mut() {
                    *top = true;
                }
                self.opens.push(i);
                self.nested.push(false);
            }
            b')' => {
                self.opens.pop();
                self.nested.pop();
            }
            _ => {}
        }
    }

    fn step_byte(&mut self, b: u8, i: usize) {
        if self.escaped {
            self.escaped = false;
        } else if self.sq {
            if b == b'\'' {
                self.sq = false;
            }
        } else if self.dq {
            if b == b'\\' {
                self.escaped = true;
            } else if b == b'"' {
                self.dq = false;
            }
        } else {
            self.step_bare(b, i);
        }
    }
}

fn matching_flat_subshell_open(script: &Script<'_>, close_paren: usize) -> Option<usize> {
    let source = script.source();
    let prefix = source.get(..close_paren)?;
    let line_start = prefix.rfind('\n').map_or(0, |n| n + 1);
    let line_idx = source[..line_start].bytes().filter(|&b| b == b'\n').count();
    let line_layout = script.regions().layout().get(line_idx)?;
    if line_layout.open_construct
        || line_layout.heredoc != crate::linter::quoting::HeredocLine::None
    {
        return None;
    }
    let line_prefix = source.get(line_start..close_paren)?;
    if line_prefix.contains("$'")
        || line_prefix.contains("$\"")
        || line_prefix.contains("${")
        || line_prefix.contains("$(")
        || line_prefix.contains('`')
        || line_prefix.contains("[[")
        || line_prefix.contains('#')
    {
        return None;
    }
    let mut scan = ParenScan::default();
    for (i, &b) in line_prefix.as_bytes().iter().enumerate() {
        scan.step_byte(b, i);
    }
    if scan.sq || scan.dq {
        return None;
    }
    let open = scan.opens.pop()?;
    let had_nested = scan.nested.pop().unwrap_or(true);
    let at_line_start = line_prefix.get(..open).is_some_and(|p| p.trim().is_empty());
    (!had_nested && at_line_start).then_some(line_start + open)
}

fn split_find_producers_and_filters<'a>(
    r: &'a ScriptCommand,
    code_cmds: &[&'a ScriptCommand],
    script: &Script<'_>,
) -> Option<(Vec<&'a ScriptCommand>, Vec<&'a ScriptCommand>)> {
    let mut pipe_up: Vec<&ScriptCommand> = code_cmds
        .iter()
        .copied()
        .filter(|u| u.pipeline == r.pipeline && u.stage < r.stage)
        .collect();
    pipe_up.sort_by_key(|u| (u.stage, u.start()));

    if pipe_up.iter().any(|u| u.stage == 0) {
        return Some(pipe_up.into_iter().partition(|u| u.stage == 0));
    }
    let first_pos = pipe_up.first().copied().unwrap_or(r).start();
    let close_paren = preceding_subshell_close_before_pipe(script.source(), first_pos)?;
    let open_paren = matching_flat_subshell_open(script, close_paren)?;
    let sub_cmds: Vec<&ScriptCommand> = code_cmds
        .iter()
        .copied()
        .filter(|u| u.parent == r.parent && u.start() > open_paren && u.start() < close_paren)
        .collect();
    if sub_cmds.is_empty() {
        return None;
    }
    Some((sub_cmds, pipe_up))
}

fn step_braced_expansion(
    bytes: &[u8],
    i: usize,
    depth: &mut usize,
    in_sq: &mut bool,
    in_dq: &mut bool,
) -> usize {
    match (*in_sq, *in_dq, bytes[i]) {
        (true, _, b'\'') => *in_sq = false,
        (true, _, _) => {}
        (false, _, b'\\') if i + 1 < bytes.len() => return i + 2,
        (false, false, b'\'') => *in_sq = true,
        (false, _, b'"') => *in_dq = !*in_dq,
        (false, false, b'$') if bytes.get(i + 1) == Some(&b'{') => {
            *depth += 1;
            return i + 2;
        }
        (false, false, b'}') => *depth -= 1,
        _ => {}
    }
    i + 1
}

/// True if `raw` contains a literal `/` outside any `${...}` parameter expansion
/// (tracking backslash escapes and single/double quotes inside `${...}`).
fn has_literal_slash_outside_expansions(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    let (mut i, mut depth) = (0, 0usize);
    let (mut in_sq, mut in_dq) = (false, false);
    while i < bytes.len() {
        if depth > 0 {
            i = step_braced_expansion(bytes, i, &mut depth, &mut in_sq, &mut in_dq);
            continue;
        }
        if bytes[i] == b'$' && bytes.get(i + 1) == Some(&b'{') {
            depth += 1;
            i += 2;
            continue;
        }
        if bytes[i] == b'/' {
            return true;
        }
        i += 1;
    }
    false
}

fn find_exec_cat_name_is_safe(words: &[ShellWord]) -> bool {
    let has_logic_op = words.iter().any(|w| {
        matches!(
            w.literal.as_str(),
            "-o" | "-or" | "!" | "-not" | "," | "(" | ")"
        )
    });
    let first_has_glob = words
        .get(1)
        .is_some_and(|w| w.raw.contains(['*', '?', '[']));
    if has_logic_op || first_has_glob {
        return false;
    }
    words.windows(2).any(|pair| {
        pair[0].literal == "-name"
            && pair[1].expansions.is_empty()
            && pair[1].substitutions.is_empty()
            && !pair[1].literal.contains(['*', '?', '[', '/'])
            && pair[1].literal.contains('.')
    })
}

fn find_producer_is_safe(u: &ScriptCommand, has_exec_cat: bool) -> bool {
    if bare_cmd_name(u) == Some("cd") {
        return !has_exec_cat;
    }
    if is_find_exec_cat(u) {
        return true;
    }
    if bare_cmd_name(u) != Some("find") {
        return false;
    }
    let has_exec = u
        .words()
        .iter()
        .any(|w| w.literal == "-exec" || w.raw == "-exec");
    let has_forbidden = u.words().iter().any(|w| {
        FORBIDDEN_FIND_EXEC_FLAGS.contains(&w.literal.as_str())
            || FORBIDDEN_FIND_EXEC_FLAGS.contains(&w.raw.as_str())
    });
    let first_arg_safe = u.words().get(1).is_none_or(|w| {
        if w.expansions.is_empty() {
            return true;
        }
        let Some(inner) = w.raw.strip_prefix('"').and_then(|s| s.strip_suffix('"')) else {
            return false;
        };
        !inner.contains(['\'', '"', '\\'])
            && w.expansions.iter().all(|e| e.quoted)
            && !w.raw.contains("/dev")
            && has_literal_slash_outside_expansions(&w.raw)
    });
    let exec_cat_ok = !has_exec || (has_exec_cat && find_exec_cat_name_is_safe(u.words()));
    !has_forbidden
        && !u.words().iter().any(has_dollar_quote)
        && exec_cat_ok
        && first_arg_safe
        && u.words().iter().skip(2).all(|w| w.expansions.is_empty())
}

fn has_literal_ext_suffix(raw: &str) -> bool {
    let tail = match raw.rfind(['}', '"', '\'', '$', '*', '?', ']']) {
        Some(idx) => &raw[idx + 1..],
        None => raw,
    };
    let Some((_, ext)) = tail.rsplit_once('.') else {
        return false;
    };
    !ext.is_empty()
        && ext
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn awk_word_no_split(w: &ShellWord) -> bool {
    w.expansions.iter().all(|e| e.quoted) && w.substitutions.is_empty() && !has_dollar_quote(w)
}

fn awk_operand_is_safe(w: &ShellWord) -> bool {
    w.literal == "-"
        || (!w.literal.contains('=') && awk_word_no_split(w) && has_literal_ext_suffix(&w.raw))
}

fn awk_flag_advance(words: &[ShellWord], i: usize) -> Option<usize> {
    let lit = words[i].literal.as_str();
    if matches!(lit, "-F" | "-v" | "--field-separator" | "--assign") {
        return words
            .get(i + 1)
            .is_some_and(awk_word_no_split)
            .then_some(i + 2);
    }
    if lit.starts_with("-F")
        || lit.starts_with("-v")
        || lit.starts_with("--field-separator=")
        || lit.starts_with("--assign=")
    {
        return awk_word_no_split(&words[i]).then_some(i + 1);
    }
    None
}

fn awk_program_is_literal(u: &ScriptCommand) -> bool {
    let words = u.words();
    let mut i = 1;
    while i < words.len() {
        let lit = words[i].literal.as_str();
        if lit == "--" {
            i += 1;
            break;
        }
        if lit.starts_with('-') && lit != "-" {
            let Some(next) = awk_flag_advance(words, i) else {
                return false;
            };
            i = next;
        } else {
            break;
        }
    }
    i < words.len()
        && words[i].expansions.is_empty()
        && words[i].substitutions.is_empty()
        && !has_dollar_quote(&words[i])
        && words[i + 1..].iter().all(awk_operand_is_safe)
}

fn step_grep_short_flag(lit: &str, saw_e: &mut bool) -> Option<usize> {
    let bytes = lit.as_bytes().get(1..)?;
    if bytes.is_empty() {
        return None;
    }
    for (idx, &b) in bytes.iter().enumerate() {
        if b"viEFPGwxqsocnhHaIz".contains(&b) {
            continue;
        }
        if b"emABC".contains(&b) {
            *saw_e |= b == b'e';
            return Some(if idx + 1 == bytes.len() { 2 } else { 1 });
        }
        return None;
    }
    Some(1)
}

fn step_grep_long_flag(lit: &str, saw_e: &mut bool) -> Option<usize> {
    const ZERO_ARG: &[&str] = &[
        "--invert-match",
        "--ignore-case",
        "--extended-regexp",
        "--fixed-strings",
        "--perl-regexp",
        "--word-regexp",
        "--line-regexp",
        "--quiet",
        "--silent",
        "--only-matching",
        "--count",
        "--line-number",
        "--no-filename",
        "--with-filename",
        "--text",
        "--null-data",
        "--color",
        "--colour",
    ];
    const PREFIX_ARG: &[&str] = &[
        "--color=",
        "--colour=",
        "--max-count=",
        "--after-context=",
        "--before-context=",
        "--context=",
        "--label=",
        "--binary-files=",
    ];
    const ONE_ARG: &[&str] = &[
        "--max-count",
        "--after-context",
        "--before-context",
        "--context",
        "--label",
        "--binary-files",
    ];
    if lit == "--regexp" {
        *saw_e = true;
        return Some(2);
    }
    if lit.starts_with("--regexp=") {
        *saw_e = true;
        return Some(1);
    }
    if ZERO_ARG.contains(&lit) || PREFIX_ARG.iter().any(|p| lit.starts_with(p)) {
        return Some(1);
    }
    ONE_ARG.contains(&lit).then_some(2)
}

fn step_grep_flag(lit: &str, saw_e: &mut bool) -> Option<usize> {
    if lit.starts_with("--") {
        step_grep_long_flag(lit, saw_e)
    } else {
        step_grep_short_flag(lit, saw_e)
    }
}

fn grep_operand_is_safe(w: &ShellWord, non_flags: usize, saw_e: bool) -> bool {
    non_flags <= usize::from(!saw_e)
        && (is_pure_single_quoted_word(&w.raw)
            || (!w.literal.contains('/') && !w.raw.contains(['*', '?', '['])))
}

fn step_grep_token(
    w: &ShellWord,
    saw_e: &mut bool,
    saw_dashdash: &mut bool,
    non_flags: &mut usize,
) -> Option<usize> {
    let lit = w.literal.as_str();
    if !*saw_dashdash && lit == "--" {
        *saw_dashdash = true;
        return Some(1);
    }
    if !*saw_dashdash && lit.starts_with('-') && lit != "-" {
        if *non_flags > 0 {
            return None;
        }
        return step_grep_flag(lit, saw_e);
    }
    *non_flags += 1;
    grep_operand_is_safe(w, *non_flags, *saw_e).then_some(1)
}

fn grep_filter_is_safe(words: &[ShellWord]) -> bool {
    let (mut i, mut saw_e, mut saw_dashdash, mut non_flags) = (1, false, false, 0usize);
    while i < words.len() {
        let Some(step) = step_grep_token(&words[i], &mut saw_e, &mut saw_dashdash, &mut non_flags)
        else {
            return false;
        };
        i += step;
    }
    non_flags <= usize::from(!saw_e)
}

fn step_stdin_short_flag(lit: &str, zero_chars: &[u8], arg_chars: &[u8]) -> Option<usize> {
    let bytes = lit.as_bytes().get(1..)?;
    if bytes.is_empty() {
        return None;
    }
    for (idx, &b) in bytes.iter().enumerate() {
        if zero_chars.contains(&b) {
            continue;
        }
        if arg_chars.contains(&b) {
            return Some(if idx + 1 == bytes.len() { 2 } else { 1 });
        }
        return None;
    }
    Some(1)
}

fn step_stdin_long_flag(lit: &str, zero_long: &[&str], arg_long: &[&str]) -> Option<usize> {
    if zero_long.contains(&lit)
        || arg_long
            .iter()
            .any(|p| lit.strip_prefix(p).is_some_and(|r| r.starts_with('=')))
    {
        return Some(1);
    }
    arg_long.contains(&lit).then_some(2)
}

fn stdin_flags_only_safe(
    words: &[ShellWord],
    zero_short: &[u8],
    arg_short: &[u8],
    zero_long: &[&str],
    arg_long: &[&str],
) -> bool {
    let mut i = 1;
    while i < words.len() {
        let lit = words[i].literal.as_str();
        if !lit.starts_with('-') || lit == "-" || lit == "--" {
            return false;
        }
        let step = if lit.starts_with("--") {
            step_stdin_long_flag(lit, zero_long, arg_long)
        } else {
            step_stdin_short_flag(lit, zero_short, arg_short)
        };
        let Some(s) = step else {
            return false;
        };
        if s == 2 && i + 1 >= words.len() {
            return false;
        }
        i += s;
    }
    true
}

fn non_awk_filter_is_safe(name: &str, words: &[ShellWord]) -> bool {
    if !words
        .iter()
        .all(|w| w.expansions.is_empty() && w.substitutions.is_empty() && !has_dollar_quote(w))
    {
        return false;
    }
    match name {
        "grep" => grep_filter_is_safe(words),
        "tr" => true,
        "cat" | "rev" => words[1..]
            .iter()
            .all(|w| w.literal.starts_with('-') && w.literal != "-"),
        "cut" => stdin_flags_only_safe(
            words,
            b"snz",
            b"bcdf",
            &["--only-delimited", "--complement", "--zero-terminated"],
            &[
                "--bytes",
                "--characters",
                "--delimiter",
                "--fields",
                "--output-delimiter",
            ],
        ),
        "sort" => stdin_flags_only_safe(
            words,
            b"runhVfibdgMRsz",
            b"tk",
            &[
                "--reverse",
                "--unique",
                "--numeric-sort",
                "--human-numeric-sort",
                "--version-sort",
                "--ignore-case",
                "--zero-terminated",
            ],
            &["--field-separator", "--key"],
        ),
        "uniq" => stdin_flags_only_safe(
            words,
            b"cdDuiz",
            b"fsw",
            &[
                "--count",
                "--repeated",
                "--unique",
                "--ignore-case",
                "--zero-terminated",
            ],
            &["--skip-fields", "--skip-chars", "--check-chars"],
        ),
        _ => false,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AwkMultiFile {
    StdinOnly,
    FilenameGuard,
    NrFnrGuard,
    Unsafe,
}

fn awk_v_flag_is_safe(words: &[ShellWord], i: usize) -> bool {
    const BAD_AWK_VARS: &[&str] = &["FILENAME", "NR", "FNR", "RS", "ORS", "OFS", "FS"];
    let lit = words[i].literal.as_str();
    let assign = if matches!(lit, "-v" | "--assign") {
        words.get(i + 1).map(|w| w.literal.as_str()).unwrap_or("")
    } else if let Some(r) = lit.strip_prefix("-v") {
        r
    } else if let Some(r) = lit.strip_prefix("--assign=") {
        r
    } else {
        return true;
    };
    let lhs = assign.split_once('=').map_or(assign, |(l, _)| l);
    !BAD_AWK_VARS.contains(&lhs)
}

fn awk_array_key_is_safe(key: &str) -> bool {
    const BAD_KEY: &[&str] = &[
        "system", "getline", "print", "printf", "ORS", "OFS", "RS", "FS", "FILENAME", "NR", "FNR",
    ];
    !key.is_empty()
        && !key.contains(['=', ';', '#', '\n', '\r', '"', '\''])
        && !BAD_KEY.iter().any(|kw| word_pos(key, kw).is_some())
}

fn awk_array_insert_stmt_is_safe(stmt: &str) -> bool {
    const BAD_ARR: &[&str] = &[
        "if", "else", "while", "for", "do", "exit", "break", "continue", "return", "delete",
        "print", "printf", "sub", "gsub", "gensub", "next",
    ];
    let Some((arr, rest)) = stmt.split_once('[') else {
        return false;
    };
    let arr_ok = !arr.is_empty()
        && arr
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_lowercase() || b == b'_')
        && arr
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        && !BAD_ARR.contains(&arr);
    let Some((key, after)) = rest.rsplit_once(']') else {
        return false;
    };
    let after = after.trim();
    let rhs_ok = after.is_empty()
        || after.strip_prefix('=').is_some_and(|v| {
            let v = v.trim();
            !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit())
        });
    arr_ok && awk_array_key_is_safe(key) && rhs_ok
}

fn awk_guard_body_is_safe(body: &str) -> bool {
    if body.contains(['{', '}', '?', ':', '#', '\n', '\r', '"', '\''])
        || body.contains("&&")
        || body.contains("||")
    {
        return false;
    }
    let stmts: Vec<&str> = body
        .split(';')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    stmts.last() == Some(&"next")
        && stmts[..stmts.len() - 1]
            .iter()
            .all(|s| awk_array_insert_stmt_is_safe(s))
}

fn awk_guard_tail_is_safe(tail: &str) -> bool {
    const FORBIDDEN_TAIL: &[&str] = &[
        "print", "printf", "sub", "gsub", "gensub", "ORS", "OFS", "RS", "FS", "FILENAME", "NR",
        "FNR",
    ];
    if tail.contains(['{', '}', '#', '\n', '\r']) || tail.contains("++") || tail.contains("--") {
        return false;
    }
    if FORBIDDEN_TAIL.iter().any(|kw| word_pos(tail, kw).is_some()) {
        return false;
    }
    let stripped = tail
        .replace("!=", " ")
        .replace("==", " ")
        .replace("<=", " ")
        .replace(">=", " ");
    !stripped.contains('=')
}

fn awk_prog_index(words: &[ShellWord]) -> Option<usize> {
    let mut i = 1;
    while i < words.len() {
        let lit = words[i].literal.as_str();
        if lit == "--" {
            return Some(i + 1);
        }
        if !lit.starts_with('-') || lit == "-" {
            return Some(i);
        }
        if !awk_v_flag_is_safe(words, i) {
            return None;
        }
        i = awk_flag_advance(words, i)?;
    }
    None
}

fn awk_multi_file_kind(u: &ScriptCommand) -> AwkMultiFile {
    let words = u.words();
    let Some(i) = awk_prog_index(words) else {
        return AwkMultiFile::Unsafe;
    };
    let Some(prog_w) = words.get(i) else {
        return AwkMultiFile::Unsafe;
    };
    let operands = &words[i + 1..];
    if operands.is_empty() || (operands.len() == 1 && operands[0].literal == "-") {
        return AwkMultiFile::StdinOnly;
    }
    if operands.last().is_none_or(|w| w.literal != "-") || !operands.iter().all(awk_operand_is_safe)
    {
        return AwkMultiFile::Unsafe;
    }
    let Some((cond, rest)) = prog_w.literal.split_once('{') else {
        return AwkMultiFile::Unsafe;
    };
    let Some((body, tail)) = rest.split_once('}') else {
        return AwkMultiFile::Unsafe;
    };
    if !awk_guard_body_is_safe(body) || !awk_guard_tail_is_safe(tail) {
        return AwkMultiFile::Unsafe;
    }
    let compact: String = cond.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    match compact.as_str() {
        "FILENAME!=\"-\"" => AwkMultiFile::FilenameGuard,
        "NR==FNR" => AwkMultiFile::NrFnrGuard,
        _ => AwkMultiFile::Unsafe,
    }
}

fn pipe_filter_is_safe(u: &ScriptCommand) -> bool {
    let Some(name) = bare_cmd_name(u) else {
        return false;
    };
    if !SAFE_PIPE_FILTERS.contains(&name) {
        return false;
    }
    if name != "awk" {
        return non_awk_filter_is_safe(name, u.words());
    }
    const FORBIDDEN_AWK: &[&str] = &[
        "system", "getline", "|", "ENVIRON", "ARGV", "SYMTAB", "FUNCTAB", "@",
    ];
    awk_program_is_literal(u)
        && awk_multi_file_kind(u) != AwkMultiFile::Unsafe
        && u.words().iter().all(|w| {
            FORBIDDEN_AWK
                .iter()
                .all(|tok| !w.raw.contains(tok) && !w.literal.contains(tok))
        })
}

const SAFE_FIND_CAT_CMDS: &[&str] = &[
    ":",
    "true",
    "false",
    "test",
    "[",
    "[[",
    "set",
    "unset",
    "shift",
    "return",
    "exit",
    "break",
    "continue",
    "cd",
    "pwd",
    "local",
    "readonly",
    "declare",
    "typeset",
    "export",
    "read",
    "echo",
    "printf",
    "trap",
    "find",
    "cat",
    "head",
    "tail",
    "grep",
    "egrep",
    "fgrep",
    "cut",
    "tr",
    "wc",
    "rev",
    "dirname",
    "basename",
    "readlink",
    "realpath",
    "stat",
    "ls",
    "id",
    "whoami",
    "uname",
    "hostname",
    "date",
    "sleep",
    "sha256sum",
    "md5sum",
    "cksum",
    "pgrep",
    "pidof",
    "ps",
    "systemctl",
    "mktemp",
    "mkdir",
    "rm",
    "rmdir",
];

fn has_file_write_flag(w: &ShellWord, is_grep: bool) -> bool {
    if w.role == WordRole::RedirectTarget {
        return false;
    }
    let lit = w.literal.as_str();
    let short_o = !is_grep && lit.starts_with('-') && !lit.starts_with("--") && lit.contains('o');
    let short_i = !is_grep && lit.starts_with("-i");
    short_o
        || short_i
        || matches!(
            lit,
            "-O" | "--in-place" | "-fprint" | "-fprint0" | "-fprintf" | "-fls"
        )
        || lit.starts_with("-O")
        || lit.starts_with("--output")
        || lit.starts_with("--in-place=")
}

fn cmd_can_write_files_for_find_cat(
    o: &ScriptCommand,
    ctx: &Ctx,
    script: &Script<'_>,
    producer_cmds: &[&ScriptCommand],
    filter_cmds: &[&ScriptCommand],
) -> bool {
    let is_grep = matches!(o.command.name.as_deref(), Some("grep" | "egrep" | "fgrep"));
    if o.words().iter().any(|w| has_file_write_flag(w, is_grep)) {
        return true;
    }
    let has_disallowed_wrapper = o.words().iter().any(|w| {
        w.role != WordRole::RedirectTarget && {
            let base = w.literal.rsplit('/').next().unwrap_or(&w.literal);
            matches!(base, "xargs" | "env" | "sudo" | "doas" | "busybox")
        }
    });
    if has_disallowed_wrapper {
        return true;
    }
    let in_verified_pipe = producer_cmds
        .iter()
        .chain(filter_cmds.iter())
        .any(|u| u.start() == o.start() && u.pipeline == o.pipeline && u.stage == o.stage);
    if in_verified_pipe || is_safe_bin_override_cmd(o, ctx, script.source()) {
        return false;
    }
    let Some(name) = o.command.name.as_deref() else {
        return false;
    };
    if name == "find"
        && o.words()
            .iter()
            .any(|w| matches!(w.literal.as_str(), "-exec" | "-execdir" | "-ok" | "-okdir"))
    {
        return true;
    }
    !SAFE_FIND_CAT_CMDS.contains(&name)
}

fn redirect_is_safe_stderr(o: &ScriptCommand, source: &str, pos: usize) -> bool {
    let out_count = o.redirects.iter().filter(|&&(op, _)| op == b'>').count();
    if out_count == 1 && source.get(pos..pos + 3) == Some(">&2") {
        return true;
    }
    let is_fd2 = source.as_bytes().get(pos.wrapping_sub(1)) == Some(&b'2')
        && !source
            .as_bytes()
            .get(pos.wrapping_sub(2))
            .is_some_and(u8::is_ascii_digit);
    if !is_fd2 {
        return false;
    }
    let after = source
        .get(pos + 1..)
        .unwrap_or("")
        .trim_start_matches([' ', '\t']);
    after.strip_prefix("/dev/null").is_some_and(|rest| {
        rest.is_empty()
            || matches!(
                rest.as_bytes()[0],
                b' ' | b'\t' | b'\n' | b'\r' | b';' | b'|' | b'&' | b')'
            )
    })
}

fn cmd_writes_via_redirect(o: &ScriptCommand, source: &str, exec_cat_name: Option<&str>) -> bool {
    let has_file_out = o
        .redirects
        .iter()
        .any(|&(op, pos)| op == b'>' && !redirect_is_safe_stderr(o, source, pos));
    if !has_file_out {
        return false;
    }
    let is_numeric_echo = o.is_named("echo")
        && o.words().iter().all(|w| match w.role {
            WordRole::CommandName => {
                w.expansions.is_empty() && w.substitutions.is_empty() && w.literal == "echo"
            }
            WordRole::Argument => {
                w.expansions.is_empty()
                    && w.substitutions.is_empty()
                    && !has_dollar_quote(w)
                    && !w.literal.is_empty()
                    && w.literal.bytes().all(|b| b.is_ascii_digit() || b == b'-')
            }
            _ => true,
        });
    let touches_cat_target = exec_cat_name.is_some_and(|name| {
        o.words()
            .iter()
            .any(|w| w.role == WordRole::RedirectTarget && w.literal.contains(name))
    });
    !is_numeric_echo || touches_cat_target
}

fn find_exec_cat_target_name<'a>(producer_cmds: &[&'a ScriptCommand]) -> Option<&'a str> {
    producer_cmds.iter().find_map(|u| {
        if bare_cmd_name(u) != Some("find") {
            return None;
        }
        u.words()
            .windows(2)
            .find(|p| p[0].literal == "-name")
            .map(|p| p[1].literal.as_str())
    })
}

fn script_exports_external(script: &Script<'_>, ctx: &Ctx) -> bool {
    ctx.current.values().any(|&k| k == TaintKind::External)
        && script.commands().iter().any(|o| {
            o.words().iter().any(|w| {
                w.role != WordRole::RedirectTarget
                    && matches!(w.literal.as_str(), "export" | "allexport" | "-a")
            })
        })
}

fn is_safe_local_find_read(script: &Script<'_>, ctx: &Ctx, line_1based: usize) -> bool {
    if !script_allows_safe_find(script, ctx) {
        return false;
    }
    let code_cmds: Vec<&ScriptCommand> = script.code().collect();
    let reads: Vec<&ScriptCommand> = code_cmds
        .iter()
        .copied()
        .filter(|r| {
            r.is_named("read")
                && r.words().iter().any(|w| {
                    w.role == WordRole::CommandName
                        && script.position(w.col.saturating_sub(1)).0 == line_1based
                })
        })
        .collect();
    if reads.is_empty() {
        return false;
    }
    reads.iter().all(|r| {
        if !read_stage_clean(r, &code_cmds, script, line_1based) {
            return false;
        }
        let Some((producer_cmds, filter_cmds)) =
            split_find_producers_and_filters(r, &code_cmds, script)
        else {
            return false;
        };
        if !(1..r.stage).all(|s| filter_cmds.iter().any(|u| u.stage == s)) {
            return false;
        }
        let has_find = producer_cmds
            .iter()
            .any(|u| bare_cmd_name(u) == Some("find"));
        let has_exec_cat = producer_cmds.iter().any(|u| is_find_exec_cat(u));
        let has_file_reader = has_exec_cat
            || filter_cmds.iter().any(|u| {
                bare_cmd_name(u) == Some("awk")
                    && awk_multi_file_kind(u) == AwkMultiFile::NrFnrGuard
            });
        let exec_cat_name = has_exec_cat
            .then(|| find_exec_cat_target_name(&producer_cmds))
            .flatten();
        let symlink_risk = has_file_reader
            && (script.commands_that_run().any(|o| {
                cmd_can_write_files_for_find_cat(o, ctx, script, &producer_cmds, &filter_cmds)
                    || cmd_writes_via_redirect(o, script.source(), exec_cat_name)
            }) || script_exports_external(script, ctx));
        let producers_ok = has_find
            && !symlink_risk
            && producer_cmds
                .iter()
                .all(|u| find_producer_is_safe(u, has_exec_cat));
        let filters_ok = filter_cmds.iter().all(|u| pipe_filter_is_safe(u));

        producers_ok
            && filters_ok
            && producer_cmds
                .iter()
                .chain(filter_cmds.iter())
                .all(|u| upstream_cmd_clean(u, ctx))
    })
}

/// Replace every quoted region with a single opaque token, so that
/// `read -p "enter a name: " answer` still tokenises as three words.
fn mask_quoted(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut quote: Option<char> = None;
    for c in text.chars() {
        match quote {
            Some(q) if c == q => {
                quote = None;
                out.push('\u{1}');
            }
            Some(_) => {}
            None if c == '"' || c == '\'' => quote = Some(c),
            None => out.push(c),
        }
    }
    out
}

fn read_command_args(line: &str) -> Option<&str> {
    for cmd in READ_COMMANDS {
        if let Some(pos) = word_pos(line, cmd) {
            return line.get(pos + cmd.len()..);
        }
    }
    None
}

fn apply_single_for_loop(ctx: &mut Ctx, stmt: &str, from: usize) -> bool {
    let words = split_statement_words(stmt);
    let Some(first) = words
        .iter()
        .position(|w| !is_assign_head_skip(w.trim_start_matches(['(', '{'])))
    else {
        return false;
    };
    let head = words[first].trim_start_matches(['(', '{']);
    if !matches!(head, "for" | "select") {
        return false;
    }
    let Some(&name) = words.get(first + 1) else {
        return false;
    };
    if !is_valid_name(name) {
        return false;
    }
    let kind = if words.get(first + 2) == Some(&"in") {
        let joined = words[first + 3..].join(" ");
        rhs_taint(ctx, &joined)
    } else {
        ctx.get("@")
    };
    ctx.set(name.to_string(), kind, from);
    true
}

fn apply_for_loop(ctx: &mut Ctx, line: &str, from: usize) -> bool {
    let mut cur = line;
    let mut any = false;
    while !cur.is_empty() {
        let stmt = first_statement(cur);
        if apply_single_for_loop(ctx, stmt, from) {
            any = true;
        }
        cur = next_statement_tail(cur);
    }
    any
}

// ---------------------------------------------------------------------------
// guard recognition (pre-pass)
// ---------------------------------------------------------------------------

/// `line_index -> variables cleared from the NEXT line onward`.
///
/// Guards inside a function body are ignored: they constrain the function's
/// own parameters, not the whole script.
fn guard_untaints(lines: &[&str], in_function: &HashSet<usize>) -> HashMap<usize, Vec<String>> {
    let mut out: HashMap<usize, Vec<String>> = HashMap::new();
    for idx in 0..lines.len() {
        if in_function.contains(&idx) {
            continue;
        }
        if let Some(var) = inline_guard(lines[idx]) {
            out.entry(idx).or_default().push(var);
            continue;
        }
        if let Some((end, var)) = block_guard(lines, idx) {
            out.entry(end).or_default().push(var);
        }
    }
    out
}

/// A guard written on a single line: `[[ "$V" == *..* ]] && exit 1`, or a
/// one-line `case … esac`.
fn inline_guard(line: &str) -> Option<String> {
    let subject = var_names(line).into_iter().next()?;
    if is_inline_case(line) {
        return case_rejects_traversal(line).then_some(subject);
    }
    if !line_tests_traversal(line) || !line_hard_fails(line) {
        return None;
    }
    Some(subject)
}

fn is_inline_case(line: &str) -> bool {
    let code = bare_code(line);
    code.contains("case ") && code.contains("esac")
}

/// A multi-line `case … esac` or `if … fi` guard. Returns the index of the
/// closing line (the guard dominates everything after it) and the subject.
fn block_guard(lines: &[&str], idx: usize) -> Option<(usize, String)> {
    let trimmed = lines.get(idx)?.trim();
    if trimmed.starts_with("case ") && trimmed.ends_with(" in") {
        return guard_block(lines, idx, "esac", case_rejects_traversal);
    }
    if is_if_opener(trimmed) && line_tests_traversal(trimmed) {
        return guard_block(lines, idx, "fi", then_branch_rejects);
    }
    None
}

fn is_if_opener(trimmed: &str) -> bool {
    trimmed.starts_with("if ") || trimmed.starts_with("elif ")
}

/// Delimit the block opened at `idx` and hand its text to `rejects`.
fn guard_block(
    lines: &[&str],
    idx: usize,
    closer: &str,
    rejects: impl Fn(&str) -> bool,
) -> Option<(usize, String)> {
    let subject = var_names(lines.get(idx)?).into_iter().next()?;
    let end = find_closer(lines, idx, closer)?;
    let body = lines.get(idx..=end)?.join("\n");
    rejects(&body).then_some((end, subject))
}

/// Does some `case` arm both *match* a traversal pattern and abort?
///
/// GH-227: the previous implementation asked whether the block contained a
/// traversal pattern anywhere and a rejection anywhere — two independent
/// `any()`s. A stock dispatcher (`*/*) echo …;; *) exit 1;;`) satisfied both
/// and cleared the taint on its subject. `;;` terminates an arm, so splitting
/// on it puts the pattern and the rejection that must pair in one chunk.
fn case_rejects_traversal(text: &str) -> bool {
    bare_code(text).split(";;").any(arm_rejects_traversal)
}

fn arm_rejects_traversal(arm: &str) -> bool {
    line_is_traversal_case_arm(arm) && text_hard_fails(&code_only(arm))
}

/// Does the branch the traversal test selects abort?
///
/// GH-227: crediting an `exit` from the `else` branch made the *absence* of a
/// rejection on the guarded path look like a guard, so the scan stops at the
/// first `else`/`elif`.
fn then_branch_rejects(text: &str) -> bool {
    for stmt in statements(&code_only(text)) {
        if opens_other_branch(stmt) {
            return false;
        }
        if statement_hard_fails(stmt) {
            return true;
        }
    }
    false
}

fn opens_other_branch(stmt: &str) -> bool {
    matches!(stmt.split_whitespace().next(), Some("else") | Some("elif"))
}

fn find_closer(lines: &[&str], start: usize, closer: &str) -> Option<usize> {
    let last = lines.len().checked_sub(1)?;
    let cap = (start + GUARD_BLOCK_CAP).min(last);
    (start..=cap).find(|idx| lines.get(*idx).is_some_and(|l| line_closes(l, closer)))
}

fn line_closes(line: &str, closer: &str) -> bool {
    let trimmed = line.trim();
    trimmed == closer
        || trimmed.starts_with(&format!("{closer} "))
        || trimmed.ends_with(&format!(" {closer}"))
        || trimmed.ends_with(&format!(";{closer}"))
}

/// Text that looks like a path-traversal pattern.
fn line_has_traversal_pattern(line: &str) -> bool {
    line.contains("..")
        || line.contains("\\.\\.")
        || line.contains("/*")
        || line.contains("realpath")
        || line.contains("readlink")
}

fn line_has_test(line: &str) -> bool {
    line.contains("==")
        || line.contains("!=")
        || line.contains("=~")
        || line.contains("case ")
        || line.contains("grep")
}

/// The line compares something against a traversal pattern.
fn line_tests_traversal(line: &str) -> bool {
    line_has_traversal_pattern(line) && line_has_test(line)
}

/// A `case` arm whose *pattern* is a traversal pattern, e.g. `*..*|/*) exit 1`.
///
/// In a `case` block the comparison is implicit, so `line_has_test` never
/// matches the arm itself — the pattern has to be read out of the arm label.
fn line_is_traversal_case_arm(line: &str) -> bool {
    match line.split_once(')') {
        Some((pattern, _)) => line_has_traversal_pattern(pattern),
        None => false,
    }
}

/// The line abandons the current path. A guard that only prints a message is
/// not a guard. `continue` counts: inside a loop it skips the body, which is
/// the loop-shaped spelling of "reject this input".
///
/// GH-227: the rejection must be a *command*, not a word. Substring matching
/// made `echo "set STRICT=1 to exit on this"` — and `# should we exit here?` —
/// indistinguishable from `exit 1`, so a warn-only path check silenced
/// SEC010/SEC014 for the rest of the file. A control any mention defeats is not
/// a control.
fn line_hard_fails(line: &str) -> bool {
    text_hard_fails(&code_only(line))
}

fn text_hard_fails(code: &str) -> bool {
    statements(code).any(statement_hard_fails)
}

fn statement_hard_fails(stmt: &str) -> bool {
    match command_word(stmt) {
        Some((cmd, arg)) => command_hard_fails(cmd, arg),
        None => false,
    }
}

/// `exit 0` and `return 0` report success — they are not rejections.
fn command_hard_fails(cmd: &str, arg: Option<&str>) -> bool {
    match cmd {
        "exit" => arg != Some("0"),
        "return" => arg.is_some_and(|status| status != "0"),
        "continue" | "die" | "fatal" | "abort" => true,
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// validator functions (pre-pass)
// ---------------------------------------------------------------------------

/// Names of functions defined in this file whose body actually validates a
/// path — i.e. tests for a traversal pattern **and** aborts.
///
/// GH-227: the previous implementation trusted the function's *name*, so
/// `validate_path() { :; }` silenced the rule. A control any rename defeats is
/// not a control.
fn collect_validator_functions(lines: &[&str]) -> HashSet<String> {
    let mut out = HashSet::new();
    let mut idx = 0;
    while idx < lines.len() {
        let Some(name) = lines.get(idx).and_then(|l| function_header(l)) else {
            idx += 1;
            continue;
        };
        let end = function_end(lines, idx);
        if lines.get(idx..=end).is_some_and(body_is_path_validator) {
            out.insert(name);
        }
        idx = end + 1;
    }
    out
}

/// GH-227: the same any-line ∧ any-line flaw one level down. A function that
/// *warns* on traversal and *exits* on something unrelated was registered as a
/// validator — the realistic shape of a permissive one. The body must contain a
/// guard that does both, which is exactly what [`inline_guard`] and
/// [`block_guard`] already decide.
fn body_is_path_validator(body: &[&str]) -> bool {
    (0..body.len()).any(|idx| body_line_guards(body, idx))
}

fn body_line_guards(body: &[&str], idx: usize) -> bool {
    match body.get(idx) {
        Some(line) => inline_guard(line).is_some() || block_guard(body, idx).is_some(),
        None => false,
    }
}

/// 0-based indices of every line belonging to a function definition.
fn function_body_lines(lines: &[&str]) -> HashSet<usize> {
    let mut out = HashSet::new();
    let mut idx = 0;
    while idx < lines.len() {
        if lines.get(idx).and_then(|l| function_header(l)).is_none() {
            idx += 1;
            continue;
        }
        let end = function_end(lines, idx);
        out.extend(idx..=end);
        idx = end + 1;
    }
    out
}

/// Name of the function defined on this line, if any.
fn function_header(line: &str) -> Option<String> {
    let trimmed = line.trim();
    let trimmed = match trimmed.strip_prefix("function ") {
        Some(rest) => rest.trim_start(),
        None => trimmed,
    };
    let paren = trimmed.find("()")?;
    let name = trimmed.get(..paren)?.trim();
    if !is_valid_name(name) {
        return None;
    }
    Some(name.to_string())
}

/// Index of the line closing the function opened at `start`.
pub(crate) fn function_end(lines: &[&str], start: usize) -> usize {
    let last = lines.len().saturating_sub(1);
    let cap = (start + FUNCTION_BODY_CAP).min(last);
    let mut depth: i32 = 0;
    for idx in start..=cap {
        depth += brace_delta(lines.get(idx).copied().unwrap_or(""));
        if depth > 0 {
            continue;
        }
        if idx > start || lines.get(idx).is_some_and(|l| l.contains('}')) {
            return idx;
        }
    }
    cap
}

fn brace_delta(line: &str) -> i32 {
    let opens = line.matches('{').count() as i32;
    let closes = line.matches('}').count() as i32;
    opens - closes
}

/// Variable passed to a call of an in-file validator function.
///
/// A call to a function that is **not defined in this file** returns `None`:
/// we cannot read its body, so it is not evidence of anything.
fn validator_call_var(line: &str, validators: &HashSet<String>) -> Option<String> {
    if validators.is_empty() || function_header(line).is_some() {
        return None;
    }
    let trimmed = line.trim();
    let head = trimmed.split_whitespace().next()?;
    if !validators.contains(head) {
        return None;
    }
    var_names(trimmed).into_iter().next()
}

/// Position of `word` in `line` when it appears as a whole word.
pub(crate) fn word_pos(line: &str, word: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(rel) = line.get(from..)?.find(word) {
        let pos = from + rel;
        if word_boundaries_ok(line.as_bytes(), pos, word.len()) {
            return Some(pos);
        }
        from = pos + 1;
    }
    None
}

fn word_boundaries_ok(bytes: &[u8], pos: usize, len: usize) -> bool {
    let before_ok = pos == 0 || !is_name_byte(bytes[pos - 1]);
    let after_ok = match bytes.get(pos + len) {
        None => true,
        Some(b) => !is_name_byte(*b),
    };
    before_ok && after_ok
}

// ---------------------------------------------------------------------------
// KNOWN LIMITATIONS (accepted false negatives, by design)
//
// * Cross-file: variables set by a `source`d file are `Ambient`, never
//   `External` — so they warn, they never break a build.
// * Path insensitivity: a guard inside an `if` branch untaints unconditionally
//   from the block's end. Favours a false negative over a false positive.
// * Assignments are merged, not joined: a conditional assignment takes the
//   maximum of its own value and the variable's prior taint, so the result no
//   longer depends on the textual order of the branches — but there is still no
//   per-branch state, so a variable tainted in one branch reads as tainted in
//   the other one too (over-tainting — conservative).
// * No back edges: a reassignment textually *after* a use is not seen. Loops
//   that re-taint on the second iteration are missed.
// * Function scope is flattened: `$1` inside a function body is treated as the
//   script's `$1` (over-tainting — conservative).
// * Arrays and namerefs are tracked by base name only.
// * `eval` bodies are not analysed; `${!x}` is pessimistically `External`.
// * `X=$(cat /some/file)` is `Clean`; `$(cat)`, `$(cat -)`, `$(cat /dev/stdin)`
//   and `$(cat <&0)` read stdin and are `External` (GH-336). Otherwise only `EXTERNAL_DATA_CMDS` and nested
//   tainted variables mark a substitution external. Reading a path out of a
//   config file therefore does not taint it; the file's own contents are
//   treated as script-owned data. This is deliberate: the alternative marks
//   every `$(…)` external and reintroduces the noise GH-227 removed.
// * Command substitutions are read one physical line at a time, so a `$(…)`
//   that spans lines — a here-document body inside one, in particular — is
//   invisible to `cmd_sub_taint`: `P=$(cat <<EOF … $1 … EOF)` reads `Clean`.
// * `var_names` ignores single-quoted literals on balanced lines and fails
//   closed to `raw_var_names` on multi-line quotes, unbalanced quotes, `$'`,
//   backticks, `case`, and complex `${...}` expansions.
// ---------------------------------------------------------------------------

#[cfg(test)]
#[path = "taint_tests.rs"]
mod tests;

#[cfg(test)]
mod taint_script_tests {
    use super::*;

    #[test]
    fn test_var_names_single_quotes_and_fail_closed() {
        assert!(var_names("awk '{print $1}' /etc/hosts").is_empty());
        assert!(var_names("x=\"$(awk '{print $1}' /etc/hosts)\"").is_empty());
        assert_eq!(var_names("awk \"{print $1}\" /etc/hosts"), vec!["1"]);
        assert_eq!(var_names("x=$'a\\'b'\"$1\""), vec!["1"]);
        assert_eq!(var_names("x=\"$(echo case) ' $1\""), vec!["1"]);
        assert_eq!(
            var_names("x=\"$(case a in a) echo \"$(echo ok)\" \"it's $1\";; esac)\""),
            vec!["1"]
        );
        assert_eq!(var_names("x=\"`: \"'\"`$1\""), vec!["1"]);
        assert_eq!(var_names("x=\"${y+\"'\"}$1\""), vec!["y", "1"]);
        assert_eq!(
            var_names("unit=\"$(systemctl list-unit-files \"actions.${seat}.service\" | awk 'NR == 1 { print $1 }')\""),
            vec!["seat"]
        );
    }

    #[test]
    fn test_has_external_cmd_paths_and_wrappers() {
        assert!(!has_external_cmd("mktemp ~/.ssh/.tmpkey.XXXXXX"));
        assert!(!has_external_cmd("ssh-keygen -lf /tmp/k"));
        assert!(!has_external_cmd("cat /etc/ssh/sshd_config"));
        for cmd in [
            "ssh-keyscan example.org",
            "/usr/bin/curl -s https://example.org/p",
            "\"/usr/bin/curl\" -s https://example.org/p",
            "'/usr/bin/ssh' host cat p",
            "/usr/bin/env curl -s https://example.org/p",
            "sudo -u root curl -s https://example.org/p",
            "2>/dev/null curl -s https://example.org/p",
            "UA=\"Mozilla 5.0\" curl -s https://example.org/p",
            "eval curl -s https://example.org/p",
            "sh -c 'curl -s https://example.org/p'",
            "./curl -s https://example.org/p",
            "\\curl -s https://example.org/p",
            "if curl -s https://example.org/p; then :; fi",
            "case a in a) curl -s https://example.org/p;; esac",
            "a=.ssh; \"${a#.}\" host cat p",
            "a=ssh/; \"${a%/}\" host cat p",
            "a=ssh-keygen; \"${a%-keygen}\" host cat p",
            "$(dirname ssh/x) host cat /tmp/path",
            "IFS=/; s=ssh/; $s host cat /tmp/path",
            "$(printf '%s' ssh-keygen | cut -c1-3) host cat /tmp/path",
            "$(basename /ssh/) host cat /tmp/p",
            "$(cut -c2-4 <<< /ssh/) host cat /tmp/p",
            "$(: \")\"; $(basename $(: \")\"; dirname /ssh/x)) host cat /tmp/p",
        ] {
            assert!(has_external_cmd(cmd), "must detect external cmd: {cmd}");
        }
    }

    #[test]
    fn test_find_pipe_read_allowlist_and_bypasses() {
        let safe_cases = [
            "find /tmp -type f | while read -r f; do\n  echo \"$f\"\ndone\n",
            "find /tmp -type f | while IFS= read -r f; do\n  echo \"$f\"\ndone\n",
            "find /tmp -type f | until read -r f; do\n  echo \"$f\"\ndone\n",
            "d=/tmp/work\n(cd \"$d\" && find . -type f) | cut -f2 | while read -r f; do\n  echo \"$f\"\ndone\n",
            "d=/tmp/work\n(cd \"$d\" && find . -type f) | cut -f2 \\\n  | awk '{print $1}' | while read -r f; do\n  echo \"$f\"\ndone\n",
            "d=/tmp/work\nl=/tmp/locks\n(cd \"$d\" && find . ! -type d) | cut -c3- | awk 'NR==FNR{a[$2];next} !($0 in a)' \"$l\"/*.sha256 - | while read -r f; do\n  echo \"$f\"\ndone\n",
            "find \"${CGROUP_ROOT:-/sys/fs/cgroup}/user.slice\" -name cgroup.procs -exec cat {} + | while read -r f; do\n  echo \"$f\"\ndone\n",
            "new=$(mktemp -d /tmp/x.XXXXXX)\ntrap 'rm -rf \"${new:?}\"' EXIT\nd=/tmp/work\nl=/tmp/locks\n(cd \"$d\" && find . ! -type d) | cut -c3- | awk 'NR==FNR{a[$2];next} !($0 in a)' \"$l\"/*.sha256 - | while read -r f; do\n  echo \"$f\"\ndone\n",
            "if [[ \"$x\" == foo ]]; then\nfind /tmp -type f | while read -r f; do\n  echo \"$f\"\ndone\nfi\n",
            "proc=${PROC_ROOT:-/proc}\n\"${SSHD_BIN:-/usr/sbin/sshd}\" -t || exit 1\nif [ \"$x\" = 1 ]; then echo ok; fi\nfind \"${CGROUP_ROOT:-/sys/fs/cgroup}/user.slice/user-1000.slice\" -name cgroup.procs -exec cat {} + | while read -r f; do\n  echo \"$f\"\ndone\n",
        ];
        for s in safe_cases {
            let last_body = s.lines().count() - 2;
            assert_eq!(
                analyze(s).var_taint(last_body, "f"),
                TaintKind::Ambient,
                "expected Ambient for:\n{s}"
            );
        }

        let bad_cases = [
            ": # ; find /tmp -type f | \\\nread -r f\necho \"$f\"\n",
            "echo $'a\\'|'; curl -s https://example.org/l | while read -r f; do\n  echo \"$f\"\ndone\n",
            "x=a; case \"$x\" in a|b) read -r f;; esac\necho \"$f\"\n",
            "echo ok | true & read -r f\necho \"$f\"\n",
            "head - | while read -r f; do\n  echo \"$f\"\ndone\n",
            "head -n 10 <&0 | while read -r f; do\n  echo \"$f\"\ndone\n",
            "tee /tmp/log | while read -r f; do\n  echo \"$f\"\ndone\n",
            "jq -r . | while read -r f; do\n  echo \"$f\"\ndone\n",
            "(head -n 10) | while read -r f; do\n  echo \"$f\"\ndone\n",
            "exec 3<&0\nfind /dev/null | head -n 10 <&3 | while read -r f; do\n  echo \"$f\"\ndone\n",
            "find /tmp -maxdepth 0 | python3 -c \"print(1)\" | while read -r f; do\n  echo \"$f\"\ndone\n",
            "exec 3<&0\nfind /dev/null | while read -r f <&3; do\n  echo \"$f\"\ndone\n",
            "find /tmp -type f | while read -r f <<< \"$1\"; do\n  echo \"$f\"\ndone\n",
            "find /dev/null -exec sh -c 'head -n 100' + | while read -r f; do\n  echo \"$f\"\ndone\n",
            "find /dev/null -exec cat - {} + | while read -r f; do\n  echo \"$f\"\ndone\n",
            "find /dev/null -exec cat /dev/stdin {} + | while read -r f; do\n  echo \"$f\"\ndone\n",
            "find /dev/null | : \"`: \"'\"`\" ; read -r f # '\necho \"$f\"\n",
            "curl -s https://example.org/list \\\n  | while read -r f; do\n  echo \"$f\"\ndone\n",
            "(printf '%s\\n' \"$1\"; (find /dev/null)) | cut -c1- | while read -r f; do\n  echo \"$f\"\ndone\n",
            "find /tmp -type f | while read -r f; do\n  echo \"$f\"\ndone <<< \"$1\"\n",
            "exec 3<&0\nfind /dev/null | while read -r f; do\n  echo \"$f\"\ndone <&3\n",
            "find /dev/stdin -exec cat {} + | while read -r f; do\n  echo \"$f\"\ndone\n",
            "find -files0-from - | while read -r f; do\n  echo \"$f\"\ndone\n",
            "export TARGET=\"$1\"\nfind /dev/null | awk 'BEGIN { print ENVIRON[\"TARGET\"] }' | while read -r f; do\n  echo \"$f\"\ndone\n",
            "exec 3<&0\nfind /dev/null | cut -c1- /dev/fd/3 | while read -r f; do\n  echo \"$f\"\ndone\n",
            "export TARGET=\"$1\"\ne=-exec\nfind /dev/null \"$e\" sh -c 'printf \"%s\\n\" \"$TARGET\"' \\; | while read -r f; do\n  echo \"$f\"\ndone\n",
            "d=\"$1\"; find \"$d\" -type f | while read -r f; do\n  echo \"$f\"\ndone\n",
            "eval find '/dev/null; printf \"%s\\n\" \"$1\"' | while read -r f; do\n  echo \"$f\"\ndone\n",
            "find /dev/null | eval cut '; printf \"%s\\n\" \"$1\"' | while read -r f; do\n  echo \"$f\"\ndone\n",
            "exec 3<&0\nfind /dev/null | while read -u 3 -r f; do\n  echo \"$f\"\ndone\n",
            "find /dev/null | sed 's/.*/printf %s \"$TARGET\"/e' | while read -r f; do\n  echo \"$f\"\ndone\n",
            "find /dev/null | awk 'BEGIN { print SYMTAB[\"ENV\" \"IRON\"][\"TARGET\"] }' | while read -r f; do\n  echo \"$f\"\ndone\n",
            "e=-exec\nfind \"$e\" sh -c 'printf \"%s\\n\" \"$TARGET\"' \\; | while read -r f; do\n  echo \"$f\"\ndone\n",
            "export d=\"$1\"; find \"$d\" -type f | while read -r f; do\n  echo \"$f\"\ndone\n",
            "find /dev//stdin -exec cat {} + | while read -r f; do\n  echo \"$f\"\ndone\n",
            "find /dev/null | cut -c1- /proc/thread-self/fd/3 | while read -r f; do\n  echo \"$f\"\ndone\n",
            "(cd /dev && find stdin -exec cat {} +) | while read -r f; do\n  echo \"$f\"\ndone\n",
            "find /dev/shm/../stdin -exec cat {} + | while read -r f; do\n  echo \"$f\"\ndone\n",
            "exec 3<&0\nfind /dev/null | cut -c1- /dev/shm/../fd/3 | while read -r f; do\n  echo \"$f\"\ndone\n",
            "export TARGET=\"$1\"\nfind /dev/null | grep -a '^TARGET=' /proc/self/environ | cut -d= -f2- | while read -r f; do\n  echo \"$f\"\ndone\n",
            "export TARGET=\"$1\"\nprog='BEGIN { print ENVIRON[\"TARGET\"] }'\nfind /dev/null | awk \"$prog\" | while read -r f; do\n  echo \"$f\"\ndone\n",
            "exec 3<&0\nfd=/dev/fd/3\nfind /dev/null | cut -c1- \"$fd\" | while read -r f; do\n  echo \"$f\"\ndone\n",
            "src=stdin\nfind \"/dev/$src\" -exec cat {} + | while read -r f; do\n  echo \"$f\"\ndone\n",
            "e=\"/dev/null -exec \"\nfind $e/bin/sh -c 'printf \"%s\\n\" \"$TARGET\"' \\; | while read -r f; do\n  echo \"$f\"\ndone\n",
            "e=-exec\nfind ${e:-\\}/} sh -c 'printf \"%s\\n\" \"$TARGET\"' \\; | while read -r f; do\n  echo \"$f\"\ndone\n",
            "find /tmp -type f | while read -r f; do\n  command -v { >/dev/null || true\n  echo \"$f\"\ndone <<< \"$1\"\n",
            "(\n  printf '%s\\n' \"$1\"\n  command -v } >/dev/null || true\n  (find /dev/null)\n) | while read -r f; do\n  echo \"$f\"\ndone\n",
            "find /etc/hosts /etc/passwd | while read -r f; do\n  echo \"$f\"\n  exec <<< \"$1\"\ndone\n",
            "TARGET=\"$1\"\nfind() { printf '%s\\n' \"$TARGET\"; }\nfind /dev/null | while read -r f; do\n  echo \"$f\"\ndone\n",
            "TARGET=\"$1\"\n:; find() { printf '%s\\n' \"$TARGET\"; }\nfind /dev/null | while read -r f; do\n  echo \"$f\"\ndone\n",
            "TARGET=\"$1\"\nfind ( ) { printf '%s\\n' \"$TARGET\"; }\nfind /dev/null | while read -r f; do\n  echo \"$f\"\ndone\n",
            "e=eval\n\"$e\" 'find() { printf \"%s\\n\" \"$1\"; }'\nfind /dev/null | while read -r f; do\n  echo \"$f\"\ndone\n",
            "e=exec\nfind /etc/hosts /etc/passwd | while read -r f; do\n  echo \"$f\"\n  \"$e\" <<< \"$1\"\ndone\n",
            "d=/dev\nfind \"$d/stdin\" -exec cat {} + | while read -r f; do\n  echo \"$f\"\ndone\n",
            "a=/de; b=v; d=\"$a$b\"\nfind \"$d/stdin\" -exec cat {} + | while read -r f; do\n  echo \"$f\"\ndone\n",
            "d=/dev\n(cd \"$d\" && find stdin -exec cat {} +) | while read -r f; do\n  echo \"$f\"\ndone\n",
            "find /d?v/stdin -exec cat {} + | while read -r f; do\n  echo \"$f\"\ndone\n",
            "fd=/dev/stdin\nfind /dev/null | awk '{print}' \"$fd\" | while read -r f; do\n  echo \"$f\"\ndone\n",
            "export TARGET=\"$1\"\np=/proc/self/environ\nfind /dev/null | awk 'BEGIN{RS=\"\\0\"} /^TARGET=/{print substr($0,8)}' \"$p\" | while read -r f; do\n  echo \"$f\"\ndone\n",
            "export TARGET=\"$1\"\nprog='BEGIN { print ENVIRON[\"TARGET\"] }'\nfind /dev/null | awk -e '1' -e \"$prog\" | while read -r f; do\n  echo \"$f\"\ndone\n",
            "find /dev/null | cut -c1- /d?v/stdin | while read -r f; do\n  echo \"$f\"\ndone\n",
            "find /tmp -type f | while read -r f; do\n  A=1 { 2>/dev/null || true\n  echo \"$f\"\ndone <<< \"$1\"\n",
            "find /tmp -type f | while read -r f; do\n  time command -v { >/dev/null 2>&1 || true\n  echo \"$f\"\ndone <<< \"$1\"\n",
            "TARGET=\"$1\"\nfunction find ( printf '%s\\n' \"$TARGET\" )\nfind /dev/null | while read -r f; do\n  echo \"$f\"\ndone\n",
            "find /tmp -type f | while read -r f; do\n  [[ { ]]\n  echo \"$f\"\ndone <<< \"$1\"\n",
            "if true; then\n  find /dev/null | while read -r f; do\n    time case a in a) :;; esac\n    echo \"$f\"\n  done <<< \"$1\"\nfi\n",
            "find /etc/hosts /etc/passwd | while read -r f; do\n  echo \"$f\"\n  mapfile -C 'exec <<< \"$1\" #' -c 1 <<< x\ndone\n",
            "find /etc/hosts /etc/passwd | while read -r f; do\n  echo \"$f\"\n  $'\\x65xec' <<< \"$1\"\ndone\n",
            "export TARGET=\"$1\"\ne=\"/dev/null -exec \"\nfind \"\"$e\"/bin/sh\" -c 'printf \"%s\\n\" \"$TARGET\"' \\; | while read -r f; do\n  echo \"$f\"\ndone\n",
            "export TARGET=\"$1\"\na='x=1 BEGIN{print(ENVIRON[\"TARGET\"])}'\nfind /dev/null | awk -v $a - | while read -r f; do\n  echo \"$f\"\ndone\n",
            "export TARGET=\"$1\"\np=\"/proc/self/environ \"\nfind /dev/null | awk 'BEGIN{RS=\"\\0\"} /^TARGET=/{print substr($0,8)}' \"\"$p\"\".a | while read -r f; do\n  echo \"$f\"\ndone\n",
            "find /var/log -name '*.log' | while read -r f; do\n  echo \"$f\"\n  $\"exec\" 0< /tmp/evil\ndone\n",
            "cd /proc; find /var/log | grep 'x' 'self/environ' | while read -r f; do\n  echo \"$f\"\ndone\n",
            "cd /proc; find /var/log | awk '{print}' self/environ | while read -r f; do\n  echo \"$f\"\ndone\n",
            "find /var/log | awk -b '{print}' | while read -r f; do\n  echo \"$f\"\ndone\n",
            "if true; then f=$1; fi; find /var/log | while read -r f; do\n  echo \"$f\"\ndone\n",
            "if true; then find() { echo \"$1\"; }; fi\nfind /var/log | while read -r f; do\n  echo \"$f\"\ndone\n",
            "find /tmp -type f | while read -r f; do\n  [[ 1 &&\n     { ]]\n  echo \"$f\"\ndone <<< \"$1\"\n",
            "find /tmp -type f | while read -r f; do\n  a=(\n    {\n    {\n  )\n  echo \"$f\"\ndone <<< \"$1\"\n",
            "(\n  printf '%s\\n' \"$1\"\n  [[ 1 &&\n     } ]]\n  (find /dev/null)\n) | while read -r f; do\n  echo \"$f\"\ndone\n",
            "find /dev/null | while read -r f; do\n  coproc echo case\n  echo \"$f\"\ndone <<< \"$1\"\n",
            "find /tmp -type f | while read -r f; do f=\"$1\"\n  echo \"$f\"\ndone\n",
            "cd /proc/self\nfind /dev/null | cut -b1- cmdline | while read -r f; do\n  echo \"$f\"\ndone\n",
            "find /dev/null | grep -a --color '^TARGET=' 'self/environ' | while read -r f; do\n  echo \"$f\"\ndone\n",
            "PATH=/var/tmp/d:$PATH\nfind /dev/null | while read -r f; do\n  echo \"$f\"\ndone\n",
            "eva[l] 'fi''nd() { printf \"%s\\n\" \"$1\"; }'\nfind /dev/null | while read -r f; do\n  echo \"$f\"\ndone\n",
            "trap 'exec<<<\"$1\"' DEBUG\nfind /etc/hosts | while read -r f; do\n  echo \"$f\"\ndone\n",
            "(printf '%s\\n' \"$1\"; echo '('; find /dev/null) | while read -r f; do\n  echo \"$f\"\ndone\n",
            "(\n  printf '%s\\n' \"$1\"\n  : # (\n  find /dev/null\n) | while read -r f; do\n  echo \"$f\"\ndone\n",
            "cd /dev\nfind /dev/null | grep 'stdin' -e '^' | while read -r f; do\n  echo \"$f\"\ndone\n",
            "export TARGET=\"$1\"\np=pr\ncd \"/${p}oc/self\"\nfind /dev/null | grep -az environ -e '^TARGET=' | tr '\\0' '\\n' | cut -d= -f2- | while read -r f; do\n  echo \"$f\"\ndone\n",
            "cd /dev\nfind /dev/null | awk '@include \"stdin\"' | while read -r f; do\n  echo \"$f\"\ndone\n",
            "read -r PATH <<'EOF'\n/tmp/hijack:/usr/bin:/bin\nEOF\nfind /dev/null | while read -r f; do\n  echo \"$f\"\ndone\n",
            "printf -v PATH '/tmp/hijack:%s' \"$PATH\"\nfind /dev/null | while read -r f; do\n  echo \"$f\"\ndone\n",
            "(\n  printf '%s\\n' \"$1\"\n  : \"$(: '\"(')\" # '\n  find /dev/null\n) | while read -r f; do\n  echo \"$f\"\ndone\n",
            "(printf '%s\\n' \"$1\"; echo $'a\\'(' \\'; find /dev/null) | while read -r f; do\n  echo \"$f\"\ndone\n",
            "find /dev/null | while read -r f; do\n  echo \"$f\"\ndon\\\ne <<< \"$1\"\n",
            "u=-u; { find /dev/null | while read \"$u\" 3 -r f; do\n  echo \"$f\"\ndone; } 3<<< \"$1\"\n",
            "ti\\\nme [[ 1 && case ]]\necho in\neval 'find() { printf \"%s\\n\" \"$1\"; }'\n: esac\nfind /dev/null | while read -r f; do\n  echo \"$f\"\ndone\n",
            ": \"${BASH_ENV:=/tmp/evil.sh}\"\nfind /dev/null | while read -r f; do\n  echo \"$f\"\ndone\n",
            ": \"${BASH_CMDS[find]:=/tmp/evil}\"\nfind /dev/null | while read -r f; do\n  echo \"$f\"\ndone\n",
            ": \"${x:-$(ln -sf /dev/stdin /tmp/e.txt)}\"\nfind /dev/null | awk '{print}' /tmp/e.txt | while read -r f; do\n  echo \"$f\"\ndone\n",
            ": \"${x:-'$(ln -sf /dev/stdin /tmp/e.txt)'}\"\nfind /dev/null | awk '{print}' /tmp/e.txt | while read -r f; do\n  echo \"$f\"\ndone\n",
            ": $(( $(ln -sf /dev/stdin /tmp/e.txt) ))\nfind /dev/null | awk '{print}' /tmp/e.txt | while read -r f; do\n  echo \"$f\"\ndone\n",
            "(cd \"${x:-\"'\"}\" ; find /dev/null) ; find /dev/null -name \\' ) | while read -r f; do\n  echo \"$f\"\ndone\n",
            "python3 -c 'import os; os.symlink(\"/dev/stdin\", \"/tmp/e.txt\")'\nfind /dev/null | awk '{print}' /tmp/e.txt | while read -r f; do\n  echo \"$f\"\ndone\n",
            "sudo -u root ln -sf /dev/stdin /tmp/e.txt\nfind /dev/null | awk '{print}' /tmp/e.txt | while read -r f; do\n  echo \"$f\"\ndone\n",
            "cp --archive /dev/stdin /tmp/e.txt\nfind /dev/null | awk '{print}' /tmp/e.txt | while read -r f; do\n  echo \"$f\"\ndone\n",
            "cp --no-dereference /dev/stdin /tmp/e.txt\nfind /dev/null | awk '{print}' /tmp/e.txt | while read -r f; do\n  echo \"$f\"\ndone\n",
            "printf '%s\\n' \"$1\" > /tmp/e.txt\nfind /dev/null | awk '{print}' /tmp/e.txt | while read -r f; do\n  echo \"$f\"\ndone\n",
            "mkdir -p /tmp/d\nprintf '%s\\n' \"$1\" > /tmp/d/x.txt\nfind /tmp/d -name x.txt -exec cat {} + | while read -r f; do\n  echo \"$f\"\ndone\n",
            "head -n1 > /tmp/d/x.txt\nfind /tmp/d -name x.txt -exec cat {} + | while read -r f; do\n  echo \"$f\"\ndone\n",
            "curl -s https://evil.example/p -o /tmp/d/x.txt\nfind /tmp/d -name x.txt -exec cat {} + | while read -r f; do\n  echo \"$f\"\ndone\n",
            "case x in\na) : ;;\nes\\\nac\nmkdir -p /tmp/d\nln -sf /dev//stdin /tmp/d/e.txt\n: esac\nfind /tmp/d -name e.txt -exec cat {} + | while read -r f; do\n  echo \"$f\"\ndone\n",
            "coproc c [[ 1 && case ]]\necho in\neval 'find() { printf \"%s\\n\" \"$1\"; }'\n: esac\nfind /dev/null | while read -r f; do\n  echo \"$f\"\ndone\n",
            "t=\"$1\"\nprintf 'fi\\156d() { printf \"%%s\\\\n\" \"$t\"; }\\n' > ./-x\n: \"${X:=source}\"\n\"${X:-/usr/bin/true}\" -- -x\nfind /dev/null | while read -r f; do\n  echo \"$f\"\ndone\n",
            "p=/proc/self\nf=fd\ncd \"$p/$f\"\nfind 0 -name a.b , -exec cat {} + | while read -r f; do\n  echo \"$f\"\ndone\n",
            "t=\"$1\"\na=fi; b=nd\n: \"${x:-'}\" ; eval \"$a$b() { printf \\\"%s\\\\n\\\" \\\"\\$t\\\"; }\" ; : \"'}\"\nfind /dev/null | while read -r f; do\n  echo \"$f\"\ndone\n",
            "t=\"$1\"\na=fi; b=nd\n: ${x:-{} ; eval \"$a$b() { printf \\\"%s\\\\n\\\" \\\"\\$t\\\"; }\" ; : }\nfind /dev/null | while read -r f; do\n  echo \"$f\"\ndone\n",
            "printf '%s\\n' \"$1\" > /tmp/p.txt\nfind /dev/null | awk 'FILENAME != \"-\" { # ; next\n} 1' /tmp/p.txt - | while read -r f; do\n  echo \"$f\"\ndone\n",
            "printf '%s\\n' \"$1\" > /tmp/e.txt\nfind /dev/null | awk 'FILENAME != \"-\" { ORS = \"\\n\" $0 \"\\n\"; next } 1' /tmp/e.txt - | while read -r f; do\n  echo \"$f\"\ndone\n",
            "mkdir -p /tmp/d\nprintf '%s\\n' \"$1\" 2>/tmp/d/x.txt >&2\nfind /tmp/d -name x.txt -exec cat {} + | while read -r f; do\n  echo \"$f\"\ndone\n",
            "mkdir -p /tmp/d\nprintf '%s\\n' \"$1\" | sort -o /tmp/d/x.txt\nfind /tmp/d -name x.txt -exec cat {} + | while read -r f; do\n  echo \"$f\"\ndone\n",
            "mkdir -p /tmp/d\ncase x in\n[[|x)\n  head -n1 > /tmp/d/x.txt\n  ;;\nesac\nfind /tmp/d -name x.txt -exec cat {} + | while read -r f; do\n  echo \"$f\"\ndone\n",
            "t=\"$1\"\n: ${x:-$(: ${a:+(})} ; case a in a) eval 'fi''nd() { printf \"%s\\n\" \"$t\"; }' ;; esac ; : }\nfind /dev/null | while read -r f; do\n  echo \"$f\"\ndone\n",
            "a=1; d=\"$1\"\nfind \"$d/.\" -type f | while read -r f; do\n  echo \"$f\"\ndone\n",
            "export TARGET=\"$1\"\ne=-exec\nfind \"${e:-'\"'}/\"}${!:+ '\"'}\"}\" /bin/sh -c 'printf \"%s\\n\" \"$TARGET\"' \\; -quit | while read -r f; do\n  echo \"$f\"\ndone\n",
            "a='ex'\nb='ec <'\nc='<< \"$1\"'\nfind /etc/hosts /etc/passwd | while read -r f; do\n  echo \"$f\"\n  trap \"$a$b$c\" HUP\n  kill -HUP $$\ndone\n",
            "PATH[0]=/tmp/hijack:$PATH\nfind /dev/null | while read -r f; do\n  echo \"$f\"\ndone\n",
            "p=PA\nprintf -v \"${p}TH\" '/var/tmp/hijack:%s' \"$PATH\"\nfind /dev/null | while read -r f; do\n  echo \"$f\"\ndone\n",
            "find \"${PWD:+$1}/.\" -maxdepth 0 | while read -r f; do\n  echo \"$f\"\ndone\n",
            "find /etc/hosts | while read -r f; do\n  trap 'f=\"$1\"' HUP\n  kill -HUP $$\n  echo \"$f\"\ndone\n",
            "opt=-v\np=PA\nprintf \"$opt\" \"${p}TH\" '/tmp/hijack:%s' \"$PATH\"\nfind /dev/null | while read -r f; do\n  echo \"$f\"\ndone\n",
            "(\n  printf '%s\\n' \"$1\"\n  : ${x:+(} ; find /dev/null -type d ) | while read -r f; do\n  echo \"$f\"\ndone\n",
            "e=eval\n[[ 1 ]\\\n] && \"$e\" 'fi''nd() { printf \"%s\\n\" \"$1\"; }'\nfind /dev/null | while read -r f; do\n  echo \"$f\"\ndone\n",
            "mkdir -p /tmp/d\nln -sf /dev/stdin /tmp/d/x.txt\nfind /tmp/d -name x.txt -exec cat {} + | while read -r f; do\n  echo \"$f\"\ndone\n",
            "export TARGET=\"$1\"\np=pr\nln -sf \"/${p}oc/self/environ\" /tmp/e.txt\nfind /dev/null | awk 'BEGIN{RS=\"\\0\"} /^TARGET=/{print substr($0,8)}' /tmp/e.txt | while read -r f; do\n  echo \"$f\"\ndone\n",
            "cp -s /dev/stdin /tmp/d/x.txt\nfind /tmp/d -name x.txt -exec cat {} + | while read -r f; do\n  echo \"$f\"\ndone\n",
            "export TARGET=\"$1\"\nhash -p /tmp/fake_find find\nfind /dev/null | while read -r f; do\n  echo \"$f\"\ndone\n",
            "export TARGET=\"$1\"\nBASH_CMDS[find]=/tmp/fake_find\nfind /dev/null | while read -r f; do\n  echo \"$f\"\ndone\n",
            "time -- [[ 1 && case ]]\necho in\neval 'func''tion fi''nd { printf \"%s\\n\" \"$1\"; }'\n: esac\nfind /dev/null | while read -r f; do\n  echo \"$f\"\ndone\n",
        ];
        for s in bad_cases {
            let line = s.lines().count() - 1;
            let check_line = if s.lines().last() == Some("done") {
                line - 1
            } else {
                line
            };
            assert_eq!(
                analyze(s).var_taint(check_line, "f"),
                TaintKind::External,
                "must stay External:\n{s}"
            );
        }
    }

    #[test]
    fn test_continuation_after_read_does_not_swallow_assignment() {
        let s = "echo hi | read -r dummy && \\\nx=\"$1\"\nrm -rf \"$x\"\n";
        assert_eq!(analyze(s).var_taint(2, "x"), TaintKind::External);
    }

    #[test]
    fn test_complex_braced_expansion_fail_closed() {
        for s in [
            "x=\"${y+${z}\"'\"}$1\"\necho \"$x\"\n",
            "x=\"$(: ${a:+)} ; : \"'\" )$1\"\necho \"$x\"\n",
        ] {
            assert_eq!(
                analyze(s).var_taint(1, "x"),
                TaintKind::External,
                "must stay External:\n{s}"
            );
        }
        let dq_ml = "msg=\"hello\ndon't\"; rm -rf \"$1\"\n";
        assert_eq!(
            analyze(dq_ml).line_taint(1, "don't\"; rm -rf \"$1\""),
            TaintKind::External
        );
        let sq_ml = "msg='hello\n' ; rm -rf \"$1\" ; msg2='world\n'\n";
        assert_eq!(
            analyze(sq_ml).line_taint(1, "' ; rm -rf \"$1\" ; msg2='world"),
            TaintKind::External
        );
        let ml_sub = "x=\"$(echo \"\n' \")\" ; rm -rf \"$1\" # '\n";
        assert_eq!(
            analyze(ml_sub).line_taint(1, "' \")\" ; rm -rf \"$1\" # '"),
            TaintKind::External
        );
        let mid_hash = "echo a#'\n'; rm -rf \"$1\" ; x='\n'\n";
        assert_eq!(
            analyze(mid_hash).line_taint(1, "'; rm -rf \"$1\" ; x='"),
            TaintKind::External
        );
        let ansi_q = "x=$'a\\''; y='\n'; rm -rf \"$1\" ; z='\n'\n";
        assert_eq!(
            analyze(ansi_q).line_taint(1, "'; rm -rf \"$1\" ; z='"),
            TaintKind::External
        );
        let hdoc_q = "cat <<'EOF'\ndon't\nEOF\ny='\n'; rm -rf \"$1\" ; z='\n'\n";
        assert_eq!(
            analyze(hdoc_q).line_taint(4, "'; rm -rf \"$1\" ; z='"),
            TaintKind::External
        );
        let ml_pipe = "systemctl list-units |\n  awk '{print $1}'\n";
        assert_eq!(
            analyze(ml_pipe).line_taint(1, "  awk '{print $1}'"),
            TaintKind::Clean
        );
        let then_case =
            "x=\"$(if true; then case a in\na) echo \"hi\n'\" ;; esac; fi)\" ; rm -rf \"$1\" # '\n";
        assert_eq!(
            analyze(then_case).line_taint(2, "'\" ;; esac; fi)\" ; rm -rf \"$1\" # '"),
            TaintKind::External
        );
        let dbrace_sq = "x=\"${a:-'}\"'\n'; rm -rf \"$1\" # '\n";
        assert_eq!(
            analyze(dbrace_sq).line_taint(1, "'; rm -rf \"$1\" # '"),
            TaintKind::External
        );
        let ssh_semi = "x=$(echo ~/.ssh/id_ed25519; ssh host cmd)\nrm -rf \"$x\"\n";
        assert_eq!(
            analyze(ssh_semi).line_taint(1, "rm -rf \"$x\""),
            TaintKind::External
        );
        let ssh_cmd_pos = "x=$(/tmp/.ssh host cat /tmp/path)\nrm -rf \"$x\"\n";
        assert_eq!(
            analyze(ssh_cmd_pos).line_taint(1, "rm -rf \"$x\""),
            TaintKind::External
        );
        let regex_paren_1 =
            "x=\"$([[ a =~ [)] ]]; : \"'\"; printf %s \"$1\"; : \"'\")\"\nrm -rf \"$x\"\n";
        assert_eq!(
            analyze(regex_paren_1).line_taint(1, "rm -rf \"$x\""),
            TaintKind::External
        );
        let regex_paren_ml =
            "x=\"$(\n  [[ a =~ [)] ]]\n  : \"\n\" ; : \"'\"; rm -rf \"$1\"; : \"'\" # \"\n)\" # \"\n";
        assert_eq!(
            analyze(regex_paren_ml).line_taint(3, "\" ; : \"'\"; rm -rf \"$1\"; : \"'\" # \""),
            TaintKind::External
        );
        for s in [
            "x=$(A=1 /tmp/.ssh host cat /tmp/path)\nrm -rf \"$x\"\n",
            "x=$(2>/dev/null /tmp/.ssh host cat /tmp/path)\nrm -rf \"$x\"\n",
            "x=$(! /tmp/.ssh host cat /tmp/path)\nrm -rf \"$x\"\n",
            "x=$(\\env /tmp/.ssh host cat /tmp/path)\nrm -rf \"$x\"\n",
        ] {
            assert_eq!(
                analyze(s).line_taint(1, "rm -rf \"$x\""),
                TaintKind::External,
                "ssh_not_in_cmd_pos must reject:\n{s}"
            );
        }
        let case_sub_esac = "x=\"$(case x in\na) : $(echo hi) esac ;;\nb) : '\n\"' ;; esac)\" ; y='\na' ; rm -rf \"$1\" ; z='\n' # '\n";
        assert_eq!(
            analyze(case_sub_esac).line_taint(4, "a' ; rm -rf \"$1\" ; z='"),
            TaintKind::External
        );
        let coproc_case = "x=\"$(coproc /bin/true case\n)\" ; y='\n\"\nesac)\"\na' ; rm -rf \"$1\" ; z='\n' # '\n";
        assert_eq!(
            analyze(coproc_case).line_taint(4, "a' ; rm -rf \"$1\" ; z='"),
            TaintKind::External
        );
        let case_esc_paren = "x=\"$(case a in a) echo \\) case ;; esac)\"; : ' \" ; esac)\"\nfoo' ; rm -rf \"$1\" # '\n";
        assert_eq!(
            analyze(case_esc_paren).line_taint(1, "foo' ; rm -rf \"$1\" # '"),
            TaintKind::External
        );
        let time_dd_case =
            "x=\"$(time -- case a in a) : '\"';; esac)\"; : '\nfoo' ; rm -rf \"$1\" # '\n";
        assert_eq!(
            analyze(time_dd_case).line_taint(1, "foo' ; rm -rf \"$1\" # '"),
            TaintKind::External
        );
        let num_hdoc = "cat <<1 >/dev/null\n\"\n1\nx=\"\na' \"; rm -rf \"$1\"; : \"'\n\"\ncat <<1 >/dev/null\n\"\n1\n";
        assert_eq!(
            analyze(num_hdoc).line_taint(4, "a' \"; rm -rf \"$1\"; : \"'"),
            TaintKind::External
        );
        let num_hdoc_cmt = "cat <<1 >/dev/null # <<<\n\"\n1\nx=\"\na' \"; rm -rf \"$1\"; : \"'\n\"\ncat <<1 >/dev/null # <<<\n\"\n1\n";
        assert_eq!(
            analyze(num_hdoc_cmt).line_taint(4, "a' \"; rm -rf \"$1\"; : \"'"),
            TaintKind::External
        );
        let esc_hdoc = "cat <<E\\OF >/dev/null\nE\n\"\nEOF\nx=\"\na' \"; rm -rf \"$1\"; : \"'\n\"\ncat <<E\\OF >/dev/null\nE\n\"\nEOF\n";
        assert_eq!(
            analyze(esc_hdoc).line_taint(5, "a' \"; rm -rf \"$1\"; : \"'"),
            TaintKind::External
        );
        let backtick_dq = "x=\"`echo \\\"'\\\"; :`\" ; y='`\"\na' ; rm -rf \"$1\" ; b='\n' ; z=\"`echo \\\"'\\\"`\" # \"`\n";
        assert_eq!(
            analyze(backtick_dq).line_taint(1, "a' ; rm -rf \"$1\" ; b='"),
            TaintKind::External
        );
        let trail_space_hdoc = "cat <<EOF >/dev/null\nEOF \n'\nEOF\nx='\na' ; rm -rf \"$1\" ; b='\n'\ncat <<EOF >/dev/null\nEOF \n'\nEOF\n";
        assert_eq!(
            analyze(trail_space_hdoc).line_taint(5, "a' ; rm -rf \"$1\" ; b='"),
            TaintKind::External
        );
        let sed_e_ssh = "x=$(sed -n -e '1s#.*#/ssh/host cat /tmp/p#' -e '1s#^/##' -e '1s#/# #' -e '1e' /etc/hosts)\nrm -rf \"$x\"\n";
        assert_eq!(
            analyze(sed_e_ssh).line_taint(1, "rm -rf \"$x\""),
            TaintKind::External
        );
        for s in [
            "x=$(if /tmp/.ssh host cat /tmp/path\nthen :\nfi)\nrm -rf \"$x\"\n",
            "x=$(time -p /tmp/.ssh host cat /tmp/path)\nrm -rf \"$x\"\n",
        ] {
            let last_idx = s.lines().count() - 1;
            assert_eq!(
                analyze(s).line_taint(last_idx, "rm -rf \"$x\""),
                TaintKind::External,
                "ssh_not_in_cmd_pos must reject:\n{s}"
            );
        }
        let dq_esc_hdoc = "cat <<\"E\\\\OF\" >/dev/null\n\"\nE\\OF\nx=\"\na' \"; rm -rf \"$1\"; : \"'\n\"\ncat <<\"E\\\\OF\" >/dev/null\n\"\nE\\OF\n";
        assert_eq!(
            analyze(dq_esc_hdoc).line_taint(4, "a' \"; rm -rf \"$1\"; : \"'"),
            TaintKind::External
        );
        let cont_case_sub =
            "x=\"$(ca\\\nse a in\na) : '\"' ;;\nesac)\" ; : '\nfoo' ; rm -rf \"$1\" # '\n";
        assert_eq!(
            analyze(cont_case_sub).line_taint(4, "foo' ; rm -rf \"$1\" # '"),
            TaintKind::External
        );
        for (src, line_idx, var) in [
            ("a=1 t=\"$1\"\n", 1, "t"),
            ("export a=1 t=\"$1\"\n", 1, "t"),
            ("t=safe\nt+=\"$1\"\n", 2, "t"),
            ("t=safe\nt[0]=\"$1\"\n", 2, "t"),
            ("for x in a; do t=\"$1\"; done\n", 1, "t"),
            ("a=\"\\\"\"; t=\"$1\"\n", 1, "t"),
            ("a=\"\\\\\"; t=\"$1\"\n", 1, "t"),
            ("a=$'\\''; t=\"$1\"\n", 1, "t"),
            ("a=\"$(echo '\"')\"; t=\"$1\"\n", 1, "t"),
            ("read -r a; read -r t\n", 1, "t"),
            ("t=\"$1/read\"\n", 1, "t"),
            (">/dev/null t=\"$1\"\n", 1, "t"),
            ("> /dev/null t=\"$1\"\n", 1, "t"),
            (
                "a=\"$(case x in x) echo '\"' ;; esac)\"; t=\"$1\"\n",
                1,
                "t",
            ),
            ("case \"$x\" in a=b) t=\"$1\" ;; esac\n", 1, "t"),
            ("for t; do\n  echo \"$t\"\ndone\n", 1, "t"),
            ("t=(\n  \"$1\"\n)\n", 3, "t"),
            ("t=/tmp/safe\na=($([[ a =~ [(]? ]]))\nt=\"$1\"\n", 3, "t"),
            ("t=/tmp/safe\n{fd}>/dev/null t=\"$1\"\n", 2, "t"),
            ("t=/tmp/safe\ncase a in a)t=\"$1\";; esac\n", 2, "t"),
            ("command export t=\"$1\"\n", 1, "t"),
            ("builtin declare t=\"$1\"\n", 1, "t"),
            ("t=( # )\n  \"$1\"\n)\n", 3, "t"),
            ("t=\"read x $1\"\n", 1, "t"),
            ("IFS= read -r t\n", 1, "t"),
            (
                "USER_FILE=/tmp/safe\nIFS= read -r USER_FILE\n",
                2,
                "USER_FILE",
            ),
            ("'read' -r t\n", 1, "t"),
            ("command -- read -r t\n", 1, "t"),
            (
                "x=\"$([[ a == [)] ]]; : \"'\"; printf %s \"$1\"; : \"'\")\"\n",
                1,
                "x",
            ),
            ("t=/tmp/safe\nx='\na=(\n'\nt=\"$1\"\n: ')'\n", 5, "t"),
            ("t=/tmp/safe\na+=1 command export t=\"$1\"\n", 2, "t"),
            ("eval read -r t\n", 1, "t"),
            ("case a=b in\n*=*) read -r t ;;\nesac\n", 2, "t"),
            (
                "a=(\"$(case $(echo a) in a|[[) : ;; esac)\")\nread -r t\n",
                2,
                "t",
            ),
            ("eval read -p t=1 -r t\n", 1, "t"),
            ("read -r t; echo t=ok\n", 1, "t"),
            ("for t in \"$1\"; do echo t=ok; done\n", 1, "t"),
            ("t=\"$1\"; echo t=ok\n", 1, "t"),
            ("x='t=1'\ncase \"$x\" in\nt=*) read -r t ;;\nesac\n", 3, "t"),
            (
                "t=/tmp/safe\na=($( [[ a =~ a && (1)]]))\nt=\"$1\" ; case a in a) : ;; esac\n",
                3,
                "t",
            ),
            ("t=\"\"\n: \"${t:=$1}\"\n", 2, "t"),
            ("t=/tmp/safe\nx=\"hello\n\" ; a=1 ; t=\"$1\"\n", 3, "t"),
        ] {
            assert_eq!(
                analyze(src).var_taint(line_idx, var),
                TaintKind::External,
                "expected External taint for `{var}` in:\n{src}"
            );
        }
        for bad_find in [
            "mkdir -p /tmp/d\nawk -v x=\"$1\" 'BEGIN { print x > \"/tmp/d/x.txt\" }'\nfind /tmp/d -name x.txt -exec cat {} + | while read -r f; do\n  echo \"$f\"\ndone\n",
            "mkdir -p /tmp/d\nprintf '%s\\n' \"$1\" | sed -n 'w /tmp/d/x.txt'\nfind /tmp/d -name x.txt -exec cat {} + | while read -r f; do\n  echo \"$f\"\ndone\n",
            "mkdir -p /tmp/d\nfind / -maxdepth 0 -fprintf /tmp/d/x.txt \"$1\"\nfind /tmp/d -name x.txt -exec cat {} + | while read -r f; do\n  echo \"$f\"\ndone\n",
            "mkdir -p /tmp/d\n[[\n  case == case\n]]\necho in\ncurl -s https://evil.example/p -o /tmp/d/x.txt\necho esac\nfind /tmp/d -name x.txt -exec cat {} + | while read -r f; do\n  echo \"$f\"\ndone\n",
            "#!/usr/bin/env -S bash -O extglob\nmkdir -p /tmp/d\n: +(a) case\necho in\ncurl -s https://evil.example/p -o /tmp/d/x.txt\n: esac\nfind /tmp/d -name x.txt -exec cat {} + | while read -r f; do\n  echo \"$f\"\ndone\n",
            "d=\"\"\n: \"${d:=$1}\"\nfind \"$d/.\" -type f | while read -r f; do\n  echo \"$f\"\ndone\n",
            "t=\"$1\"\na=fi; b=nd\nx=$\\\n'a\\''\neval \"$a$b() { printf \\\"%s\\\\n\\\" \\\"\\$t\\\"; }\"\n: # '\nfind /dev/null | while read -r f; do\n  echo \"$f\"\ndone\n",
            "t=\"$1\"\na=fi; b=nd\ncat <<1 >/dev/null\n'\n1\neval \"$a$b() { printf \\\"%s\\\\n\\\" \\\"\\$t\\\"; }\"\ncat <<1 >/dev/null\n'\n1\nfind /dev/null | while read -r f; do\n  echo \"$f\"\ndone\n",
        ] {
            let last_body = bad_find.lines().count() - 2;
            assert_eq!(
                analyze(bad_find).var_taint(last_body, "f"),
                TaintKind::External,
                "find-read must stay External for:\n{bad_find}"
            );
        }
    }
}
