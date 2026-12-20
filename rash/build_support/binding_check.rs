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
    /// No `contracts/` directory: a crates.io package, nothing to check.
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
pub(crate) fn contract_equations(src: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut in_equations = false;
    for line in src.lines() {
        if is_top_level(line) {
            in_equations = line.trim_end() == "equations:";
        } else if in_equations {
            out.extend(two_space_key(line).map(str::to_string));
        }
    }
    out
}

/// A line that starts a top-level YAML key (not blank, indented or a comment).
fn is_top_level(line: &str) -> bool {
    !matches!(line.chars().next(), None | Some(' ' | '#'))
}

/// The key of a mapping entry indented by exactly two spaces.
fn two_space_key(line: &str) -> Option<&str> {
    let rest = line.strip_prefix("  ")?;
    if rest.starts_with(' ') {
        return None;
    }
    let (key, _) = rest.split_once(':')?;
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    (!key.is_empty() && key.chars().all(plain)).then_some(key)
}

/// Whether Rust source declares `fn <name>` (any visibility), outside a `//` comment.
pub(crate) fn declares_fn(src: &str, name: &str) -> bool {
    !name.is_empty() && src.lines().any(|line| line_declares(line, name))
}

fn line_declares(line: &str, name: &str) -> bool {
    let t = line.trim_start();
    if t.starts_with("//") {
        return false;
    }
    let Some(at) = t.find("fn ") else {
        return false;
    };
    let qualifier = |tok: &str| {
        matches!(
            tok,
            "pub" | "const" | "async" | "unsafe" | "extern" | "default"
        ) || tok.starts_with("pub(")
            || tok.starts_with('"')
    };
    if !t[..at].split_whitespace().all(qualifier) {
        return false;
    }
    let after = &t[at + 3..];
    let ident_len = after
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(after.len());
    let next = after[ident_len..].trim_start().chars().next();
    &after[..ident_len] == name && matches!(next, Some('(' | '<'))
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
    match digits {
        Some(d) if !d.is_empty() && d.bytes().all(|c| c.is_ascii_digit()) => None,
        _ => Some("a pending entry needs `ticket: '#N'`".into()),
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

/// Every `(contract file, equation)` pair of `contracts/*.yaml`, binding.yaml excepted.
fn repo_equations(contracts: &Path) -> Result<Vec<(String, String)>, String> {
    let entries = std::fs::read_dir(contracts).map_err(|e| format!("contracts/: {e}"))?;
    let mut names: Vec<String> = entries
        .flatten()
        .filter(|e| e.path().is_file())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.ends_with(".yaml") && n != "binding.yaml")
        .collect();
    names.sort();
    let mut out = Vec::new();
    for name in names {
        let src = std::fs::read_to_string(contracts.join(&name))
            .map_err(|e| format!("contracts/{name}: {e}"))?;
        for equation in contract_equations(&src) {
            out.push((name.clone(), equation));
        }
    }
    Ok(out)
}

/// BIND-005: the whole decision for a repository root.
pub(crate) fn check_repo(root: &Path) -> Verdict {
    let contracts = root.join("contracts");
    if !contracts.is_dir() {
        return Verdict::NotARepository;
    }
    let fail = |problem: String| Verdict::Problems(vec![problem]);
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
