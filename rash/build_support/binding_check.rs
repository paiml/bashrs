//! CE-3 (#1234): checks `contracts/binding.yaml` against the contracts and
//! the source tree. Shared by `build.rs` and `tests/build_binding_check.rs`
//! (each includes this file with `#[path]`, next to `binding_yaml.rs`).
//!
//! Contract: `.pmat-work/1234/contract.json` (BIND-001 to BIND-006).

use super::binding_yaml::{contract_name, env_var_name, parse_bindings, Binding};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

/// What `build.rs` does with a repository root.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// No `contracts/` beside the crate: a crates.io package, nothing to check.
    NotARepository,
    /// Every equation is bound; `watched` are the files the entries name.
    Bound {
        implemented: usize,
        pending: usize,
        watched: Vec<PathBuf>,
        /// MACRO-002: one `(variable, status)` per entry, for the macro.
        env: Vec<(String, String)>,
    },
    /// The build must fail; one line per problem.
    Problems(Vec<String>),
}

/// The keys directly under the top-level `equations:` mapping of a contract.
///
/// It reads one layout: a block document whose top-level keys are plain, with
/// `equations` a block mapping of plain keys at one indent. Any other top-level
/// line and any other way of writing the mapping is an error, so an equation
/// is never skipped without a report.
pub(crate) fn contract_equations(src: &str) -> Result<Vec<String>, String> {
    if src.starts_with('\u{feff}') {
        return Err("line 1: the file starts with a byte order mark".to_string());
    }
    if let Some(found) = unreadable_text(src).or_else(|| open_value(src)) {
        return Err(found);
    }
    let mut out = Vec::new();
    let mut top = TopLevel::default();
    let mut block = Block::default();
    for (n, line) in src.lines().enumerate() {
        let line_no = n + 1;
        if line.trim().is_empty() {
            continue;
        }
        if line.trim_start().starts_with('#') {
            hash_line(line, line_no, &top, &mut block)?;
            continue;
        }
        if !line.starts_with([' ', '\t']) {
            top.read(strip_comment(line), line_no)?;
        } else {
            out.extend(indented(line, line_no, &top, &mut block)?);
        }
    }
    match repeated(&out) {
        Some(key) => Err(format!("equation `{key}` is written twice")),
        None => Ok(out),
    }
}

/// An indented line: an equation key when it sits in the equations block.
fn indented(
    line: &str,
    n: usize,
    top: &TopLevel,
    block: &mut Block,
) -> Result<Option<String>, String> {
    if !top.content {
        return Err(format!("line {n}: the document is indented"));
    }
    if top.empty {
        return Err(format!("line {n}: a line under `equations: {{}}`"));
    }
    match top.in_block {
        true => block_key(line, n, block),
        false => Ok(None),
    }
}

/// The first thing in the text that YAML reads as a line break or refuses and
/// this reader would not: a carriage return without a line feed, another
/// control character, a Unicode line or paragraph separator, or a tab on an
/// otherwise blank line, or a space that is not an ASCII space.
fn unreadable_text(src: &str) -> Option<String> {
    if src.ends_with('\r') {
        return Some("the file ends with a carriage return".to_string());
    }
    for (n, line) in src.split('\n').enumerate() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let odd = |c: char| (c.is_control() || c.is_whitespace()) && !matches!(c, ' ' | '\t');
        if let Some(c) = line.chars().find(|&c| odd(c)) {
            return Some(format!("line {}: character U+{:04X}", n + 1, c as u32));
        }
        if line.contains('\t') && line.trim().is_empty() {
            return Some(format!("line {}: a tab on a blank line", n + 1));
        }
    }
    None
}

/// The first key that `keys` holds twice.
fn repeated(keys: &[String]) -> Option<&String> {
    let mut seen = std::collections::BTreeSet::new();
    keys.iter().find(|key| !seen.insert(*key))
}

/// A value that the lines after its key belong to.
#[derive(Clone, Copy)]
enum Open {
    /// A block scalar (`|`, `>`): its text is not read.
    Scalar(usize),
    /// A quoted value whose quote has not closed yet.
    Quote(usize, char),
    /// A flow collection with this many brackets still open.
    Flow(usize, usize),
}

