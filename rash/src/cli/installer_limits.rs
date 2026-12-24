//! What `bashrs installer run` cannot do (#1417)
//!
//! `installer.toml` can say more than a run does. [`check`] refuses the file where a run would do
//! something else than it says, and names the parts that have no effect.

use crate::installer::{InstallerSpec, Step};
use crate::models::{Error, Result};
use toml::{Table, Value};

const ACTIONS: [&str; 4] = ["script", "apt-install", "file-write", "user-add-to-group"];

const INSTALLER: &[&str] = &["name", "version", "description", "author"];
const STEP: &[&str] = &[
    "id",
    "name",
    "action",
    "depends_on",
    "script",
    "packages",
    "path",
    "content",
    "user",
    "group",
    "preconditions",
    "postconditions",
];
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
    let mut earlier: Vec<&str> = Vec::new();
    for step in &spec.step {
        check_step(step, &earlier)?;
        earlier.push(&step.id);
    }

    let unused = unused_parts(text);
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
    if !ACTIONS.contains(&step.action.as_str()) {
        let (action, known) = (&step.action, ACTIONS.join("`, `"));
        return Err(unsupported(&format!(
            "step `{id}` has the action `{action}`, and bashrs can only run `{known}`"
        )));
    }
    let missing = |needed: &&String| !earlier.contains(&needed.as_str());
    if let Some(needed) = step.depends_on.iter().find(missing) {
        return Err(unsupported(&format!(
            "step `{id}` needs `{needed}`, which does not come before it: \
             the steps run in the order of the file"
        )));
    }
    if step.path.as_ref().is_some_and(|path| path.starts_with('~')) {
        return Err(unsupported(&format!(
            "step `{id}` writes to a path with `~`, which is not expanded: use an absolute path"
        )));
    }
    Ok(())
}

/// The names of the parts that a run does not read, sorted, each once.
fn unused_parts(text: &str) -> Vec<String> {
    let file = text.parse::<Table>().unwrap_or_default();
    let mut unused = Vec::new();
    add_unused("", &file, &["installer", "step"], &mut unused);
    if let Some(installer) = file.get("installer").and_then(Value::as_table) {
        add_unused("installer.", installer, INSTALLER, &mut unused);
    }
    let steps = file.get("step").and_then(Value::as_array);
    for step in steps.into_iter().flatten().filter_map(Value::as_table) {
        add_unused("step.", step, STEP, &mut unused);
        for (name, used) in [("preconditions", BEFORE), ("postconditions", AFTER)] {
            if let Some(conditions) = step.get(name).and_then(Value::as_table) {
                add_unused(&format!("step.{name}."), conditions, used, &mut unused);
            }
        }
    }
    unused.sort();
    unused.dedup();
    unused
}

fn add_unused(prefix: &str, table: &Table, used: &[&str], unused: &mut Vec<String>) {
    let is_empty = |value: &Value| value.as_table().is_some_and(Table::is_empty);
    let names = table.iter().filter(|(_, value)| !is_empty(value));
    let names = names.filter(|(name, _)| !used.contains(&name.as_str()));
    unused.extend(names.map(|(name, _)| format!("{prefix}{name}")));
}
