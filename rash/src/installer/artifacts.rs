//! Downloads the artifacts of an installer and checks their SHA-256 (#1419).

use super::settings::{artifact_variable, hash_of, is_sha256};
use super::spec::{Artifact, InstallerSpec, Step};
use crate::models::{Error, Result};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Refuses an artifact that a step uses and a run could not check.
pub(crate) fn check(spec: &InstallerSpec) -> Result<()> {
    for step in &spec.step {
        for artifact in used_by(spec, step)? {
            let id = &artifact.id;
            let is_known = |hash: &String| is_sha256(hash);
            if artifact.sha256_url.is_none() && !artifact.sha256.as_ref().is_some_and(is_known) {
                return Err(Error::Validation(format!(
                    "the artifact `{id}` needs a `sha256` of 64 hex digits, or a `sha256_url`"
                )));
            }
        }
    }
    Ok(())
}

/// The artifacts that `step` names.
fn used_by<'a>(spec: &'a InstallerSpec, step: &Step) -> Result<Vec<&'a Artifact>> {
    let find = |id: &String| {
        let found = spec.artifact.iter().find(|artifact| artifact.id == *id);
        found.ok_or_else(|| {
            Error::Validation(format!(
                "step `{}` uses the artifact `{id}`, and there is no `[[artifact]]` with this id",
                step.id
            ))
        })
    };
    step.uses_artifacts.artifacts.iter().map(find).collect()
}

/// Brings the artifacts of `step` into `folder` and returns the variables with their paths.
pub(crate) fn fetch(
    spec: &InstallerSpec,
    step: &Step,
    folder: &Path,
) -> Result<BTreeMap<String, String>> {
    let mut variables = BTreeMap::new();
    for artifact in used_by(spec, step)? {
        let file = fetch_one(artifact, folder)?;
        variables.insert(artifact_variable(&artifact.id), file.display().to_string());
    }
    Ok(variables)
}

fn fetch_one(artifact: &Artifact, folder: &Path) -> Result<PathBuf> {
    std::fs::create_dir_all(folder)?;
    let folder = folder.canonicalize()?;
    let file = folder.join(artifact_variable(&artifact.id));
    let wanted = wanted_hash(artifact, &folder)?;
    let is_right = |file: &Path| sha256(file).map(|hash| hash.eq_ignore_ascii_case(&wanted));
    if file.exists() && is_right(&file)? {
        return Ok(file);
    }
    // The file gets its name only when it is right.
    let part = file.with_extension("part");
    download(&artifact.url, &part)?;
    if !is_right(&part)? {
        let found = sha256(&part)?;
        std::fs::remove_file(&part)?;
        return Err(Error::Validation(format!(
            "the artifact `{}` has the SHA-256 {found}, not {wanted}",
            artifact.id
        )));
    }
    std::fs::rename(&part, &file)?;
    Ok(file)
}

fn wanted_hash(artifact: &Artifact, folder: &Path) -> Result<String> {
    if let Some(hash) = &artifact.sha256 {
        return Ok(hash.clone());
    }
    let url = artifact.sha256_url.as_deref().unwrap_or_default();
    let file = folder.join(format!("{}.sums", artifact_variable(&artifact.id)));
    download(url, &file)?;
    let sums = std::fs::read_to_string(&file)?;
    let path = artifact.url.split(['?', '#']).next().unwrap_or_default();
    let name = path.rsplit('/').next().unwrap_or_default();
    let hash = hash_of(&sums, name).map(str::to_string);
    hash.ok_or_else(|| Error::Validation(format!("`{url}` has no SHA-256 for `{name}`")))
}

fn download(url: &str, file: &Path) -> Result<()> {
    let mut curl = Command::new("curl");
    curl.args(["-fsSL", "--retry", "2", "-o"]).arg(file);
    run(curl.arg("--").arg(url), &format!("cannot download `{url}`")).map(drop)
}

fn sha256(file: &Path) -> Result<String> {
    let has = |name: &str| Command::new(name).arg("--version").output().is_ok();
    let mut command = if has("sha256sum") {
        Command::new("sha256sum")
    } else {
        let mut shasum = Command::new("shasum");
        shasum.args(["-a", "256"]);
        shasum
    };
    let text = run(command.arg("--").arg(file), "cannot read the SHA-256")?;
    // `sha256sum` puts a `\` before the hash of a file with an odd name.
    let mut words = text.trim_start_matches('\\').split_whitespace();
    let hash = words.next().filter(|hash| is_sha256(hash));
    hash.map(str::to_string)
        .ok_or_else(|| Error::Validation(format!("no SHA-256 of `{}`", file.display())))
}

fn run(command: &mut Command, what: &str) -> Result<String> {
    let output = command.output().map_err(|e| Error::CommandFailed {
        message: format!("{what}: {:?}: {e}", command.get_program()),
    })?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).to_string());
    }
    let reason = String::from_utf8_lossy(&output.stderr);
    let reason = reason.lines().next().unwrap_or("no reason given");
    let message = format!("{what}: {reason}");
    Err(Error::CommandFailed { message })
}