/// The first line that this reader and YAML would read differently because of
/// a value that runs over several lines. A quoted or flow value may do so
/// only on lines indented deeper than its key, which the equation reader
/// never takes for a key. Text inside a block scalar is not read.
fn open_value(src: &str) -> Option<String> {
    let mut open: Option<Open> = None;
    for (n, line) in src.lines().enumerate() {
        let text = line.trim_start_matches(' ');
        if text.is_empty() {
            continue;
        }
        match next_open(open, text, line.len() - text.len()) {
            Ok(next) => open = next,
            Err(why) => return Some(format!("line {}: {why}", n + 1)),
        }
    }
    match open {
        Some(Open::Quote(..) | Open::Flow(..)) => Some("a value never closes".to_string()),
        _ => None,
    }
}

/// What is open after a line at indent `depth`, given what was open before it.
fn next_open(open: Option<Open>, text: &str, depth: usize) -> Result<Option<Open>, &'static str> {
    let left = "a value that runs over lines continues at or left of its key";
    match open {
        Some(Open::Scalar(column)) if depth > column => return Ok(open),
        Some(Open::Quote(column, _) | Open::Flow(column, _)) if depth <= column => {
            return Err(left);
        }
        Some(Open::Quote(_, quote)) => {
            return Ok(open.filter(|_| quote_close(text, quote).is_none()));
        }
        Some(Open::Flow(column, level)) => {
            let level = flow_level(text, level)?;
            return Ok((level > 0).then_some(Open::Flow(column, level)));
        }
        _ => {}
    }
    if text.starts_with('#') {
        return Ok(None);
    }
    let (column, value) = node_value(text, depth);
    Ok(match value.chars().next() {
        Some('|' | '>') => Some(Open::Scalar(column)),
        Some(quote @ ('"' | '\'')) if quoted_end(value).is_none() => {
            Some(Open::Quote(column, quote))
        }
        Some('[' | '{') => {
            let level = flow_level(value, 0)?;
            (level > 0).then_some(Open::Flow(column, level))
        }
        _ => None,
    })
}

/// The value a line holds and the column of its key (of its dash for a list
/// item with no key): the text after the list dashes, the key and any anchor
/// or tag. A line with no key is its own value.
fn node_value(text: &str, depth: usize) -> (usize, &str) {
    let mut rest = text;
    let mut dash = None;
    while let Some(item) = rest.strip_prefix("- ") {
        dash = Some(depth + (text.len() - rest.len()));
        rest = item.trim_start_matches(' ');
    }
    let key_column = depth + (text.len() - rest.len());
    let after_key = match quoted_end(rest) {
        Some(end) => rest[end..].trim_start_matches(' ').strip_prefix(':'),
        None if rest.starts_with(['"', '\'']) => None,
        None => rest.find(": ").map(|at| &rest[at + 1..]),
    };
    // A list item that is itself the value belongs to its dash.
    let column = dash.filter(|_| after_key.is_none()).unwrap_or(key_column);
    let mut value = after_key.unwrap_or(rest).trim_start_matches(' ');
    while value.starts_with(['&', '!']) {
        let end = value.find(' ').unwrap_or(value.len());
        value = value[end..].trim_start_matches(' ');
    }
    (column, value)
}

/// Where the quoted scalar that starts `text` ends, if `text` starts with a
/// quote and that quote closes on the line.
fn quoted_end(text: &str) -> Option<usize> {
    let quote = text.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    quote_close(&text[1..], quote).map(|end| end + 1)
}

/// Where a quoted scalar that is already open ends in `text`: the offset just
/// after its closing quote.
fn quote_close(text: &str, quote: char) -> Option<usize> {
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        let doubled = quote == '\'' && c == quote && chars.peek().is_some_and(|&(_, d)| d == quote);
        if (quote == '"' && c == '\\') || doubled {
            chars.next();
        } else if c == quote {
            return Some(at + 1);
        }
    }
    None
}

