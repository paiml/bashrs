//! Runner-label rule, decided on parsed YAML (replaces the line scanner in scripts/ci/).
//!
//! Rules:
//! - no job of a pull_request workflow runs on clean-room (labels compared lowercased);
//! - a pull_request job whose runs-on names only generic self-hosted labels FAILS (clean-room matches);
//! - every pull_request call to sovereign-ci.yml passes with.runs_on (a JSON list) with tier2 and
//!   without clean-room;
//! - the release jobs (release.yml:release, binary-release.yml:build and :summary) keep clean-room;
//! - decisions are made on resolved values: the parser expands aliases; a `<<` merge key FAILS (refused);
//! - key case is checked by position only (root, `on`, triggers, jobs, job, strategy, step);
//!   runs-on, runs_on and uses FAIL in any other case anywhere;
//! - duplicate keys FAIL; anchors, aliases and tags on a runs-on or with node FAIL (refused, not read);
//! - a value the checker cannot read on a pull_request job FAILS closed; a parse error FAILS.
//!
//! Run: `scripts/ci/runner-labels.sh` (or `cargo test -p bashrs-specs --test runner_labels`).

use serde_saphyr::granit_parser::{Event, Parser};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const CLEAN_ROOM: &str = "clean-room";

// -------------------------------------------------------------------------------------------
// Checker
// -------------------------------------------------------------------------------------------

/// Release jobs that must keep clean-room: (file, job).
const RELEASE_JOBS: &[(&str, &str)] = &[
    ("release.yml", "release"),
    ("binary-release.yml", "build"),
    ("binary-release.yml", "summary"),
];
const RELEASE_FILES: &[&str] = &["release.yml", "binary-release.yml"];
const GENERIC_LABELS: &[&str] = &["self-hosted", "x64", "arm64", "linux"];

/// Workflow schema keys (and sovereign-ci's `runs_on` input). A mapping key that equals one of
/// these only in another letter case is non-canonical: it is refused, never read as the schema key.
const SCHEMA_KEYS: &[&str] = &[
    "on",
    "jobs",
    "runs-on",
    "runs_on",
    "uses",
    "with",
    "needs",
    "strategy",
    "matrix",
    "include",
    "exclude",
    "steps",
    "name",
    "env",
    "if",
    "run",
    "id",
    "permissions",
    "concurrency",
    "timeout-minutes",
    "continue-on-error",
    "container",
    "services",
    "outputs",
    "secrets",
    "inputs",
    "defaults",
    "shell",
    "working-directory",
    "pull_request",
    "pull_request_target",
    "push",
    "workflow_call",
    "workflow_dispatch",
    "schedule",
    "tags",
    "branches",
    "paths",
    "types",
    "fail-fast",
    "max-parallel",
    "cancel-in-progress",
    "group",
    "default",
    "required",
    "description",
    "type",
    "options",
    "value",
];

/// Keys refused in any letter case other than the canonical one, at any position.
const ANYWHERE_KEYS: &[&str] = &["runs-on", "runs_on", "uses"];

/// A parsed YAML node. Aliases are expanded while building, so checks read values. A `<<` merge
/// key is refused, not resolved. `props` is set when the node carried an anchor, a tag or was
/// reached through an alias.
#[derive(Clone, Debug)]
enum Node {
    Scalar {
        text: String,
        line: usize,
        props: bool,
    },
    Seq {
        items: Vec<Node>,
        props: bool,
    },
    Map {
        entries: Vec<Entry>,
        props: bool,
    },
}

#[derive(Clone, Debug)]
struct Entry {
    key: String,
    line: usize,
    value: Node,
}

/// Where a node sits in a workflow. Only the schema positions have their keys case-checked; every
/// other mapping is user data (job IDs, secrets, matrix dimensions, inputs/outputs, `with`, `env`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    Root,
    On,
    Trigger,
    Jobs,
    Job,
    Strategy,
    /// A `steps:` sequence; its mappings are `Step`s.
    Steps,
    Step,
    Free,
}

enum Frame {
    Seq {
        items: Vec<Node>,
        props: bool,
        anchor: usize,
        role: Role,
    },
    Map {
        entries: Vec<Entry>,
        pending: Option<(String, usize)>,
        props: bool,
        anchor: usize,
        role: Role,
    },
}

/// The role of a child value, from its parent's role and the parent's key for it. Positions are
/// structural: a job named `env` is a Job, and the mapping under `env:` at the root is Free.
fn child_role(parent: Role, key: Option<&str>) -> Role {
    match (parent, key) {
        (Role::Root, Some("on")) => Role::On,
        (Role::Root, Some("jobs")) => Role::Jobs,
        (Role::On, _) => Role::Trigger,
        (Role::Jobs, _) => Role::Job,
        (Role::Job, Some("strategy")) => Role::Strategy,
        (Role::Job, Some("steps")) => Role::Steps,
        _ => Role::Free,
    }
}

struct Builder<'a> {
    file: &'a str,
    stack: Vec<Frame>,
    anchors: HashMap<usize, Node>,
    root: Option<Node>,
    defects: Vec<String>,
}

fn with_props(mut n: Node) -> Node {
    match &mut n {
        Node::Scalar { props, .. } | Node::Seq { props, .. } | Node::Map { props, .. } => {
            *props = true
        }
    }
    n
}

impl Builder<'_> {
    fn add(&mut self, node: Node) {
        match self.stack.last_mut() {
            None => {
                if self.root.is_some() {
                    self.defects
                        .push(format!("{}: more than one YAML document", self.file));
                } else {
                    self.root = Some(node);
                }
            }
            Some(Frame::Seq { items, .. }) => items.push(node),
            Some(Frame::Map {
                entries, pending, ..
            }) => match pending.take() {
                None => match node {
                    Node::Scalar { text, line, .. } => *pending = Some((text, line)),
                    _ => self
                        .defects
                        .push(format!("{}: non-scalar mapping key", self.file)),
                },
                Some((key, line)) => entries.push(Entry {
                    key,
                    line,
                    value: node,
                }),
            },
        }
    }

    fn finish(&mut self, node: Node, anchor: usize) {
        if anchor != 0 {
            self.anchors.insert(anchor, node.clone());
        }
        self.add(node);
    }

    /// The role of the next node to start, from the enclosing mapping's pending key.
    fn child_role_here(&self) -> Role {
        match self.stack.last() {
            None => Role::Root,
            Some(Frame::Map { role, pending, .. }) => {
                child_role(*role, pending.as_ref().map(|(k, _)| k.as_str()))
            }
            Some(Frame::Seq { role, .. }) => {
                if *role == Role::Steps {
                    Role::Step
                } else {
                    Role::Free
                }
            }
        }
    }

    fn event(&mut self, ev: Event<'_>, line: usize) {
        match ev {
            Event::Scalar(value, _style, anchor, tag) => {
                let node = Node::Scalar {
                    text: value.into_owned(),
                    line,
                    props: anchor != 0 || tag.is_some(),
                };
                self.finish(node, anchor);
            }
            Event::SequenceStart(_, anchor, tag) => {
                let role = match self.stack.last() {
                    Some(Frame::Map { role, pending, .. }) => {
                        child_role(*role, pending.as_ref().map(|(k, _)| k.as_str()))
                    }
                    _ => Role::Free,
                };
                self.stack.push(Frame::Seq {
                    items: Vec::new(),
                    props: anchor != 0 || tag.is_some(),
                    anchor,
                    role,
                })
            }
            Event::SequenceEnd => {
                if let Some(Frame::Seq {
                    items,
                    props,
                    anchor,
                    ..
                }) = self.stack.pop()
                {
                    self.finish(Node::Seq { items, props }, anchor);
                }
            }
            Event::MappingStart(_, anchor, tag) => {
                let role = self.child_role_here();
                self.stack.push(Frame::Map {
                    entries: Vec::new(),
                    pending: None,
                    props: anchor != 0 || tag.is_some(),
                    anchor,
                    role,
                })
            }
            Event::MappingEnd => {
                if let Some(Frame::Map {
                    entries,
                    props,
                    anchor,
                    ..
                }) = self.stack.pop()
                {
                    self.finish(Node::Map { entries, props }, anchor);
                }
            }
            Event::Alias(id) => match self.anchors.get(&id).cloned() {
                Some(n) => self.add(with_props(n)),
                None => self.defects.push(format!(
                    "{}: alias to an unknown anchor (line {line})",
                    self.file
                )),
            },
            _ => {}
        }
    }
}

/// Parses one file into a resolved tree. A parse error is a defect (fails closed).
fn parse(file: &str, text: &str, defects: &mut Vec<String>) -> Option<Node> {
    let mut b = Builder {
        file,
        stack: Vec::new(),
        anchors: HashMap::new(),
        root: None,
        defects: Vec::new(),
    };
    for item in Parser::new_from_str(text) {
        match item {
            Ok((ev, span)) => b.event(ev, span.start.line()),
            Err(e) => {
                defects.push(format!("{file}: YAML parse error: {e}"));
                return None;
            }
        }
    }
    defects.append(&mut b.defects);
    // An empty or comment-only document is no workflow. It is a defect for any workflow file,
    // so it can never be skipped as if it were checked.
    match &b.root {
        None => defects.push(format!("{file}: empty YAML document (no workflow)")),
        Some(Node::Scalar { text, .. }) if text.is_empty() => {
            defects.push(format!("{file}: empty YAML document (no workflow)"))
        }
        _ => {}
    }
    if let Some(root) = &b.root {
        check_tree(file, root, Role::Root, defects);
    }
    b.root
        .filter(|r| !matches!(r, Node::Scalar { text, .. } if text.is_empty()))
}

