//! What `bashrs installer run` cannot do (#1417)
//!
//! `installer.toml` can say more than a run does. [`check`] refuses the file where a run would do
//! something else than it says, and names the parts that have no effect.

use crate::installer::{InstallerSpec, Step};
use crate::models::{Error, Result};
use toml::{Table, Value};

/// The actions, and the parts of a step that each one uses
const ACTIONS: [(&str, &[&str]); 4] = [
    ("script", &["script"]),
    ("apt-install", &["packages"]),
    ("file-write", &["path", "content"]),
    ("user-add-to-group", &["user", "group"]),
];

const INSTALLER: &[&str] = &["name", "version", "description", "author"];
const STEP: &[&str] = &[
    "id",
    "name",
    "action",
    "depends_on",
    "preconditions",
    "postconditions",
    "verification",
];
const SCRIPT: &[&str] = &["interpreter", "content"];
const BEFORE: &[&str] = &["file_exists", "command_succeeds"];
const AFTER: &[&str] = &[
    "file_exists",
    "command_succeeds",
    "service_active",
    "packages_absent",
];

/// Refuses the text of an `installer.toml` that a run would get wrong, and warns about the rest.
pub(super) fn check(text: &str) -> Result<InstallerSpec> {
    let spec = InstallerSpec::parse(text)?;
    if spec.installer.security.require_signatures {
        return Err(unsupported(
            "`require_signatures = true`: bashrs does not check signatures yet",
        ));
    }
    if spec.step.is_empty() {
        return Err(unsupported("there is no `[[step]]`, so nothing would run"));
    }
    let mut earlier: Vec<&str> = Vec::new();
    for step in &spec.step {
        check_step(step, &earlier)?;
        earlier.push(&step.id);
    }

    let file = text.parse::<Table>().unwrap_or_default();
    let steps = file.get("step").and_then(Value::as_array);
    let steps = steps.into_iter().flatten().filter_map(Value::as_table);
    let steps: Vec<&Table> = steps.collect();
    for step in &steps {
        check_conditions(step)?;
    }
    let unused = unused_parts(&file, &steps);
    if !unused.is_empty() {
        let unused = unused.join("`, `");
        eprintln!("warning: these parts of installer.toml have no effect: `{unused}`");
    }
    Ok(spec)
}

pub(super) fn unsupported(message: &str) -> Error {
    Error::Unsupported(message.to_string())
}

fn check_step(step: &Step, earlier: &[&str]) -> Result<()> {
    let id = &step.id;
    let action = &step.action;
    let Some(parts) = parts_of(action) else {
        let known = ACTIONS.map(|(name, _)| name).join("`, `");
        return Err(unsupported(&format!(
            "step `{id}` has the action `{action}`, and bashrs can only run `{known}`"
        )));
    };
    if !has_work(step) {
        let parts = parts.join("` and `");
        return Err(unsupported(&format!(
            "step `{id}` has nothing to do: the action `{action}` needs `{parts}`"
        )));
    }
    let missing = |needed: &&String| !earlier.contains(&needed.as_str());
    if let Some(needed) = step.depends_on.iter().find(missing) {
        return Err(unsupported(&format!(
            "step `{id}` needs `{needed}`, which does not come before it: \
             the steps run in the order of the file"
        )));
    }
    let needs_expansion = |path: &&String| path.starts_with('~') || path.contains('$');
    if let Some(path) = step.path.as_ref().filter(needs_expansion) {
        return Err(unsupported(&format!(
            "step `{id}` writes to `{path}`, and bashrs does not expand `~` or `$` in a path"
        )));
    }
    Ok(())
}

fn has_work(step: &Step) -> bool {
    match step.action.as_str() {
        "script" => {
            let mut script = step.script.iter();
            script.any(|script| !script.content.trim().is_empty())
        }
        "apt-install" => !step.packages.is_empty(),
        "file-write" => step.path.is_some() && step.content.is_some(),
        _ => step.user.is_some() && step.group.is_some(),
    }
}

fn parts_of(action: &str) -> Option<&'static [&'static str]> {
    let mut actions = ACTIONS.iter();
    let found = actions.find(|(name, _)| *name == action);
    found.map(|(_, parts)| *parts)
}

/// Refuses a condition that a run would not check, because the step would count as a success.
fn check_conditions(step: &Table) -> Result<()> {
    let mut unchecked = Vec::new();
    for (name, checked) in [
        ("preconditions", BEFORE),
        ("postconditions", AFTER),
        ("verification", &[]),
    ] {
        let prefix = format!("{name}.");
        add_unused(&prefix, step.get(name), checked, &mut unchecked);
    }
    let Some(condition) = unchecked.first() else {
        return Ok(());
    };
    let id = step.get("id").and_then(Value::as_str).unwrap_or_default();
    Err(unsupported(&format!(
        "step `{id}` has `{condition}`, which bashrs does not check yet: \
         use `command_succeeds` in its preconditions or postconditions"
    )))
}

/// The names of the parts that a run does not read, sorted, each once.
fn unused_parts(file: &Table, steps: &[&Table]) -> Vec<String> {
    let mut unused = Vec::new();
    add("", file, &["installer", "step"], &mut unused);
    add_unused("installer.", file.get("installer"), INSTALLER, &mut unused);
    for step in steps {
        let action = step.get("action").and_then(Value::as_str);
        let parts = action.and_then(parts_of).unwrap_or_default();
        add("step.", step, &[STEP, parts].concat(), &mut unused);
        if parts.contains(&"script") {
            add_unused("step.script.", step.get("script"), SCRIPT, &mut unused);
        }
    }
    unused.sort();
    unused.dedup();
    unused
}

fn add_unused(prefix: &str, value: Option<&Value>, used: &[&str], unused: &mut Vec<String>) {
    if let Some(table) = value.and_then(Value::as_table) {
        add(prefix, table, used, unused);
    }
}

fn add(prefix: &str, table: &Table, used: &[&str], unused: &mut Vec<String>) {
    let is_empty = |value: &Value| value.as_table().is_some_and(Table::is_empty);
    let names = table.iter().filter(|(_, value)| !is_empty(value));
    let names = names.filter(|(name, _)| !used.contains(&name.as_str()));
    unused.extend(names.map(|(name, _)| format!("{prefix}{name}")));
}