/// How many brackets of a flow value are open after `text`, starting from
/// `level`. A quote inside it must close on the line.
fn flow_level(text: &str, mut level: usize) -> Result<usize, &'static str> {
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        let c = rest.chars().next().unwrap_or(' ');
        if matches!(c, '"' | '\'') {
            at +=
                quoted_end(rest).ok_or("a quote inside a flow value does not close on its line")?;
            continue;
        }
        match c {
            '[' | '{' => level += 1,
            ']' | '}' => level = level.saturating_sub(1),
            '#' if at == 0 || text[..at].ends_with(' ') => break,
            _ => {}
        }
        at += c.len_utf8();
    }
    Ok(level)
}

/// The equations block as read so far.
#[derive(Default)]
struct Block {
    /// The indent of its keys, once one was read.
    indent: Option<usize>,
    /// The last key has a value on its own line, so no deeper line may follow.
    inline: bool,
    /// The indent of the first line under the last key: none may sit left of it.
    child: Option<usize>,
}

/// What the top-level lines read so far say about the document.
#[derive(Default)]
struct TopLevel {
    /// A key or a list item was read.
    content: bool,
    /// The `equations` key was read.
    equations: bool,
    /// The last top-level line opened the `equations` block.
    in_block: bool,
    /// The last top-level line was `equations: {}`, which no line may sit under.
    empty: bool,
}

impl TopLevel {
    fn read(&mut self, text: &str, n: usize) -> Result<(), String> {
        if opening_marker(text, n, self.content)? {
            return Ok(());
        }
        self.content = true;
        let seen = self.equations;
        self.in_block = opens_equations(text, n, self.in_block, &mut self.equations)?;
        self.empty = self.equations && !seen && !self.in_block;
        Ok(())
    }
}

/// A top-level line: whether it opens the block form of the `equations` mapping.
///
/// Only three top-level lines are read: a list item, a plain key (`name:`),
/// and a leading `---`, which the caller takes. Anything else (a directive, a
/// tag, an anchor, a quoted or complex key, a flow document) is an error.
fn opens_equations(text: &str, n: usize, in_block: bool, seen: &mut bool) -> Result<bool, String> {
    if text == "-" || text.starts_with("- ") {
        return match in_block {
            true => Err(format!("line {n}: `equations` is a list, not a mapping")),
            false => Ok(false),
        };
    }
    let Some((key, value)) = plain_top_key(text) else {
        return Err(format!("line {n}: `{text}` is not a plain top-level key"));
    };
    if key != "equations" {
        return Ok(false);
    }
    if std::mem::replace(seen, true) {
        return Err(format!("line {n}: a second `equations` mapping"));
    }
    match value.trim() {
        "" => Ok(true),
        "{}" => Ok(false),
        other => Err(format!(
            "line {n}: `equations: {other}` is not a block mapping"
        )),
    }
}

/// `name` and the rest of the line for a top-level `name:` or `name: value`,
/// where the name is ASCII letters, digits, `_` and `-` and does not start
/// with a digit or `-`.
fn plain_top_key(text: &str) -> Option<(&str, &str)> {
    let (key, value) = text.split_once(':')?;
    let first = key.chars().next()?;
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    let name_ok = (first.is_ascii_alphabetic() || first == '_') && key.chars().all(plain);
    let value_ok = value.is_empty() || value.starts_with(' ');
    (name_ok && value_ok).then_some((key, value))
}

/// Whether a top-level line is a bare `---` that opens the document. One after
/// any top-level content starts a second document, which is an error.
fn opening_marker(text: &str, n: usize, top_seen: bool) -> Result<bool, String> {
    match (text == "---", top_seen) {
        (true, true) => Err(format!("line {n}: a second YAML document")),
        (marker, _) => Ok(marker),
    }
}

/// A line whose first character after its indent is `#`. It is a comment unless
/// it sits deeper than the equation keys, where it may be the text of a value:
/// there it is held to the same depth rules as any other deeper line.
fn hash_line(line: &str, n: usize, top: &TopLevel, block: &mut Block) -> Result<(), String> {
    let depth = line.len() - line.trim_start_matches(' ').len();
    match block.indent {
        Some(want) if top.in_block && depth > want => deeper(depth, n, block),
        _ => Ok(()),
    }
}