/// Keys that are refused: a `<<` merge key (merges are not read), a key equal to runs-on, runs_on
/// or uses in any letter case, a schema key in another case at a schema position, and a repeated
/// key naming both lines. Walks the final tree, so an alias is checked where it lands.
fn check_keys(file: &str, entries: &[Entry], role: Role, d: &mut Vec<String>) {
    let checked = matches!(
        role,
        Role::Root | Role::On | Role::Trigger | Role::Job | Role::Strategy | Role::Step
    );
    let canon: &[&str] = if checked { SCHEMA_KEYS } else { ANYWHERE_KEYS };
    for (i, e) in entries.iter().enumerate() {
        if e.key == "<<" {
            d.push(format!("{file} line {}: merge key (refused)", e.line));
        }
        if let Some(s) = canon
            .iter()
            .find(|s| s.eq_ignore_ascii_case(&e.key) && **s != e.key)
        {
            d.push(format!(
                "{file} line {}: non-canonical key case (refused): {} (canonical {s})",
                e.line, e.key
            ));
        }
        if let Some(first) = entries[..i].iter().find(|p| p.key == e.key) {
            d.push(format!(
                "{file} lines {} and {}: duplicate key {}",
                first.line, e.line, e.key
            ));
        }
    }
}

/// Checks every key in the tree, each node under the role its position gives it.
fn check_tree(file: &str, node: &Node, role: Role, d: &mut Vec<String>) {
    match node {
        Node::Scalar { .. } => {}
        Node::Seq { items, .. } => {
            let item_role = if role == Role::Steps {
                Role::Step
            } else {
                Role::Free
            };
            for item in items {
                check_tree(file, item, item_role, d);
            }
        }
        Node::Map { entries, .. } => {
            check_keys(file, entries, role, d);
            for e in entries {
                check_tree(file, &e.value, child_role(role, Some(&e.key)), d);
            }
        }
    }
}

impl Node {
    fn get(&self, key: &str) -> Option<&Node> {
        match self {
            Node::Map { entries, .. } => entries.iter().find(|e| e.key == key).map(|e| &e.value),
            _ => None,
        }
    }

    fn text(&self) -> Option<&str> {
        match self {
            Node::Scalar { text, .. } => Some(text),
            _ => None,
        }
    }

    fn props(&self) -> bool {
        match self {
            Node::Scalar { props, .. } | Node::Seq { props, .. } | Node::Map { props, .. } => {
                *props
            }
        }
    }
}

fn lower(s: &str) -> String {
    s.to_lowercase()
}

/// Triggers named by `on:`: a scalar, a sequence of scalars, or a mapping's keys.
fn triggers(on: Option<&Node>) -> Vec<String> {
    match on {
        Some(Node::Scalar { text, .. }) => vec![lower(text)],
        Some(Node::Seq { items, .. }) => items.iter().filter_map(|i| i.text()).map(lower).collect(),
        Some(Node::Map { entries, .. }) => entries.iter().map(|e| lower(&e.key)).collect(),
        None => Vec::new(),
    }
}

/// Labels a runs-on value names, lowercased. `strict` (PR jobs) refuses expressions; release jobs
/// may keep a matrix expression as one label among others.
fn labels_of(node: &Node, ctx: &str, strict: bool, d: &mut Vec<String>) -> Vec<String> {
    if node.props() {
        d.push(format!(
            "{ctx} runs-on carries an anchor, alias or tag (refused)"
        ));
        return Vec::new();
    }
    let items: Vec<&Node> = match node {
        Node::Scalar { .. } => vec![node],
        Node::Seq { items, .. } => items.iter().collect(),
        Node::Map { .. } => {
            d.push(format!("{ctx} runs-on is a mapping (cannot be checked)"));
            return Vec::new();
        }
    };
    let mut out = Vec::new();
    for item in items {
        let Some(text) = scalar_item(item, ctx, d) else {
            continue;
        };
        if is_null(text) {
            d.push(format!("{ctx} runs-on is null (refused)"));
            continue;
        }
        if let Some(label) = one_label(text, ctx, strict, d) {
            out.push(label);
        }
    }
    out
}

/// YAML null in any spelling (`~`, `null`, `Null`, `NULL`) or an empty value. Refused as a label.
fn is_null(text: &str) -> bool {
    text.is_empty() || text == "~" || text.eq_ignore_ascii_case("null")
}

/// One runs-on scalar is ONE label, matched whole, as GitHub matches it. It is never split on
/// whitespace or commas. Release jobs keep the whole text (an exact `clean-room` is the only match
/// they need). PR jobs refuse a scalar that is not a single plain label. Expressions are unknown.
fn one_label(text: &str, ctx: &str, strict: bool, d: &mut Vec<String>) -> Option<String> {
    if text.contains("${{") {
        if strict {
            d.push(format!(
                "{ctx} runs-on is an expression (cannot be checked)"
            ));
        }
        return None;
    }
    let plain = !text.is_empty()
        && !text
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, ',' | '[' | ']' | '{' | '}'));
    if strict && !plain {
        d.push(format!(
            "{ctx} runs-on is not a single plain label (refused): {text:?}"
        ));
    }
    Some(lower(text))
}

/// A scalar item of a runs-on list; anything else cannot be checked.
fn scalar_item<'a>(item: &'a Node, ctx: &str, d: &mut Vec<String>) -> Option<&'a str> {
    if item.props() {
        d.push(format!(
            "{ctx} runs-on carries an anchor, alias or tag on a label (refused)"
        ));
        return None;
    }
    let text = item.text();
    if text.is_none() {
        d.push(format!(
            "{ctx} runs-on has a non-scalar label (cannot be checked)"
        ));
    }
    text
}

fn check_sovereign(file: &str, key: &str, job: &Node, d: &mut Vec<String>) {
    let no_tier2 = format!("pull_request sovereign-ci call without runs_on tier2: {file} {key}");
    let Some(with @ Node::Map { .. }) = job.get("with") else {
        d.push(no_tier2);
        return;
    };
    if with.props() {
        d.push(format!("pull_request sovereign-ci with carries an anchor, alias or tag (refused): {file} {key}"));
        return;
    }
    let Some(ro) = with.get("runs_on") else {
        d.push(no_tier2);
        return;
    };
    if let Node::Map { entries, .. } = with {
        if let Some(e) = entries.iter().find(|e| e.value.props()) {
            d.push(format!(
                "pull_request sovereign-ci with item carries an anchor, alias or tag (refused): {file} {key} {}",
                e.key
            ));
            return;
        }
    }
    if ro.props() {
        d.push(format!("pull_request sovereign-ci runs_on carries an anchor, alias or tag (refused): {file} {key}"));
        return;
    }
    let Some(text) = ro.text() else {
        d.push(format!(
            "pull_request sovereign-ci runs_on is not a string: {file} {key}"
        ));
        return;
    };
    // An expression is evaluated by GitHub before sovereign-ci sees it, so its value is unknown.
    if text.contains("${{") {
        d.push(format!(
            "pull_request sovereign-ci runs_on is an expression (cannot be checked): {file} {key}"
        ));
        return;
    }
    let labels: Vec<String> = match serde_json::from_str::<Vec<String>>(text) {
        Ok(v) => v.iter().map(|s| lower(s)).collect(),
        Err(_) => {
            d.push(format!(
                "pull_request sovereign-ci runs_on is not a JSON list: {file} {key}"
            ));
            return;
        }
    };
    if labels.iter().any(|l| l == CLEAN_ROOM) {
        d.push(format!(
            "pull_request sovereign-ci call on clean-room: {file} {key}"
        ));
    } else if !labels.iter().any(|l| l == "tier2") {
        d.push(no_tier2);
    }
}

/// The one sovereign-ci workflow, by exact path without `@ref`, lowercased.
const SOVEREIGN_PATH: &str = "paiml/.github/.github/workflows/sovereign-ci.yml";

/// Remote reusable workflows a pull_request job may call, by path without `@ref`, lowercased.
/// Sovereign-ci has its own rule (runs_on tier2). Anything else remote fails closed; add a real
/// one here with a test.
const REMOTE_REUSABLE_ALLOWLIST: &[&str] = &[
    "paiml/.github/.github/workflows/pr-gate.yml",
    "paiml/.github/.github/workflows/runner-smells.yml",
];

/// Finds the local reusable workflow a `./.github/workflows/<name>` reference names. The path
/// matches exactly (no case folding); the `.yml`/`.yaml` extension may be left out.
fn local_callee<'a>(uses: &str, all: &'a [(String, Node)]) -> Option<&'a (String, Node)> {
    let name = uses.strip_prefix("./.github/workflows/")?;
    let candidates = [
        name.to_string(),
        format!("{name}.yml"),
        format!("{name}.yaml"),
    ];
    all.iter().find(|(f, _)| candidates.contains(f))
}

/// Checks a pull_request job. A local reusable workflow is followed, and every job it defines is
/// checked as a pull_request job (the callee's own `on:` does not matter). `visited` stops cycles.
/// A pull_request job that calls a reusable workflow (`uses:`): local, sovereign-ci, or a
/// listed remote. Anything else FAILS closed.
fn check_uses_job(
    file: &str,
    key: &str,
    job: &Node,
    uses: &Node,
    all: &[(String, Node)],
    visited: &mut Vec<String>,
    d: &mut Vec<String>,
) {
    let Some(u) = uses.text() else {
        d.push(format!(
            "pull_request job {file} {key} uses is not a plain string (cannot be checked)"
        ));
        return;
    };
    if uses.props() {
        d.push(format!(
            "pull_request job {file} {key} uses carries an anchor, alias or tag (refused)"
        ));
        return;
    }
    if u.contains("${{") {
        d.push(format!(
            "pull_request job {file} {key} uses carries an expression (cannot be checked)"
        ));
        return;
    }
    if lower(u).starts_with("./") {
        check_local_callee(file, key, u, all, visited, d);
        return;
    }
    // Remote: compare the path without `@ref`, exactly. A substring of the whole string never
    // decides a remote call.
    let path = lower(u.split('@').next().unwrap_or_default());
    if path == SOVEREIGN_PATH {
        check_sovereign(file, key, job, d);
    } else if !REMOTE_REUSABLE_ALLOWLIST.contains(&path.as_str()) {
        d.push(format!(
            "pull_request job {file} {key} calls an unlisted remote reusable workflow: {path}"
        ));
    }
}

