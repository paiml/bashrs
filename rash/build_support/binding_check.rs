//! CE-3 (#1234): checks `contracts/binding.yaml` against the contracts and
//! the source tree. Shared by `build.rs` and `tests/build_binding_check.rs`
//! (each includes this file with `#[path]`, next to `binding_yaml.rs`).
//!
//! Contract: `.pmat-work/1234/contract.json` (BIND-001 to BIND-006).

use crate::binding_yaml::{parse_bindings, Binding};
use std::collections::BTreeSet;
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
    if let Some(found) = unreadable_text(src) {
        return Err(found);
    }
    let mut out = Vec::new();
    let mut top = TopLevel::default();
    let mut indent = None;
    for (n, line) in src.lines().enumerate() {
        let line_no = n + 1;
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        if !line.starts_with([' ', '\t']) {
            top.read(strip_comment(line), line_no)?;
        } else if !top.content {
            return Err(format!("line {line_no}: the document is indented"));
        } else if top.in_block {
            out.extend(block_key(line, line_no, &mut indent)?);
        }
    }
    match repeated(&out) {
        Some(key) => Err(format!("equation `{key}` is written twice")),
        None => Ok(out),
    }
}

/// The first thing in the text that YAML reads as a line break or refuses and
/// this reader would not: a carriage return without a line feed, another
/// control character, a Unicode line or paragraph separator, or a tab on an
/// otherwise blank line.
fn unreadable_text(src: &str) -> Option<String> {
    for (n, line) in src.split('\n').enumerate() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let odd = |c: char| (c.is_control() && c != '\t') || c == '\u{2028}' || c == '\u{2029}';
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

/// What the top-level lines read so far say about the document.
#[derive(Default)]
struct TopLevel {
    /// A key or a list item was read.
    content: bool,
    /// The `equations` key was read.
    equations: bool,
    /// The last top-level line opened the `equations` block.
    in_block: bool,
}

impl TopLevel {
    fn read(&mut self, text: &str, n: usize) -> Result<(), String> {
        if opening_marker(text, n, self.content)? {
            return Ok(());
        }
        self.content = true;
        self.in_block = opens_equations(text, n, self.in_block, &mut self.equations)?;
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

/// An indented line inside the equations block: an equation key at the block
/// indent, nothing for a deeper line.
fn block_key(line: &str, n: usize, indent: &mut Option<usize>) -> Result<Option<String>, String> {
    let depth = line.len() - line.trim_start_matches(' ').len();
    if line[depth..].starts_with('\t') {
        return Err(format!("line {n}: tab indentation under `equations`"));
    }
    let want = *indent.get_or_insert(depth);
    if depth > want {
        return Ok(None);
    }
    let text = strip_comment(&line[depth..]);
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    let key = text
        .split_once(':')
        .map(|(key, rest)| (key, rest.is_empty() || rest.starts_with(' ')));
    match key {
        Some((key, true)) if depth == want && !key.is_empty() && key.chars().all(plain) => {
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
            let declared = std::fs::read_to_string(&full)
                .map(|src| declares_fn(&src, function))
                .unwrap_or(false);
            (!declared).then(|| format!("`{file}` does not declare `fn {function}`"))
        }
        None => {
            let rust_source =
                file.ends_with(".rs") && rel.components().any(|c| c.as_os_str() == "src");
            rust_source.then(|| format!("`{file}` is Rust source; name the `function`"))
        }
    }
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
    let found = problems(root, &bindings, &equations);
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
        watched: bindings
            .iter()
            .filter_map(|b| b.file.as_deref())
            .map(|f| root.join(f))
            .collect(),
    }
}