/// A line deeper than the equation keys: refused after a key with a value on
/// its line, and when it sits left of the first line under its key.
fn deeper(depth: usize, n: usize, block: &mut Block) -> Result<(), String> {
    if block.inline {
        return Err(format!(
            "line {n}: a deeper line after an equation with a value"
        ));
    }
    match depth < *block.child.get_or_insert(depth) {
        true => Err(format!("line {n}: mixed indent under an equation")),
        false => Ok(()),
    }
}

/// An indented line inside the equations block: an equation key at the block
/// indent, nothing for a deeper line.
fn block_key(line: &str, n: usize, block: &mut Block) -> Result<Option<String>, String> {
    let depth = line.len() - line.trim_start_matches(' ').len();
    if line[depth..].starts_with('\t') {
        return Err(format!("line {n}: tab indentation under `equations`"));
    }
    let want = *block.indent.get_or_insert(depth);
    if depth > want {
        return deeper(depth, n, block).map(|()| None);
    }
    block.child = None;
    let text = strip_comment(&line[depth..]);
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    let key = text
        .split_once(':')
        .filter(|(_, rest)| rest.is_empty() || rest.starts_with(' '));
    match key {
        Some((key, rest)) if depth == want && !key.is_empty() && key.chars().all(plain) => {
            block.inline = !matches!(rest.trim().chars().next(), None | Some('|' | '>'));
            Ok(Some(key.to_string()))
        }
        _ => Err(format!(
            "line {n}: `{}` is not a plain equation key at the block indent",
            text.trim()
        )),
    }
}

/// `line` without a trailing ` # comment`, right-trimmed.
fn strip_comment(line: &str) -> &str {
    let end = line.find(" #").unwrap_or(line.len());
    line[..end].trim_end()
}

/// Whether Rust source declares `fn <name>`: the tokens `fn`, the name, then
/// `(` or `<`, outside comments and string or character literals. Macros are
/// not expanded, so a function written inside a macro body counts.
pub(crate) fn declares_fn(src: &str, name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    let code = code_only(src);
    let mut from = 0;
    while let Some(offset) = code[from..].find("fn") {
        let at = from + offset;
        from = at + 2;
        let starts_word = !code[..at].ends_with(is_ident);
        if starts_word && names_fn(&code[at + 2..], name) {
            return true;
        }
    }
    false
}

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// `after` is the text right after an `fn` keyword.
fn names_fn(after: &str, name: &str) -> bool {
    let rest = after.trim_start();
    if rest.len() == after.len() {
        return false;
    }
    let rest = rest.strip_prefix("r#").unwrap_or(rest);
    let name = name.strip_prefix("r#").unwrap_or(name);
    let ident_len = rest.find(|c| !is_ident(c)).unwrap_or(rest.len());
    let next = rest[ident_len..].trim_start().chars().next();
    &rest[..ident_len] == name && matches!(next, Some('(' | '<'))
}

/// `src` with every comment and every string or character literal replaced
/// by spaces (line breaks kept).
fn code_only(src: &str) -> String {
    let c: Vec<char> = src.chars().collect();
    let mut out = String::with_capacity(src.len());
    let mut i = 0;
    while i < c.len() {
        let end = non_code_end(&c, i);
        if end == i {
            out.push(c[i]);
            i += 1;
            continue;
        }
        let blank = |ch: &char| if *ch == '\n' { '\n' } else { ' ' };
        out.extend(c[i..end].iter().map(blank));
        i = end;
    }
    out
}

/// The end of the comment or literal that starts at `i`, or `i` for code.
fn non_code_end(c: &[char], i: usize) -> usize {
    let after_word = i > 0 && is_ident(c[i - 1]);
    match (c[i], c.get(i + 1)) {
        ('/', Some('/')) => c[i..]
            .iter()
            .position(|ch| *ch == '\n')
            .map_or(c.len(), |p| i + p),
        ('/', Some('*')) => block_comment_end(c, i),
        ('"', _) => string_end(c, i + 1),
        ('\'', _) => char_end(c, i),
        ('r' | 'b' | 'c', _) if !after_word => prefixed_literal_end(c, i),
        _ => i,
    }
}