/// Follows a local reusable workflow and checks each of its jobs as a pull_request job.
fn check_local_callee(
    file: &str,
    key: &str,
    u: &str,
    all: &[(String, Node)],
    visited: &mut Vec<String>,
    d: &mut Vec<String>,
) {
    let Some((cfile, croot)) = local_callee(u, all) else {
        d.push(format!(
            "pull_request job {file} {key} calls a local reusable workflow that is missing: {u}"
        ));
        return;
    };
    if visited.iter().any(|v| v == cfile) {
        return;
    }
    visited.push(cfile.clone());
    let Some(Node::Map { entries, .. }) = croot.get("jobs") else {
        return;
    };
    for e in entries {
        if let Node::Map { .. } = &e.value {
            check_pr_job(cfile, &e.key, &e.value, all, visited, d);
        } else {
            d.push(format!("{cfile} {}: job is not a mapping", e.key));
        }
    }
}

fn check_pr_job(
    file: &str,
    key: &str,
    job: &Node,
    all: &[(String, Node)],
    visited: &mut Vec<String>,
    d: &mut Vec<String>,
) {
    if let Some(uses) = job.get("uses") {
        check_uses_job(file, key, job, uses, all, visited, d);
        return;
    }
    let Some(ro) = job.get("runs-on") else {
        d.push(format!("pull_request job runs-on missing: {file} {key}"));
        return;
    };
    let ctx = format!("pull_request job {file} {key}");
    let labels = labels_of(ro, &ctx, true, d);
    if labels.is_empty() {
        d.push(format!(
            "pull_request job {file} {key} runs-on collects no labels"
        ));
        return;
    }
    if labels.iter().any(|l| l == CLEAN_ROOM) {
        d.push(format!("pull_request job on clean-room: {file} {key}"));
    } else if labels.iter().all(|l| GENERIC_LABELS.contains(&l.as_str())) {
        d.push(format!(
            "pull_request job on generic labels only (self-hosted|x64|arm64|linux): {file} {key}"
        ));
    }
}

/// The matrix key that a `${{ fromJSON(matrix.KEY) }}` runs-on reads, if the value is that form.
fn matrix_runs_on_key(text: &str) -> Option<&str> {
    let inner = text.trim().strip_prefix("${{")?.strip_suffix("}}")?.trim();
    let key = inner
        .strip_prefix("fromJSON(matrix.")?
        .strip_suffix(')')?
        .trim();
    let plain = !key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    plain.then_some(key)
}

/// A JSON array of strings such as `["self-hosted","clean-room","X64"]`, lowercased, one per entry.
/// Anything else (an object, a bare string, single quotes, invalid JSON) yields no labels, so the
/// caller counts it as lacking clean-room.
fn json_labels(text: &str) -> Vec<String> {
    serde_json::from_str::<Vec<String>>(text.trim())
        .unwrap_or_default()
        .iter()
        .map(|s| lower(s))
        .collect()
}

/// A release job whose runs-on is a matrix expression keeps clean-room only when its `matrix`
/// holds nothing but `include`, and that list has at least one entry and every entry supplies
/// the key and names clean-room. Any other matrix key adds jobs the include list does not name.
/// Without this, a real matrix build reads as "lost clean-room".
fn matrix_keeps_clean_room(job: &Node, runs_on: &Node) -> bool {
    let Some(key) = runs_on.text().and_then(matrix_runs_on_key) else {
        return false;
    };
    let Some(Node::Map { entries, .. }) = job.get("strategy").and_then(|s| s.get("matrix")) else {
        return false;
    };
    if entries.iter().any(|e| e.key != "include") {
        return false;
    }
    let Some(Node::Seq { items, .. }) = job
        .get("strategy")
        .and_then(|s| s.get("matrix"))
        .and_then(|m| m.get("include"))
    else {
        return false;
    };
    !items.is_empty()
        && items.iter().all(|item| {
            item.get(key)
                .and_then(Node::text)
                .is_some_and(|t| json_labels(t).iter().any(|l| l == CLEAN_ROOM))
        })
}

/// A release job must keep clean-room in its runs-on, literally or through its matrix.
fn check_release_job(file: &str, key: &str, job: &Node, d: &mut Vec<String>) {
    let ctx = format!("release job {file} {key}");
    let kept = match job.get("runs-on") {
        None => false,
        Some(ro) => {
            labels_of(ro, &ctx, false, d)
                .iter()
                .any(|l| l == CLEAN_ROOM)
                || matrix_keeps_clean_room(job, ro)
        }
    };
    if !kept {
        d.push(format!("release job lost clean-room: {file} {key}"));
    }
}

fn check_workflow(file: &str, root: &Node, all: &[(String, Node)], d: &mut Vec<String>) {
    let Node::Map { .. } = root else {
        d.push(format!("{file}: top level is not a mapping"));
        return;
    };
    let pr = triggers(root.get("on"))
        .iter()
        .any(|t| t == "pull_request" || t == "pull_request_target");
    // No `jobs:` means no jobs: the release-job presence check below still runs.
    let entries: &[Entry] = match root.get("jobs") {
        None => &[],
        Some(Node::Map { entries, .. }) => entries,
        Some(_) => {
            d.push(format!("{file}: jobs is not a mapping"));
            &[]
        }
    };
    for e in entries {
        let job = &e.value;
        let Node::Map { .. } = job else {
            d.push(format!("{file} {}: job is not a mapping", e.key));
            continue;
        };
        if pr {
            check_pr_job(file, &e.key, job, all, &mut Vec::new(), d);
        }
        if RELEASE_JOBS.iter().any(|(f, j)| *f == file && *j == e.key) {
            check_release_job(file, &e.key, job, d);
        }
    }
    for (f, j) in RELEASE_JOBS {
        if *f == file && !entries.iter().any(|e| e.key == *j) {
            d.push(format!("release job missing: {file} {j}"));
        }
    }
}

/// Checks a set of workflow files given as (file name, YAML text). Returns one line per defect;
/// an empty result is a PASS.
pub fn check_files(files: &[(&str, &str)]) -> Vec<String> {
    let mut d = Vec::new();
    // Two names that differ only by case are refused: a case-folded lookup could not tell them apart.
    for (i, (a, _)) in files.iter().enumerate() {
        for (b, _) in &files[..i] {
            if a != b && lower(a) == lower(b) {
                d.push(format!(
                    "case-colliding workflow files (refused): {b} and {a}"
                ));
            }
        }
    }
    let mut parsed: Vec<(String, Node)> = Vec::new();
    for (file, text) in files {
        if let Some(root) = parse(file, text, &mut d) {
            parsed.push((file.to_string(), root));
        }
    }
    for (file, root) in &parsed {
        check_workflow(file, root, &parsed, &mut d);
    }
    // Release files are checked against what was parsed and checked, not what was supplied.
    for f in RELEASE_FILES {
        if !parsed.iter().any(|(n, _)| n == f) {
            d.push(format!("release workflow missing or unparsed: {f}"));
        }
    }
    d
}

/// Paths from a directory listing. An entry that cannot be read is a defect, never skipped.
fn collect_paths<I>(entries: I, dir: &Path, d: &mut Vec<String>) -> Vec<PathBuf>
where
    I: Iterator<Item = std::io::Result<PathBuf>>,
{
    let mut out = Vec::new();
    for entry in entries {
        match entry {
            Ok(p) => out.push(p),
            Err(e) => d.push(format!("cannot read an entry of {}: {e}", dir.display())),
        }
    }
    out
}

/// Checks every *.yml and *.yaml file in `dir`.
pub fn check_dir(dir: &Path) -> Vec<String> {
    let mut d = Vec::new();
    let mut entries: Vec<PathBuf> = match std::fs::read_dir(dir) {
        Ok(rd) => collect_paths(rd.map(|e| e.map(|e| e.path())), dir, &mut d),
        Err(e) => return vec![format!("cannot read {}: {e}", dir.display())],
    };
    entries.sort();
    let mut owned: Vec<(String, String)> = Vec::new();
    for p in entries {
        let is_yaml = matches!(p.extension().and_then(|x| x.to_str()), Some("yml" | "yaml"));
        if !is_yaml {
            continue;
        }
        let name = p
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string();
        match std::fs::read_to_string(&p) {
            Ok(t) => owned.push((name, t)),
            Err(e) => d.push(format!("cannot read {name}: {e}")),
        }
    }
    let refs: Vec<(&str, &str)> = owned
        .iter()
        .map(|(n, t)| (n.as_str(), t.as_str()))
        .collect();
    d.extend(check_files(&refs));
    d
}

// -------------------------------------------------------------------------------------------
// Fixtures
// -------------------------------------------------------------------------------------------

const GOOD_PR: &str = r#"on:
  pull_request:
jobs:
  test:
    runs-on: [self-hosted, tier2]
    steps:
      - run: echo ok
  ci:
    uses: paiml/.github/.github/workflows/sovereign-ci.yml@581d492c7f92481c02963129eea8946df5c0f392
    with:
      repo: fixture
      runs_on: '["self-hosted","tier2"]'
"#;

const GOOD_RELEASE: &str = r#"on:
  push:
    tags: ['v*']
jobs:
  release:
    runs-on: [self-hosted, clean-room, X64]
    steps:
      - run: publish-tag "$TAG"
"#;

const GOOD_BINARY: &str = r#"on:
  workflow_call:
jobs:
  build:
    runs-on: [self-hosted, clean-room, "${{ matrix.arch }}"]
    steps:
      - run: upload-assets "$TAG"
  summary:
    runs-on: [self-hosted, clean-room, X64]
    steps:
      - run: echo done
"#;

const SOV: &str =
    "paiml/.github/.github/workflows/sovereign-ci.yml@581d492c7f92481c02963129eea8946df5c0f392";

/// A pull_request job body that runs on clean-room (the defect every PR-side fixture plants).
const CLEAN_JOB: &str = "jobs:\n  test:\n    runs-on: [self-hosted, clean-room, X64]\n    steps:\n      - run: echo ok\n";

type Files = Vec<(String, String)>;

fn good() -> Files {
    vec![
        ("pr.yml".into(), GOOD_PR.into()),
        ("release.yml".into(), GOOD_RELEASE.into()),
        ("binary-release.yml".into(), GOOD_BINARY.into()),
    ]
}

/// Replaces (or adds) one file.
fn put(mut f: Files, name: &str, text: &str) -> Files {
    f.retain(|e| e.0 != name);
    f.push((name.to_string(), text.to_string()));
    f
}

/// Removes one file.
fn drop_file(mut f: Files, name: &str) -> Files {
    f.retain(|e| e.0 != name);
    f
}

/// Replaces the first occurrence of `from` in one file; the edit must apply, or the fixture is void.
fn sub(mut f: Files, name: &str, from: &str, to: &str) -> Files {
    let entry = f
        .iter_mut()
        .find(|e| e.0 == name)
        .expect("fixture file present");
    assert!(
        entry.1.contains(from),
        "fixture edit did not apply: {from:?}"
    );
    entry.1 = entry.1.replacen(from, to, 1);
    f
}

fn run(f: &Files) -> Vec<String> {
    let refs: Vec<(&str, &str)> = f.iter().map(|(n, t)| (n.as_str(), t.as_str())).collect();
    check_files(&refs)
}

fn assert_pass(f: &Files) {
    let d = run(f);
    assert!(d.is_empty(), "want PASS, got defects: {d:?}");
}

fn assert_fail(f: &Files) {
    let d = run(f);
    assert!(!d.is_empty(), "want FAIL, got PASS");
}

fn assert_msg(f: &Files, needle: &str) {
    let d = run(f);
    assert!(
        d.iter().any(|x| x.contains(needle)),
        "want a defect naming {needle:?}, got {d:?}"
    );
}

// --- the fixtures ported from scripts/ci/runner-labels-test.sh ---------------------------------

#[test]
fn good_fixture_passes() {
    assert_pass(&good());
}

#[test]
fn pr_job_on_clean_room_fails() {
    assert_fail(&sub(
        good(),
        "pr.yml",
        "runs-on: [self-hosted, tier2]",
        "runs-on: [self-hosted, clean-room, X64]",
    ));
}

#[test]
fn pr_sovereign_ci_without_runs_on_fails() {
    assert_fail(&sub(
        good(),
        "pr.yml",
        "      runs_on: '[\"self-hosted\",\"tier2\"]'\n",
        "",
    ));
}

#[test]
fn pr_sovereign_ci_on_clean_room_fails() {
    assert_fail(&sub(
        good(),
        "pr.yml",
        "'[\"self-hosted\",\"tier2\"]'",
        "'[\"self-hosted\",\"clean-room\"]'",
    ));
}

#[test]
fn release_job_lost_clean_room_fails() {
    assert_fail(&sub(
        good(),
        "release.yml",
        "runs-on: [self-hosted, clean-room, X64]",
        "runs-on: [self-hosted, tier2]",
    ));
}

/// The real `binary-release.yml` build job: runs-on is a matrix expression, and each matrix
/// include entry carries its own label list. `SECOND` stands for the second entry's labels.
const MATRIX_BINARY: &str = r#"on:
  workflow_call:
jobs:
  build:
    strategy:
      matrix:
        include:
          - target: x86_64-unknown-linux-musl
            runs_on: '["self-hosted","clean-room","X64","release"]'
          - target: aarch64-unknown-linux-gnu
            runs_on: 'SECOND'
    runs-on: ${{ fromJSON(matrix.runs_on) }}
    steps:
      - run: upload-assets "$TAG"
  summary:
    runs-on: [self-hosted, clean-room, X64]
    steps:
      - run: echo done
"#;

fn matrix_binary(second: &str) -> String {
    MATRIX_BINARY.replace("SECOND", second)
}