/// Block comments nest in Rust.
fn block_comment_end(c: &[char], start: usize) -> usize {
    let mut depth = 0usize;
    let mut i = start;
    while i < c.len() {
        match (c[i], c.get(i + 1)) {
            ('/', Some('*')) => {
                depth += 1;
                i += 2;
            }
            ('*', Some('/')) => {
                depth -= 1;
                i += 2;
                if depth == 0 {
                    return i;
                }
            }
            _ => i += 1,
        }
    }
    c.len()
}

/// The index after the closing quote of a string whose body starts at `from`.
fn string_end(c: &[char], from: usize) -> usize {
    let mut i = from;
    while i < c.len() {
        match c[i] {
            '\\' => i += 2,
            '"' => return i + 1,
            _ => i += 1,
        }
    }
    c.len()
}

/// A character literal, or just the quote of a lifetime.
fn char_end(c: &[char], i: usize) -> usize {
    if c.get(i + 1) == Some(&'\\') {
        let close = c[(i + 3).min(c.len())..].iter().position(|ch| *ch == '\'');
        return close.map_or(c.len(), |p| (i + 3).min(c.len()) + p + 1);
    }
    if c.get(i + 2) == Some(&'\'') {
        return i + 3;
    }
    i + 1
}

/// `b"…"`, `b'…'`, `r"…"`, `r#"…"#`, `br#"…"#`; `i` itself when the `r` or `b`
/// starts an identifier instead (`r#fn`, `bar`).
fn prefixed_literal_end(c: &[char], i: usize) -> usize {
    let mut j = i;
    if c[j] == 'b' || c[j] == 'c' {
        j += 1;
        if c[i] == 'b' && c.get(j) == Some(&'\'') {
            return char_end(c, j);
        }
        if c.get(j) == Some(&'"') {
            return string_end(c, j + 1);
        }
    }
    if c.get(j) != Some(&'r') {
        return i;
    }
    let hashes = c[j + 1..].iter().take_while(|ch| **ch == '#').count();
    let open = j + 1 + hashes;
    if c.get(open) != Some(&'"') {
        return i;
    }
    let closes = |at: usize| {
        c[at] == '"'
            && c[at + 1..]
                .iter()
                .take(hashes)
                .filter(|ch| **ch == '#')
                .count()
                == hashes
    };
    (open + 1..c.len())
        .find(|at| closes(*at))
        .map_or(c.len(), |at| at + 1 + hashes)
}

/// BIND-001 to BIND-004: at most one problem per entry and one per unbound pair.
pub(crate) fn problems(
    root: &Path,
    bindings: &[Binding],
    equations: &[(String, String)],
) -> Vec<String> {
    let want: BTreeSet<(&str, &str)> = equations
        .iter()
        .map(|(c, e)| (c.as_str(), e.as_str()))
        .collect();
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for b in bindings {
        let pair = (b.contract.as_str(), b.equation.as_str());
        let label = format!("{}#{}", b.contract, b.equation);
        if !seen.insert(pair) {
            out.push(format!("{label}: bound more than once"));
        } else if !want.contains(&pair) {
            out.push(format!("{label}: no such contract equation"));
        } else if let Some(problem) = entry_problem(root, b) {
            out.push(format!("{label}: {problem}"));
        }
    }
    for (contract, equation) in want.difference(&seen) {
        out.push(format!("{contract}#{equation}: equation has no binding"));
    }
    out
}

fn entry_problem(root: &Path, b: &Binding) -> Option<String> {
    match b.status.as_str() {
        "implemented" => implemented_problem(root, b),
        "pending" => pending_problem(b),
        other => Some(format!(
            "status `{other}` is not `implemented` or `pending`"
        )),
    }
}

fn pending_problem(b: &Binding) -> Option<String> {
    if b.function.is_some() {
        return Some("a pending entry names a function; bind it as implemented".into());
    }
    let digits = b.ticket.as_deref().and_then(|t| t.strip_prefix('#'));
    let is_number =
        |d: &str| !d.is_empty() && !d.starts_with('0') && d.bytes().all(|c| c.is_ascii_digit());
    match digits {
        Some(d) if is_number(d) => None,
        _ => Some("a pending entry needs `ticket: '#N'` (quoted, N a positive number)".into()),
    }
}

fn implemented_problem(root: &Path, b: &Binding) -> Option<String> {
    let Some(file) = b.file.as_deref().filter(|f| !f.is_empty()) else {
        return Some("an implemented entry needs a `file`".into());
    };
    let rel = Path::new(file);
    if !rel.components().all(|c| matches!(c, Component::Normal(_))) {
        return Some(format!(
            "`{file}` is not a plain path inside the repository"
        ));
    }
    let full = root.join(rel);
    if !full.is_file() {
        return Some(format!("file `{file}` does not exist"));
    }
    if !resolves_inside(root, &full) {
        return Some(format!("`{file}` resolves outside the repository"));
    }
    match b.function.as_deref() {
        Some(function) => {
            function_problem(&full, file, b, function).or_else(|| module_path_problem(file, b))
        }
        None => {
            let rust_source =
                file.ends_with(".rs") && rel.components().any(|c| c.as_os_str() == "src");
            if rust_source {
                return Some(format!("`{file}` is Rust source; name the `function`"));
            }
            notes_problem(b)
        }
    }
}

/// The modules a Rust file's place in the tree fixes, without the crate name:
/// the path after `src/` (the file name alone when there is no `src/`), minus
/// `.rs` and the `mod`, `lib` and `main` file names (#1254).
pub(crate) fn module_tail(file: &str) -> Vec<String> {
    let parts: Vec<&str> = file.split('/').collect();
    let from = match parts.iter().position(|p| *p == "src") {
        Some(src) => src + 1,
        None => parts.len().saturating_sub(1),
    };
    let mut tail: Vec<String> = parts[from..].iter().map(|p| (*p).to_string()).collect();
    // Only the file name loses `.rs`, and only it can be `mod`, `lib` or `main`:
    // a directory with one of those names is a module like any other.
    if let Some(last) = tail.pop() {
        let stem = last.strip_suffix(".rs").unwrap_or(&last);
        if !matches!(stem, "mod" | "lib" | "main") {
            tail.push(stem.to_string());
        }
    }
    tail
}

/// `pv validate` refuses an implemented function with no `module_path`
/// (BINDING-005). It must be `<crate>` then the modules of `file`, so the two
/// keys cannot name different modules. The crate part is checked for shape only.
fn module_path_problem(file: &str, b: &Binding) -> Option<String> {
    let want = module_tail(file).join("::");
    let Some(path) = b.module_path.as_deref() else {
        return Some(format!(
            "an implemented function needs `module_path: <crate>::{want}`"
        ));
    };
    let krate = path.split("::").next().unwrap_or(path);
    let whole = if want.is_empty() {
        krate.to_string()
    } else {
        format!("{krate}::{want}")
    };
    let named = !krate.is_empty()
        && krate
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    (!named || path != whole)
        .then(|| format!("`module_path: {path}` is not `<crate>::{want}`, the modules of `{file}`"))
}

/// An implemented entry with no function says in `notes` what discharges it.
fn notes_problem(b: &Binding) -> Option<String> {
    let blank = b.notes.as_deref().is_none_or(|n| n.trim().is_empty());
    blank.then(|| {
        "an implemented entry without a `function` needs `notes` saying what discharges it".into()
    })
}

/// Whether `full`, with every symbolic link followed, is still under `root`.
fn resolves_inside(root: &Path, full: &Path) -> bool {
    match (root.canonicalize(), full.canonicalize()) {
        (Ok(root), Ok(full)) => full.starts_with(root),
        _ => false,
    }
}

/// Every `(contract file, equation)` pair of `contracts/*.yaml`, binding.yaml
/// excepted. A contract that cannot be read, or whose `equations` mapping is
/// written in a layout this reader does not know, is an error.
fn repo_equations(contracts: &Path) -> Result<Vec<(String, String)>, String> {
    let entries = std::fs::read_dir(contracts).map_err(|e| format!("contracts/: {e}"))?;
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| format!("contracts/: {e}"))?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|n| format!("contracts/{}: the name is not UTF-8", n.to_string_lossy()))?;
        if name.ends_with(".yaml") && name != "binding.yaml" {
            names.push(name);
        }
    }
    names.sort();
    let mut out = Vec::new();
    for name in names {
        let src = std::fs::read_to_string(contracts.join(&name))
            .map_err(|e| format!("contracts/{name}: {e}"))?;
        let equations = contract_equations(&src).map_err(|e| format!("contracts/{name}: {e}"))?;
        out.extend(
            equations
                .into_iter()
                .map(|equation| (name.clone(), equation)),
        );
    }
    Ok(out)
}