#[test]
fn release_matrix_keeping_clean_room_in_every_entry_passes() {
    // The real build job runs on clean-room through a matrix expression. Red until the guard
    // reads the matrix entries instead of reading the expression as a label.
    let f = put(
        good(),
        "binary-release.yml",
        &matrix_binary(r#"["self-hosted","clean-room","ARM64"]"#),
    );
    assert_pass(&f);
}

#[test]
fn release_matrix_entry_without_clean_room_fails() {
    // The guard must still bite: one include entry that drops clean-room is a lost clean-room.
    let f = put(
        good(),
        "binary-release.yml",
        &matrix_binary(r#"["self-hosted","tier2","ARM64"]"#),
    );
    assert_msg(&f, "release job lost clean-room: binary-release.yml build");
}

#[test]
fn release_matrix_expression_without_include_fails() {
    // A matrix expression with no include entries names no label at all: refused.
    let f = put(
        good(),
        "binary-release.yml",
        "on:\n  workflow_call:\njobs:\n  build:\n    strategy:\n      matrix:\n        arch: [x64]\n    runs-on: ${{ fromJSON(matrix.runs_on) }}\n    steps:\n      - run: echo\n  summary:\n    runs-on: [self-hosted, clean-room, X64]\n    steps:\n      - run: echo done\n",
    );
    assert_msg(&f, "release job lost clean-room: binary-release.yml build");
}

/// Matrix build whose include list is the only label source: `include` entries are the only
/// rows that carry a runs-on, so a sibling axis may add rows the guard never reads. `RUNS_ON`
/// stands for the single include entry's runs-on value (a YAML single-quoted scalar).
const MATRIX_ONE_INCLUDE: &str = r#"on:
  workflow_call:
jobs:
  build:
    strategy:
      matrix:
        include:
          - target: x86_64-unknown-linux-musl
            runs_on: 'RUNS_ON'
    runs-on: ${{ fromJSON(matrix.runs_on) }}
    steps:
      - run: upload-assets "$TAG"
  summary:
    runs-on: [self-hosted, clean-room, X64]
    steps:
      - run: echo done
"#;

#[test]
fn release_matrix_sibling_axis_next_to_include_fails() {
    // A top-level `runs_on` axis adds jobs the include list does not name: the build can run on
    // tier2 even though the one include entry names clean-room.
    let text = r#"on:
  workflow_call:
jobs:
  build:
    strategy:
      matrix:
        runs_on:
          - '["self-hosted","tier2","X64"]'
        include:
          - target: x86_64-unknown-linux-musl
            runs_on: '["self-hosted","clean-room","X64","release"]'
    runs-on: ${{ fromJSON(matrix.runs_on) }}
    steps:
      - run: upload-assets "$TAG"
  summary:
    runs-on: [self-hosted, clean-room, X64]
    steps:
      - run: echo done
"#;
    assert_msg(
        &put(good(), "binary-release.yml", text),
        "release job lost clean-room: binary-release.yml build",
    );
}

#[test]
fn release_matrix_object_runs_on_with_clean_room_text_fails() {
    // A runner-group object is not a label list: the words inside it are not labels.
    let text =
        MATRIX_ONE_INCLUDE.replace("RUNS_ON", r#"{"group":"a,clean-room,b","labels":"tier2"}"#);
    assert_msg(
        &put(good(), "binary-release.yml", &text),
        "release job lost clean-room: binary-release.yml build",
    );
}

#[test]
fn release_matrix_label_with_embedded_comma_fails() {
    // A comma inside a JSON string is part of the label, not a separator: "tier2,clean-room" is not clean-room.
    let text = MATRIX_ONE_INCLUDE.replace("RUNS_ON", r#"["self-hosted","tier2,clean-room"]"#);
    assert_msg(
        &put(good(), "binary-release.yml", &text),
        "release job lost clean-room: binary-release.yml build",
    );
}

#[test]
fn release_matrix_single_quoted_label_fails() {
    // The JSON string is "'clean-room'" (single quotes are not JSON string delimiters): not clean-room.
    let text = MATRIX_ONE_INCLUDE.replace("RUNS_ON", r#"["self-hosted",''clean-room'']"#);
    assert_msg(
        &put(good(), "binary-release.yml", &text),
        "release job lost clean-room: binary-release.yml build",
    );
}

#[test]
fn yaml_extension_pr_on_clean_room_fails() {
    let pr = format!("on:\n  pull_request:\n{CLEAN_JOB}");
    assert_fail(&put(drop_file(good(), "pr.yml"), "pr.yaml", &pr));
}

#[test]
fn pull_request_in_any_on_form_with_clean_room_fails() {
    let forms = [
        "on: pull_request\n",
        "on: [push, pull_request]\n",
        "on:\n  - push\n  - pull_request\n",
        "on:\n- push\n- pull_request\n",
        "on: pull_request_target\n",
        "on: [push, pull_request_target]\n",
        "on:\n  - pull_request_target\n",
    ];
    for on in forms {
        assert_fail(&put(good(), "pr.yml", &format!("{on}{CLEAN_JOB}")));
    }
}

#[test]
fn bare_self_hosted_fails() {
    assert_fail(&sub(
        good(),
        "pr.yml",
        "runs-on: [self-hosted, tier2]",
        "runs-on: self-hosted",
    ));
}

#[test]
fn self_hosted_x64_only_fails() {
    assert_fail(&sub(
        good(),
        "pr.yml",
        "runs-on: [self-hosted, tier2]",
        "runs-on: [self-hosted, X64]",
    ));
}

#[test]
fn block_runs_on_clean_room_fails() {
    assert_fail(&sub(
        good(),
        "pr.yml",
        "    runs-on: [self-hosted, tier2]",
        "    runs-on:\n      - self-hosted\n      - clean-room",
    ));
}

#[test]
fn commented_runs_on_does_not_satisfy_caller_fails() {
    let pr = GOOD_PR.replace(
        "      runs_on: '[\"self-hosted\",\"tier2\"]'\n",
        "      # runs_on: '[\"self-hosted\",\"tier2\"]'\n",
    );
    assert_fail(&put(good(), "pr.yml", &pr));
}

#[test]
fn commented_clean_room_does_not_keep_release_fails() {
    let rel = GOOD_RELEASE.replace(
        "    runs-on: [self-hosted, clean-room, X64]\n",
        "    runs-on: [self-hosted, tier2]\n    # runs-on: [self-hosted, clean-room, X64]\n",
    );
    assert_fail(&put(good(), "release.yml", &rel));
}

#[test]
fn commented_clean_room_on_pr_passes() {
    let pr = GOOD_PR.replace(
        "    runs-on: [self-hosted, tier2]\n",
        "    runs-on: [self-hosted, tier2]\n    # runs-on: [self-hosted, clean-room, X64]\n",
    );
    assert_pass(&put(good(), "pr.yml", &pr));
}

#[test]
fn repeated_key_in_with_is_refused_naming_both_lines() {
    let pr = format!("{GOOD_PR}      runs_on: '[\"self-hosted\",\"tier2\"]'\n");
    assert_msg(&put(good(), "pr.yml", &pr), "pr.yml lines 12 and 13");
}

#[test]
fn quoted_on_key_still_sets_pull_request() {
    for key in ["\"on\":", "'on':"] {
        let pr = format!("{key}\n  pull_request:\n{CLEAN_JOB}");
        assert_fail(&put(good(), "pr.yml", &pr));
    }
}

#[test]
fn job_indented_four_spaces_is_named_and_checked() {
    let pr = "on:\n  pull_request:\njobs:\n    build:\n        runs-on: [self-hosted, clean-room, X64]\n        steps:\n            - run: echo ok\n";
    assert_msg(
        &put(good(), "pr.yml", pr),
        "pull_request job on clean-room: pr.yml build",
    );
}

#[test]
fn job_indented_four_spaces_on_tier2_passes() {
    let pr = "on:\n  pull_request:\njobs:\n    build:\n        runs-on: [self-hosted, tier2]\n        steps:\n            - run: echo ok\n";
    assert_pass(&put(good(), "pr.yml", pr));
}

#[test]
fn pr_job_expression_runs_on_fails() {
    let pr = "on:\n  pull_request:\njobs:\n  test:\n    runs-on: ${{ inputs.runner }}\n    steps:\n      - run: echo ok\n";
    assert_fail(&put(good(), "pr.yml", pr));
}

#[test]
fn block_list_at_key_indent_with_clean_room_fails() {
    let pr = "on:\n  pull_request:\njobs:\n  test:\n    runs-on:\n    - self-hosted\n    - clean-room\n    steps:\n      - run: echo ok\n";
    assert_msg(
        &put(good(), "pr.yml", pr),
        "pull_request job on clean-room: pr.yml test",
    );
}

#[test]
fn block_list_at_key_indent_with_tier2_passes() {
    let pr = "on:\n  pull_request:\njobs:\n  test:\n    runs-on:\n    - self-hosted\n    - tier2\n    steps:\n      - run: echo ok\n";
    assert_pass(&put(good(), "pr.yml", pr));
}

#[test]
fn runs_on_block_without_labels_fails() {
    let pr =
        "on:\n  pull_request:\njobs:\n  test:\n    runs-on:\n    steps:\n      - run: echo ok\n";
    assert_msg(&put(good(), "pr.yml", pr), "runs-on collects no labels");
}

#[test]
fn pull_request_target_on_clean_room_fails() {
    let pr = "on:\n  pull_request_target:\njobs:\n  test:\n    runs-on: [self-hosted, clean-room, X64]\n    steps:\n      - run: echo ok\n";
    assert_fail(&put(good(), "pr.yml", pr));
}

#[test]
fn clean_room_label_is_case_insensitive() {
    assert_fail(&sub(
        good(),
        "pr.yml",
        "runs-on: [self-hosted, tier2]",
        "runs-on: [self-hosted, Clean-Room, X64]",
    ));
}

#[test]
fn sovereign_caller_with_tier2_in_mixed_case_passes() {
    let pr = format!("on:\n  pull_request:\njobs:\n  ci:\n    uses: {SOV}\n    with:\n      runs_on: '[\"self-hosted\",\"TIER2\"]'\n");
    assert_pass(&put(good(), "pr.yml", &pr));
}

#[test]
fn sovereign_caller_with_clean_room_in_json_fails() {
    let pr = format!("on:\n  pull_request:\njobs:\n  ci:\n    uses: {SOV}\n    with:\n      runs_on: '[\"self-hosted\",\"tier2\",\"CLEAN-ROOM\"]'\n");
    assert_fail(&put(good(), "pr.yml", &pr));
}

#[test]
fn generic_labels_only_in_different_case_fails() {
    assert_fail(&sub(
        good(),
        "pr.yml",
        "runs-on: [self-hosted, tier2]",
        "runs-on: [Self-Hosted, X64]",
    ));
}

#[test]
fn runs_on_folded_block_scalar_fails() {
    let pr = "on:\n  pull_request:\njobs:\n  test:\n    runs-on: >-\n      self-hosted clean-room\n    steps:\n      - run: echo ok\n";
    assert_fail(&put(good(), "pr.yml", pr));
}

#[test]
fn runs_on_multiline_flow_fails() {
    let pr = "on:\n  pull_request:\njobs:\n  test:\n    runs-on: [self-hosted, tier2,\n      clean-room]\n    steps:\n      - run: echo ok\n";
    assert_fail(&put(good(), "pr.yml", pr));
}

#[test]
fn runs_on_flow_map_group_fails() {
    let pr = "on:\n  pull_request:\njobs:\n  test:\n    runs-on: {group: clean-room}\n    steps:\n      - run: echo ok\n";
    assert_fail(&put(good(), "pr.yml", pr));
}

#[test]
fn runs_on_flow_map_labels_fails() {
    let pr = "on:\n  pull_request:\njobs:\n  test:\n    runs-on: {labels: clean-room}\n    steps:\n      - run: echo ok\n";
    assert_fail(&put(good(), "pr.yml", pr));
}

#[test]
fn runs_on_alias_fails() {
    let pr = "defaults: &pool [self-hosted, clean-room]\non:\n  pull_request:\njobs:\n  test:\n    runs-on: *pool\n    steps:\n      - run: echo ok\n";
    assert_fail(&put(good(), "pr.yml", pr));
}

#[test]
fn runs_on_tag_fails() {
    let pr = "on:\n  pull_request:\njobs:\n  test:\n    runs-on: !!seq [self-hosted, tier2]\n    steps:\n      - run: echo ok\n";
    assert_fail(&put(good(), "pr.yml", pr));
}

#[test]
fn runs_on_anchor_fails() {
    let pr = "on:\n  pull_request:\njobs:\n  test:\n    runs-on: &pool [self-hosted, tier2]\n    steps:\n      - run: echo ok\n";
    assert_fail(&put(good(), "pr.yml", pr));
}

#[test]
fn quoted_runs_on_key_with_clean_room_fails() {
    let pr = "on:\n  pull_request:\njobs:\n  test:\n    \"runs-on\": [self-hosted, clean-room, X64]\n    steps:\n      - run: echo ok\n";
    assert_fail(&put(good(), "pr.yml", pr));
}

#[test]
fn quoted_job_key_fails() {
    for key in ["\"test\":", "'test':"] {
        let pr = format!("on:\n  pull_request:\njobs:\n  {key}\n    runs-on: [clean-room, tier2]\n    steps:\n      - run: echo ok\n");
        assert_fail(&put(good(), "pr.yml", &pr));
    }
}

#[test]
fn job_key_with_missing_job_name_fails() {
    let pr = "on:\n  pull_request:\njobs:\n    runs-on: [clean-room, tier2]\n    steps:\n      - run: echo ok\n";
    assert_fail(&put(good(), "pr.yml", pr));
}

#[test]
fn quoted_jobs_key_with_clean_room_fails() {
    let pr = "on:\n  pull_request:\n\"jobs\":\n  test:\n    runs-on: [self-hosted, clean-room]\n    steps:\n      - run: echo ok\n";
    assert_fail(&put(good(), "pr.yml", pr));
}

#[test]
fn quoted_pull_request_key_with_clean_room_fails() {
    let pr = "on:\n  \"pull_request\":\njobs:\n  test:\n    runs-on: [self-hosted, clean-room]\n    steps:\n      - run: echo ok\n";
    assert_fail(&put(good(), "pr.yml", pr));
}

#[test]
fn quoted_pull_request_list_item_fails() {
    let pr = "on:\n  - push\n  - \"pull_request\"\njobs:\n  test:\n    runs-on: [self-hosted, clean-room]\n    steps:\n      - run: echo ok\n";
    assert_fail(&put(good(), "pr.yml", pr));
}

#[test]
fn multiline_flow_on_with_pull_request_fails() {
    let pr = format!("on: [\n  push,\n  pull_request,\n]\n{CLEAN_JOB}");
    assert_fail(&put(good(), "pr.yml", &pr));
}

// --- round 3 (lane 842-ce789d8c, agy): one test per finding -----------------------------------

#[test]
fn lane3_space_before_colon_on_runs_on_fails() {
    let pr = "on:\n  pull_request:\njobs:\n  test:\n    runs-on : [self-hosted, clean-room, X64]\n    steps:\n      - run: echo ok\n";
    assert_fail(&put(good(), "pr.yml", pr));
}

#[test]
fn lane3_tab_before_colon_on_quoted_runs_on_fails() {
    let pr = "on:\n  pull_request:\njobs:\n  test:\n    \"runs-on\"\t: [self-hosted, clean-room]\n    steps:\n      - run: echo ok\n";
    assert_fail(&put(good(), "pr.yml", pr));
}

#[test]
fn lane3_space_before_colon_on_uses_without_runs_on_fails() {
    let pr = format!(
        "on:\n  pull_request:\njobs:\n  ci:\n    uses : {SOV}\n    with:\n      repo: fixture\n"
    );
    assert_fail(&put(good(), "pr.yml", &pr));
}

#[test]
fn lane3_upper_case_uses_without_runs_on_fails() {
    let pr = format!(
        "on:\n  pull_request:\njobs:\n  ci:\n    uses: {}\n    with:\n      repo: fixture\n",
        SOV.replace("paiml/", "PAIML/")
    );
    assert_fail(&put(good(), "pr.yml", &pr));
}

#[test]
fn lane3_multiline_uses_without_runs_on_fails() {
    let pr = format!("on:\n  pull_request:\njobs:\n  ci:\n    uses:\n      {SOV}\n    with:\n      repo: fixture\n");
    assert_fail(&put(good(), "pr.yml", &pr));
}

#[test]
fn lane3_space_before_colon_on_with_and_runs_on_tier2_passes() {
    let pr = format!("on:\n  pull_request:\njobs:\n  ci:\n    uses: {SOV}\n    with :\n      runs_on : '[\"self-hosted\",\"tier2\"]'\n");
    assert_pass(&put(good(), "pr.yml", &pr));
}

#[test]
fn lane3_repeated_runs_on_with_spaces_before_colon_fails() {
    let pr = format!(
        "on:\n  pull_request:\njobs:\n  ci:\n    uses: {SOV}\n    with :\n      runs_on : '[\"self-hosted\",\"tier2\"]'\n      runs_on : '[\"self-hosted\",\"tier2\"]'\n"
    );
    assert_fail(&put(good(), "pr.yml", &pr));
}

#[test]
fn lane3_flow_jobs_with_clean_room_fails() {
    let pr = "on:\n  pull_request:\njobs: { test: { runs-on: [self-hosted, clean-room, X64], steps: [{ run: echo ok }] } }\n";
    assert_fail(&put(good(), "pr.yml", pr));
}

#[test]
fn lane3_jobs_alias_with_clean_room_fails() {
    let pr = "x: &j\n  test:\n    runs-on: [self-hosted, clean-room, X64]\n    steps:\n      - run: echo ok\non:\n  pull_request:\njobs: *j\n";
    assert_fail(&put(good(), "pr.yml", pr));
}

#[test]
fn lane3_on_alias_to_pull_request_fails() {
    let pr = "triggers: &t\n  pull_request:\non: *t\njobs:\n  test:\n    runs-on: [self-hosted, clean-room, X64]\n    steps:\n      - run: echo ok\n";
    assert_fail(&put(good(), "pr.yml", pr));
}

#[test]
fn lane3_flow_on_with_column_zero_key_fails() {
    let pr = "on: {\npull_request: {}\n}\njobs:\n  test:\n    runs-on: [self-hosted, clean-room, X64]\n    steps:\n      - run: echo ok\n";
    assert_fail(&put(good(), "pr.yml", pr));
}

#[test]
fn lane3_indented_top_level_mapping_fails() {
    let pr = "  on:\n    pull_request:\n  jobs:\n    test:\n      runs-on: [self-hosted, clean-room, X64]\n      steps:\n        - run: echo ok\n";
    assert_fail(&put(good(), "pr.yml", pr));
}

#[test]
fn lane3_merge_key_brings_clean_room_into_job_fails() {
    let pr = "base: &base\n  runs-on: [self-hosted, clean-room, X64]\non:\n  pull_request:\njobs:\n  test:\n    <<: *base\n    steps:\n      - run: echo ok\n";
    assert_fail(&put(good(), "pr.yml", pr));
}

// --- round 3: no false positives -----------------------------------------------------------

#[test]
fn lane3_look_alike_text_in_run_block_passes() {
    let pr = "on:\n  pull_request:\njobs:\n  test:\n    runs-on: [self-hosted, tier2]\n    steps:\n      - run: |\n          printf '%s\\n' '{\"event\": \"build\"}'\n          echo \"event\": \"build\"\n";
    assert_pass(&put(good(), "pr.yml", pr));
}

#[test]
fn lane3_tab_indented_lines_in_run_block_pass() {
    let pr = "on:\n  pull_request:\njobs:\n  test:\n    runs-on: [self-hosted, tier2]\n    steps:\n      - run: |\n          if true; then\n          \techo tab\n          fi\n";
    assert_pass(&put(good(), "pr.yml", pr));
}

#[test]
fn lane3_quoted_keys_in_env_and_with_pass() {
    let pr = format!(
        "on:\n  pull_request:\njobs:\n  test:\n    runs-on: [self-hosted, tier2]\n    env:\n      \"RUNNER_LABEL\": clean-room\n      'fetch-depth': 0\n    steps:\n      - run: echo ok\n  ci:\n    uses: {SOV}\n    with:\n      \"runs_on\": '[\"self-hosted\",\"tier2\"]'\n"
    );
    assert_pass(&put(good(), "pr.yml", &pr));
}

#[test]
fn lane3_runs_on_text_in_release_run_block_does_not_mask_real_runs_on() {
    // Real runs-on has no clean-room; the run block says it does. The job must still FAIL.
    let rel = "on:\n  push:\njobs:\n  release:\n    runs-on: [self-hosted, tier2]\n    steps:\n      - run: |\n          # runs-on: [self-hosted, clean-room, X64]\n          publish-tag \"$TAG\"\n";
    assert_fail(&put(good(), "release.yml", rel));
}

#[test]
fn lane3_runs_on_text_in_release_run_block_passes_when_real_runs_on_is_clean_room() {
    let rel = "on:\n  push:\njobs:\n  release:\n    runs-on: [self-hosted, clean-room, X64]\n    steps:\n      - run: |\n          runs-on: [self-hosted, tier2]\n          publish-tag \"$TAG\"\n";
    assert_pass(&put(good(), "release.yml", rel));
}

// --- reusable workflows called from a pull_request job ----------------------------------------

const PR_GATE_REMOTE: &str =
    "paiml/.github/.github/workflows/pr-gate.yml@fbee3788a0ed92d09974ac21ea9bc97d373af6f0";

const PR_LOCAL: &str =
    "on:\n  pull_request:\njobs:\n  b:\n    uses: ./.github/workflows/build.yml\n";

const BUILD_CLEAN: &str = "on:\n  workflow_call:\njobs:\n  t:\n    runs-on: [self-hosted, clean-room, X64]\n    steps:\n      - run: echo ok\n";

const BUILD_TIER2: &str = "on:\n  workflow_call:\njobs:\n  t:\n    runs-on: [self-hosted, tier2]\n    steps:\n      - run: echo ok\n";

#[test]
fn pr_job_calling_local_workflow_on_clean_room_fails() {
    let f = put(put(good(), "pr.yml", PR_LOCAL), "build.yml", BUILD_CLEAN);
    assert_msg(&f, "pull_request job on clean-room: build.yml t");
}

#[test]
fn pr_job_calling_local_workflow_on_tier2_passes() {
    let f = put(put(good(), "pr.yml", PR_LOCAL), "build.yml", BUILD_TIER2);
    assert_pass(&f);
}

#[test]
fn pr_job_calling_missing_local_workflow_fails() {
    assert_msg(
        &put(good(), "pr.yml", PR_LOCAL),
        "local reusable workflow that is missing",
    );
}

#[test]
fn pr_job_calling_unlisted_remote_workflow_fails() {
    let f = put(
        good(),
        "pr.yml",
        "on:\n  pull_request:\njobs:\n  b:\n    uses: other-org/tools/.github/workflows/x.yml@0123456789abcdef0123456789abcdef01234567\n",
    );
    assert_msg(&f, "unlisted remote reusable workflow: other-org/");
}

#[test]
fn pr_job_calling_listed_remote_workflow_passes() {
    let f = put(
        good(),
        "pr.yml",
        &format!("on:\n  pull_request:\njobs:\n  b:\n    uses: {PR_GATE_REMOTE}\n"),
    );
    assert_pass(&f);
}

#[test]
fn pr_job_local_workflow_is_followed_transitively_fails() {
    let mid = "on:\n  workflow_call:\njobs:\n  m:\n    uses: ./.github/workflows/leaf.yml\n";
    let f = put(
        put(put(good(), "pr.yml", PR_LOCAL), "build.yml", mid),
        "leaf.yml",
        BUILD_CLEAN,
    );
    assert_msg(&f, "pull_request job on clean-room: leaf.yml t");
}

#[test]
fn pr_job_local_workflow_cycle_terminates_and_passes() {
    let cycle = "on:\n  workflow_call:\njobs:\n  t:\n    uses: ./.github/workflows/pr.yml\n";
    let f = put(put(good(), "pr.yml", PR_LOCAL), "build.yml", cycle);
    assert_pass(&f);
}

#[test]
fn pr_job_local_workflow_extension_may_be_left_out_fails() {
    // The path matches exactly; only the `.yml`/`.yaml` extension may be left out.
    let f = put(
        put(
            good(),
            "pr.yml",
            "on:\n  pull_request:\njobs:\n  b:\n    uses: ./.github/workflows/build\n",
        ),
        "build.yml",
        BUILD_CLEAN,
    );
    assert_msg(&f, "pull_request job on clean-room: build.yml t");
}

#[test]
fn pr_job_local_workflow_path_is_matched_exactly_fails() {
    // Ruling (agy lane 594b772b): no case folding in the lookup. `Workflows/BUILD` names no file.
    let f = put(
        put(
            good(),
            "pr.yml",
            "on:\n  pull_request:\njobs:\n  b:\n    uses: ./.github/Workflows/BUILD\n",
        ),
        "build.yml",
        BUILD_CLEAN,
    );
    assert_msg(&f, "local reusable workflow that is missing");
}

#[test]
fn pr_job_local_workflow_name_differing_in_case_is_missing_fails() {
    let f = put(
        put(
            good(),
            "pr.yml",
            "on:\n  pull_request:\njobs:\n  b:\n    uses: ./.github/workflows/BUILD.yml\n",
        ),
        "build.yml",
        BUILD_CLEAN,
    );
    assert_msg(&f, "local reusable workflow that is missing");
}

// --- agy lane 594b772b (RED first): structure, not key names, decides the case rule -------------

#[test]
fn agy_job_named_env_with_runs_on_case_variant_fails() {
    // agy bypass 1: a job named `env` used to take the env-data exemption for its whole body.
    let pr = "on:\n  pull_request:\njobs:\n  env:\n    runs-on: [self-hosted, tier2]\n    Runs-On: [self-hosted, clean-room]\n    steps:\n      - run: echo ok\n";
    assert_msg(
        &put(good(), "pr.yml", pr),
        "non-canonical key case (refused)",
    );
}

#[test]
fn agy_env_anchor_merged_into_root_fails() {
    // agy bypass 2: an anchor under `env:` carried `On:`/`Jobs:` into the root through `<<`.
    let pr = "env:\n  x: &h\n    On:\n      pull_request:\n    Jobs:\n      test:\n        runs-on: [self-hosted, clean-room]\n        steps:\n          - run: echo ok\n<<: *h\n";
    assert_msg(&put(good(), "pr.yml", pr), "merge key (refused)");
}

#[test]
fn agy_case_colliding_workflow_files_fail() {
    // agy finding 2: Build.yml (tier2) shadowed build.yml (clean-room) in the local lookup.
    let pr = "on:\n  pull_request:\njobs:\n  b:\n    uses: ./.github/workflows/build.yml\n";
    let f = put(
        put(put(good(), "pr.yml", pr), "Build.yml", BUILD_TIER2),
        "build.yml",
        BUILD_CLEAN,
    );
    assert_msg(&f, "case-colliding workflow files (refused)");
}

// --- agy lane 594b772b false positives: user data is never case-checked (must PASS) -----------

#[test]
fn agy_secrets_named_id_and_name_passes() {
    let pr = "on:\n  pull_request:\njobs:\n  test:\n    runs-on: [self-hosted, tier2]\n    secrets:\n      ID: a\n      NAME: b\n    steps:\n      - run: echo ok\n";
    assert_pass(&put(good(), "pr.yml", pr));
}

#[test]
fn agy_job_id_push_passes() {
    let pr = "on:\n  pull_request:\njobs:\n  Push:\n    runs-on: [self-hosted, tier2]\n    steps:\n      - run: echo ok\n";
    assert_pass(&put(good(), "pr.yml", pr));
}

#[test]
fn agy_matrix_dimension_type_passes() {
    let pr = "on:\n  pull_request:\njobs:\n  test:\n    runs-on: [self-hosted, tier2]\n    strategy:\n      matrix:\n        Type: [a, b]\n    steps:\n      - run: echo ok\n";
    assert_pass(&put(good(), "pr.yml", pr));
}

#[test]
fn agy_action_input_name_passes() {
    let pr = "on:\n  pull_request:\njobs:\n  test:\n    runs-on: [self-hosted, tier2]\n    steps:\n      - uses: actions/checkout@v4\n        with:\n          Name: x\n";
    assert_pass(&put(good(), "pr.yml", pr));
}

#[test]
fn pr_job_uses_that_is_not_a_string_fails() {
    let f = put(
        good(),
        "pr.yml",
        "on:\n  pull_request:\njobs:\n  b:\n    uses: [ ./.github/workflows/build.yml ]\n",
    );
    assert_msg(&f, "uses is not a plain string");
}

#[test]
fn directory_entry_error_is_a_defect_not_skipped() {
    let mut d = Vec::new();
    let entries = vec![
        Ok(PathBuf::from("a.yml")),
        Err(std::io::Error::other("entry boom")),
        Ok(PathBuf::from("b.yml")),
    ];
    let out = collect_paths(entries.into_iter(), Path::new(".github/workflows"), &mut d);
    assert_eq!(out.len(), 2, "readable entries must still be listed");
    assert!(
        d.iter().any(|x| x.contains("entry boom")),
        "want a defect naming the entry error, got {d:?}"
    );
}

// --- lane 4 (agy, 38fd78d8): one test per example ---------------------------------------------

const SOV_TIER2_WITH: &str = "    with:\n      runs_on: '[\"self-hosted\",\"tier2\"]'\n";

#[test]
fn lane4_other_org_sovereign_ci_path_with_tier2_fails() {
    let pr = format!(
        "on:\n  pull_request:\njobs:\n  ci:\n    uses: other-org/repo/.github/workflows/sovereign-ci.yml@0123456789abcdef0123456789abcdef01234567\n{SOV_TIER2_WITH}"
    );
    assert_msg(
        &put(good(), "pr.yml", &pr),
        "unlisted remote reusable workflow: other-org/",
    );
}

#[test]
fn lane4_other_workflow_with_sovereign_ref_fails() {
    let pr = format!(
        "on:\n  pull_request:\njobs:\n  ci:\n    uses: other-org/tools/.github/workflows/other.yml@sovereign-ci.yml\n{SOV_TIER2_WITH}"
    );
    assert_msg(
        &put(good(), "pr.yml", &pr),
        "unlisted remote reusable workflow: other-org/",
    );
}

#[test]
fn lane4_sovereign_uses_with_expression_fails() {
    let pr = r#"on:
  pull_request:
jobs:
  ci:
    uses: "paiml/.github/.github/workflows/sovereign-ci.yml@${{ github.sha }}"
    with:
      runs_on: '["self-hosted","tier2"]'
"#;
    assert_msg(&put(good(), "pr.yml", pr), "uses carries an expression");
}

#[test]
fn lane4_sovereign_uses_with_anchor_fails() {
    let pr = r#"on:
  pull_request:
jobs:
  ci:
    uses: &u paiml/.github/.github/workflows/sovereign-ci.yml@581d492c7f92481c02963129eea8946df5c0f392
    with:
      runs_on: '["self-hosted","tier2"]'
"#;
    assert_msg(&put(good(), "pr.yml", pr), "uses carries an anchor");
}

#[test]
fn lane4_sovereign_runs_on_expression_fails() {
    let pr = r#"on:
  pull_request:
jobs:
  ci:
    uses: paiml/.github/.github/workflows/sovereign-ci.yml@581d492c7f92481c02963129eea8946df5c0f392
    with:
      runs_on: '["self-hosted","tier2","${{ inputs.pool }}"]'
"#;
    assert_msg(&put(good(), "pr.yml", pr), "runs_on is an expression");
}

#[test]
fn lane4_sovereign_runs_on_ternary_expression_fails() {
    let pr = r#"on:
  pull_request:
jobs:
  ci:
    uses: paiml/.github/.github/workflows/sovereign-ci.yml@581d492c7f92481c02963129eea8946df5c0f392
    with:
      runs_on: '["tier2","${{ github.event_name == ''pull_request'' && ''clean-room'' || ''x64'' }}"]'
"#;
    assert_msg(&put(good(), "pr.yml", pr), "runs_on is an expression");
}

#[test]
fn lane4_sovereign_with_anchored_item_fails() {
    let pr = r#"on:
  pull_request:
jobs:
  ci:
    uses: paiml/.github/.github/workflows/sovereign-ci.yml@581d492c7f92481c02963129eea8946df5c0f392
    with:
      repo: &r fixture
      runs_on: '["self-hosted","tier2"]'
"#;
    assert_msg(&put(good(), "pr.yml", pr), "with item carries an anchor");
}

#[test]
fn lane4_empty_release_file_fails() {
    assert_msg(
        &put(good(), "release.yml", ""),
        "release.yml: empty YAML document",
    );
}

#[test]
fn lane4_comment_only_release_file_fails() {
    assert_msg(
        &put(good(), "release.yml", "# release jobs were removed\n"),
        "release.yml: empty YAML document",
    );
}

#[test]
fn lane4_empty_binary_release_file_fails() {
    assert_msg(
        &put(good(), "binary-release.yml", "# nothing\n"),
        "binary-release.yml: empty YAML document",
    );
}

#[test]
fn lane4_release_without_jobs_fails() {
    assert_msg(
        &put(good(), "release.yml", "on:\n  push:\n    tags: ['v*']\n"),
        "release job missing: release.yml release",
    );
}

#[test]
fn lane4_binary_release_without_jobs_fails() {
    assert_msg(
        &put(good(), "binary-release.yml", "on:\n  workflow_call:\n"),
        "release job missing: binary-release.yml build",
    );
}

#[test]
fn lane4_empty_non_release_workflow_fails() {
    assert_msg(&put(good(), "pr.yml", ""), "pr.yml: empty YAML document");
}

#[test]
fn lane4_comment_only_non_release_workflow_fails() {
    assert_msg(
        &put(good(), "ci.yml", "# placeholder\n"),
        "ci.yml: empty YAML document",
    );
}

#[test]
fn lane4_runs_on_item_with_tag_fails() {
    let pr = "on:\n  pull_request:\njobs:\n  test:\n    runs-on: [self-hosted, !!str tier2]\n    steps:\n      - run: echo ok\n";
    assert_msg(
        &put(good(), "pr.yml", pr),
        "runs-on carries an anchor, alias or tag on a label",
    );
}

#[test]
fn lane4_runs_on_item_with_anchor_fails() {
    let pr = "on:\n  pull_request:\njobs:\n  test:\n    runs-on: [self-hosted, &t tier2]\n    steps:\n      - run: echo ok\n";
    assert_msg(
        &put(good(), "pr.yml", pr),
        "runs-on carries an anchor, alias or tag on a label",
    );
}

#[test]
fn lane4_runs_on_item_alias_fails() {
    let pr = "tier2: &t tier2\non:\n  pull_request:\njobs:\n  test:\n    runs-on: [self-hosted, *t]\n    steps:\n      - run: echo ok\n";
    assert_msg(
        &put(good(), "pr.yml", pr),
        "runs-on carries an anchor, alias or tag on a label",
    );
}

// --- round 2 (agy 25e75aed): refuse every non-canonical spelling, never interpret it ----------

#[test]
fn non_canonical_on_key_with_clean_room_fails() {
    // agy finding 1: `On:` made get("on") return None, so every job was skipped and the file passed.
    let pr = "On:\n  pull_request:\njobs:\n  test:\n    runs-on: [self-hosted, clean-room, X64]\n    steps:\n      - run: echo ok\n";
    assert_msg(
        &put(good(), "pr.yml", pr),
        "non-canonical key case (refused)",
    );
}

#[test]
fn non_canonical_jobs_key_in_pr_workflow_fails() {
    // agy finding 1: `Jobs:` made the workflow look jobless, and it passed.
    let pr = "on:\n  pull_request:\nJobs:\n  test:\n    runs-on: [self-hosted, clean-room, X64]\n    steps:\n      - run: echo ok\n";
    assert_msg(
        &put(good(), "pr.yml", pr),
        "non-canonical key case (refused)",
    );
}

#[test]
fn non_canonical_jobs_key_in_local_callee_fails() {
    // agy finding 1: a callee whose `JOBS:` hid its clean-room job passed.
    let build = "on:\n  workflow_call:\nJOBS:\n  t:\n    runs-on: [self-hosted, clean-room]\n    steps:\n      - run: echo ok\n";
    let f = put(put(good(), "pr.yml", PR_LOCAL), "build.yml", build);
    assert_msg(&f, "non-canonical key case (refused)");
}

#[test]
fn runs_on_beside_runs_on_in_other_case_fails() {
    // agy finding 1: `runs-on` beside `Runs-On` is one key spelled two ways. Refused.
    let pr = "on:\n  pull_request:\njobs:\n  test:\n    runs-on: [self-hosted, tier2]\n    Runs-On: [self-hosted, clean-room]\n    steps:\n      - run: echo ok\n";
    assert_msg(
        &put(good(), "pr.yml", pr),
        "non-canonical key case (refused)",
    );
}

#[test]
fn every_schema_key_in_another_case_fails() {
    let sov = format!("on:\n  pull_request:\njobs:\n  ci:\n    uses: {SOV}\n    with:\n      Runs_On: '[\"self-hosted\",\"tier2\"]'\n");
    let cases = [
        "On:\n  pull_request:\njobs:\n  test:\n    runs-on: [self-hosted, clean-room, X64]\n    steps:\n      - run: echo ok\n",
        "ON:\n  pull_request:\njobs:\n  test:\n    runs-on: [self-hosted, clean-room, X64]\n    steps:\n      - run: echo ok\n",
        "on:\n  PULL_REQUEST:\njobs:\n  test:\n    runs-on: [self-hosted, clean-room, X64]\n    steps:\n      - run: echo ok\n",
        "on:\n  pull_request:\nJOBS:\n  test:\n    runs-on: [self-hosted, clean-room, X64]\n    steps:\n      - run: echo ok\n",
        "on:\n  pull_request:\njobs:\n  test:\n    Runs-On: [self-hosted, clean-room, X64]\n    steps:\n      - run: echo ok\n",
        "on:\n  pull_request:\njobs:\n  test:\n    RUNS-ON: [self-hosted, tier2]\n    steps:\n      - run: echo ok\n",
        "on:\n  pull_request:\njobs:\n  test:\n    runs-on: [self-hosted, tier2]\n    Steps:\n      - run: echo ok\n",
        "on:\n  pull_request:\njobs:\n  test:\n    runs-on: [self-hosted, tier2]\n    Name: ci\n    steps:\n      - run: echo ok\n",
        "on:\n  pull_request:\njobs:\n  ci:\n    Uses: paiml/.github/.github/workflows/pr-gate.yml@0123456789abcdef0123456789abcdef01234567\n",
        "on:\n  pull_request:\njobs:\n  ci:\n    uses: paiml/.github/.github/workflows/pr-gate.yml@0123456789abcdef0123456789abcdef01234567\n    With:\n      x: 1\n",
        sov.as_str(),
    ];
    for pr in cases {
        assert_msg(
            &put(good(), "pr.yml", pr),
            "non-canonical key case (refused)",
        );
    }
}

#[test]
fn repeated_merge_key_on_pr_job_fails() {
    // agy finding 2, verbatim: the first `<<:` (tier2) won here. A last-key-wins loader reads clean-room.
    let pr = "a: &a\n  runs-on: [self-hosted, tier2]\nb: &b\n  runs-on: [self-hosted, clean-room]\non:\n  pull_request:\njobs:\n  test:\n    <<: *a\n    <<: *b\n    steps:\n      - run: echo ok\n";
    assert_msg(&put(good(), "pr.yml", pr), "merge key (refused)");
}

#[test]
fn runs_on_word_in_env_is_refused_anywhere() {
    // Ruling: a key equal to runs-on, runs_on or uses in any letter case is refused anywhere.
    let pr = "on:\n  pull_request:\njobs:\n  test:\n    runs-on: [self-hosted, tier2]\n    env:\n      \"RUNS_ON\": clean-room\n    steps:\n      - run: echo ok\n";
    assert_msg(
        &put(good(), "pr.yml", pr),
        "non-canonical key case (refused)",
    );
}

#[test]
fn release_scalar_runs_on_words_with_clean_room_fails() {
    // agy finding 3, verbatim: a scalar runs-on is one label. Its words do not make clean-room.
    let f = sub(
        good(),
        "release.yml",
        "runs-on: [self-hosted, clean-room, X64]",
        "runs-on: self-hosted, clean-room, X64",
    );
    assert_msg(&f, "release job lost clean-room: release.yml release");
}

#[test]
fn release_quoted_scalar_not_clean_room_fails() {
    let f = sub(
        good(),
        "release.yml",
        "runs-on: [self-hosted, clean-room, X64]",
        "runs-on: \"not clean-room\"",
    );
    assert_msg(&f, "release job lost clean-room: release.yml release");
}

#[test]
fn release_exact_clean_room_scalar_passes() {
    let f = sub(
        good(),
        "release.yml",
        "runs-on: [self-hosted, clean-room, X64]",
        "runs-on: clean-room",
    );
    assert_pass(&f);
}

#[test]
fn pr_scalar_runs_on_with_words_fails() {
    // agy finding 3: a scalar is never split. Words are not one plain label, so a PR job fails.
    for v in [
        "self-hosted tier2",
        "self-hosted, clean-room",
        "\"self-hosted, tier2\"",
    ] {
        let pr = format!("on:\n  pull_request:\njobs:\n  test:\n    runs-on: {v}\n    steps:\n      - run: echo ok\n");
        assert_msg(&put(good(), "pr.yml", &pr), "not a single plain label");
    }
}

#[test]
fn pr_scalar_single_label_tier2_passes() {
    let pr = "on:\n  pull_request:\njobs:\n  test:\n    runs-on: tier2\n    steps:\n      - run: echo ok\n";
    assert_pass(&put(good(), "pr.yml", pr));
}

#[test]
fn pr_list_item_with_words_fails() {
    let pr = "on:\n  pull_request:\njobs:\n  test:\n    runs-on: [self-hosted, \"tier2 clean-room\"]\n    steps:\n      - run: echo ok\n";
    assert_msg(&put(good(), "pr.yml", pr), "not a single plain label");
}

#[test]
fn null_scalar_runs_on_in_every_spelling_fails() {
    // agy finding 3: null is a defect in any spelling, not just `~`.
    for v in ["~", "null", "Null", "NULL", "", "\"\""] {
        let pr = format!("on:\n  pull_request:\njobs:\n  test:\n    runs-on: {v}\n    steps:\n      - run: echo ok\n");
        assert_msg(&put(good(), "pr.yml", &pr), "runs-on is null (refused)");
    }
}

#[test]
fn null_list_item_on_pr_job_fails() {
    // agy finding 3, verbatim: `[self-hosted, null]` read as ["self-hosted", "null"] and passed.
    for v in ["~", "null", "Null", "NULL"] {
        let pr = format!("on:\n  pull_request:\njobs:\n  test:\n    runs-on: [self-hosted, {v}]\n    steps:\n      - run: echo ok\n");
        assert_msg(&put(good(), "pr.yml", &pr), "runs-on is null (refused)");
    }
}

#[test]
fn null_list_item_on_release_job_fails() {
    let f = sub(
        good(),
        "release.yml",
        "runs-on: [self-hosted, clean-room, X64]",
        "runs-on: [self-hosted, clean-room, NULL]",
    );
    assert_msg(&f, "runs-on is null (refused)");
}

// --- the real tree --------------------------------------------------------------------------

#[test]
fn real_tree_passes() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(".github/workflows");
    let d = check_dir(&dir);
    assert!(d.is_empty(), "real tree defects: {d:?}");
}