/// BIND-005: the whole decision for a repository root.
pub(crate) fn check_repo(root: &Path) -> Verdict {
    let contracts = root.join("contracts");
    if std::fs::symlink_metadata(&contracts).is_err() {
        return Verdict::NotARepository;
    }
    let fail = |problem: String| Verdict::Problems(vec![problem]);
    if !contracts.is_dir() {
        return fail("contracts exists but is not a directory".to_string());
    }
    let yaml = match std::fs::read_to_string(contracts.join("binding.yaml")) {
        Ok(y) => y,
        Err(e) => return fail(format!("contracts/binding.yaml: {e}")),
    };
    let bindings = match parse_bindings(&yaml) {
        Ok(b) => b,
        Err(e) => return fail(format!("contracts/binding.yaml: {e}")),
    };
    let equations = match repo_equations(&contracts) {
        Ok(e) => e,
        Err(e) => return fail(e),
    };
    let mut found = problems(root, &bindings, &equations);
    found.extend(key_problems(&bindings));
    found.extend(condition_problems(&bindings));
    if !found.is_empty() {
        return Verdict::Problems(found);
    }
    let implemented = bindings
        .iter()
        .filter(|b| b.status == "implemented")
        .count();
    Verdict::Bound {
        implemented,
        pending: bindings.len() - implemented,
        env: bindings.iter().flat_map(env_pairs).collect(),
        watched: bindings
            .iter()
            .filter_map(|b| b.file.as_deref())
            .map(|f| root.join(f))
            .collect(),
    }
}

/// BIND-003 and MACRO-001 for an entry that names a `function`.
fn function_problem(full: &Path, file: &str, b: &Binding, function: &str) -> Option<String> {
    let src = std::fs::read_to_string(full).ok();
    if !src.as_deref().is_some_and(|s| declares_fn(s, function)) {
        return Some(format!("`{file}` does not declare `fn {function}`"));
    }
    let (contract, equation) = (contract_name(b), b.equation.as_str());
    let carried = !file.ends_with(".rs")
        || src.is_some_and(|s| carries_contract(&s, contract, equation, function));
    (!carried).then(|| {
        format!(
            "`{file}`: `fn {function}` does not carry `#[contract(\"{contract}\", equation = \"{equation}\")]`"
        )
    })
}

/// MACRO-001: whether Rust source carries, as code, the attribute
/// `#[contract("<contract>", equation = "<equation>")]` on `fn <function>`:
/// after it come only blank space, comments and further attributes, then a
/// function header that declares the name.
pub(crate) fn carries_contract(src: &str, contract: &str, equation: &str, function: &str) -> bool {
    let plain = |s: &str| !s.is_empty() && s.chars().all(|c| is_ident(c) || c == '-' || c == '.');
    if !plain(contract) || !plain(equation) {
        return false;
    }
    let text: Vec<char> = src.chars().collect();
    let code: Vec<char> = code_only(src).chars().collect();
    let open: Vec<char> = "#[contract(".chars().collect();
    let want: Vec<char> = format!("#[contract(\"{contract}\", equation = \"{equation}\")]")
        .chars()
        .collect();
    (0..code.len()).any(|at| {
        code[at..].starts_with(&open)
            && text[at..].starts_with(&want)
            && heads_fn(&code[at + want.len()..], function)
    })
}

/// Whether `code` (comments and literals already blanked) is attributes and
/// then a function header declaring `name`.
fn heads_fn(code: &[char], name: &str) -> bool {
    let rest: String = code.iter().collect();
    let mut rest = rest.trim_start();
    while rest.starts_with("#[") {
        let Some(end) = attribute_end(rest) else {
            return false;
        };
        rest = rest[end..].trim_start();
    }
    let qualifier = |c: char| is_ident(c) || c.is_whitespace() || matches!(c, '(' | ')' | ':');
    let words = rest.find(|c| !qualifier(c)).unwrap_or(rest.len());
    let header = &rest[..words];
    let mut from = 0;
    while let Some(offset) = header[from..].find("fn") {
        let at = from + offset;
        from = at + 2;
        if !header[..at].ends_with(is_ident) {
            return names_fn(&rest[at + 2..], name);
        }
    }
    false
}

/// The end of the attribute that starts `text` (`#[` ... its matching `]`).
fn attribute_end(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (at, c) in text.char_indices() {
        match c {
            '[' => depth += 1,
            ']' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(at + 1);
                }
            }
            _ => {}
        }
    }
    None
}

/// COND-002: the entry's status under its variable, then its conditions under the
/// names `#[contract]` reads: `<KEY>_PRE_COUNT`, `<KEY>_PRE_<i>`, and `POST` likewise.
fn env_pairs(b: &Binding) -> Vec<(String, String)> {
    let key = env_var_name(b);
    let mut out = vec![(key.clone(), b.status.clone())];
    for (kind, list) in [("PRE", &b.requires), ("POST", &b.ensures)] {
        if list.is_empty() {
            continue;
        }
        out.push((format!("{key}_{kind}_COUNT"), list.len().to_string()));
        for (i, expr) in list.iter().enumerate() {
            out.push((format!("{key}_{kind}_{i}"), expr.clone()));
        }
    }
    out
}

/// COND-003: conditions on an entry `#[contract]` would never read them for. Only
/// `rash/build.rs` hands the registry to the macro, so only a bound function in a
/// `.rs` file under `rash/src/` has its conditions checked.
fn condition_problems(bindings: &[Binding]) -> Vec<String> {
    bindings
        .iter()
        .filter(|b| !(b.requires.is_empty() && b.ensures.is_empty()))
        .filter(|b| {
            let in_rash = b
                .file
                .as_deref()
                .is_some_and(|f| f.starts_with("rash/src/") && f.ends_with(".rs"));
            !(b.status == "implemented" && b.function.is_some() && in_rash)
        })
        .map(|b| {
            format!(
                "{}#{}: conditions on an entry that is not an implemented function in a `.rs` file under rash/src/ are never checked",
                b.contract, b.equation
            )
        })
        .collect()
}

/// MACRO-003: every entry's variable is a plain name, no two entries share one
/// (each of them is reported), and none is a name the macro reads as a condition
/// of another entry.
fn key_problems(bindings: &[Binding]) -> Vec<String> {
    let mut uses: BTreeMap<String, usize> = BTreeMap::new();
    for b in bindings {
        *uses.entry(env_var_name(b)).or_insert(0) += 1;
    }
    let mut out = Vec::new();
    for b in bindings {
        let key = env_var_name(b);
        let label = format!("{}#{}", b.contract, b.equation);
        let plain = key
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
        if !plain {
            out.push(format!("{label}: `{key}` is not a variable name"));
        } else if uses.get(&key).copied().unwrap_or(0) > 1 {
            out.push(format!("{label}: entries share the variable `{key}`"));
        } else if key == "CONTRACT_BINDING_SOURCE" {
            out.push(format!(
                "{label}: `{key}` is the marker that hands the registry to `#[contract]`"
            ));
        } else if reads_as_condition(&key) {
            out.push(format!(
                "{label}: `{key}` is a name `#[contract]` reads as a condition of another equation"
            ));
        }
    }
    out
}

/// The macro reads `<KEY>_PRE_COUNT`, `<KEY>_PRE_<n>`, `<KEY>_POST_COUNT` and
/// `<KEY>_POST_<n>` as the conditions of `<KEY>`.
fn reads_as_condition(key: &str) -> bool {
    ["_PRE_", "_POST_"].iter().any(|marker| {
        key.rfind(marker).is_some_and(|at| {
            let tail = &key[at + marker.len()..];
            tail == "COUNT" || (!tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit()))
        })
    })
}
