//! What the settings of `installer.toml` mean (#1419).
//!
//! Every function here reads text and answers; none changes the system.

use super::spec::{EnvVarSpec, InstallerSpec, RetryConfig, Step};
use crate::models::{Error, Result};
use std::collections::{BTreeMap, HashMap};
use std::time::Duration;

/// `500ms`, `30s`, `5m`, `1h`; a number alone is in seconds.
pub(crate) fn duration(text: &str) -> Result<Duration> {
    let digits = text.find(|c: char| !c.is_ascii_digit());
    let (number, unit) = text.split_at(digits.unwrap_or(text.len()));
    let millis = match unit {
        "ms" => 1,
        "" | "s" => 1_000,
        "m" => 60_000,
        "h" => 3_600_000,
        _ => 0,
    };
    let number = number.parse::<u64>().ok().filter(|_| millis > 0);
    let total = number.and_then(|number| number.checked_mul(millis));
    total.map(Duration::from_millis).ok_or_else(|| {
        Error::Validation(format!(
            "`{text}` is no duration: write `500ms`, `30s`, `5m` or `1h`"
        ))
    })
}

/// How long to wait before attempt `next` (the second one is 2).
pub(crate) fn delay_before(retry: &RetryConfig, next: u32) -> Result<Duration> {
    let delay = duration(retry.delay.as_deref().unwrap_or("0s"))?;
    let failed = next.saturating_sub(1).max(1);
    let factor = match retry.backoff.as_deref() {
        None => 1,
        Some("linear") => failed,
        Some("exponential") => 2_u32.saturating_pow(failed - 1),
        Some(other) => {
            return Err(Error::Validation(format!(
                "`backoff = \"{other}\"`: write `linear` or `exponential`"
            )))
        }
    };
    Ok(delay.saturating_mul(factor))
}

/// Does the whole of `value` match `pattern`?
pub(crate) fn matches(pattern: &str, value: &str) -> Result<bool> {
    let whole = regex::Regex::new(&format!("^(?:{pattern})$"));
    let whole =
        whole.map_err(|_| Error::Validation(format!("`{pattern}` is not a regular expression")))?;
    Ok(whole.is_match(value))
}

/// The values of the variables. `outer` gives the value of a variable of bashrs itself.
pub(crate) fn variables(
    specs: &HashMap<String, EnvVarSpec>,
    outer: &dyn Fn(&str) -> Option<String>,
) -> Result<BTreeMap<String, String>> {
    let mut values = BTreeMap::new();
    for (name, spec) in specs {
        if let Some(value) = variable(name, spec, outer)? {
            values.insert(name.clone(), value);
        }
    }
    Ok(values)
}

fn variable(
    name: &str,
    spec: &EnvVarSpec,
    outer: &dyn Fn(&str) -> Option<String>,
) -> Result<Option<String>> {
    let (default, from_env, required, validate) = match spec {
        EnvVarSpec::Simple(value) => return Ok(Some(value.clone())),
        EnvVarSpec::Complex {
            default,
            from_env,
            required,
            validate,
        } => (default, from_env, *required, validate),
    };
    let source = from_env.as_deref().unwrap_or(name);
    let value = outer(source).filter(|value| !value.is_empty());
    let Some(value) = value.or_else(|| default.clone()) else {
        if required {
            return Err(Error::Validation(format!(
                "`{name}` is required: set `{source}` in the environment"
            )));
        }
        return Ok(None);
    };
    if let Some(pattern) = validate {
        if !matches(pattern, &value)? {
            return Err(Error::Validation(format!(
                "`{name}` is `{value}`, which does not match `{pattern}`"
            )));
        }
    }
    Ok(Some(value))
}

/// The system that an installer runs on.
#[derive(Debug, Clone)]
pub(crate) struct Host {
    /// `ID` of `/etc/os-release`, else what Rust calls the system: `ubuntu`, `macos`
    pub(crate) os: String,
    /// `VERSION_ID` of `/etc/os-release`
    pub(crate) version: String,
    pub(crate) arch: String,
    pub(crate) is_root: bool,
}

impl Host {
    pub(crate) fn current() -> Self {
        let release = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
        let field = |name: &str| {
            let mut lines = release.lines().filter_map(|line| line.split_once('='));
            let value = lines.find(|(key, _)| *key == name).map(|(_, value)| value);
            value.map(|value| value.trim_matches(['"', '\'']).to_string())
        };
        let id = std::process::Command::new("id").arg("-u").output();
        Self {
            os: field("ID").unwrap_or_else(|| std::env::consts::OS.to_string()),
            version: field("VERSION_ID").unwrap_or_default(),
            arch: std::env::consts::ARCH.to_string(),
            is_root: id.is_ok_and(|id| id.stdout.trim_ascii() == b"0"),
        }
    }

    /// Refuses an installer that is made for another system, or that needs root.
    pub(crate) fn check(&self, spec: &InstallerSpec) -> Result<()> {
        let needs = &spec.installer.requirements;
        let mut systems = needs.os.iter().map(|os| self.is_system(os));
        let has_system = systems.try_fold(false, |found, is| is.map(|is| is || found))?;
        if !needs.os.is_empty() && !has_system {
            let wanted = needs.os.join("`, `");
            return Err(Error::Validation(format!(
                "the installer is for `{wanted}`, and this is {} {}",
                self.os, self.version
            )));
        }
        let is_arch = |wanted: &String| arch(wanted) == arch(&self.arch);
        if !needs.arch.is_empty() && !needs.arch.iter().any(is_arch) {
            let wanted = needs.arch.join("`, `");
            return Err(Error::Validation(format!(
                "the installer is for `{wanted}`, and this is {}",
                self.arch
            )));
        }
        let mut steps = spec.step.iter();
        let step = steps.find(|step| step.privileges.as_deref() == Some("root"));
        if !self.is_root && (needs.privileges == "root" || step.is_some()) {
            let what = step.map_or("the installer".to_string(), |s| format!("step `{}`", s.id));
            return Err(Error::Validation(format!("{what} needs root")));
        }
        Ok(())
    }

    /// Is this `wanted`, such as `ubuntu`, `linux` or `debian >= 11`?
    fn is_system(&self, wanted: &str) -> Result<bool> {
        let at = wanted.find(['<', '>', '=']);
        let (name, rest) = wanted.split_at(at.unwrap_or(wanted.len()));
        let version = rest.trim_start_matches(['<', '>', '=']);
        let sign = &rest[..rest.len() - version.len()];
        let name = name.trim();
        if name != self.os && name != std::env::consts::OS {
            return Ok(false);
        }
        let order = order(&self.version, version.trim());
        match sign {
            "" => Ok(true),
            ">=" => Ok(order.is_ge()),
            "<=" => Ok(order.is_le()),
            ">" => Ok(order.is_gt()),
            "<" => Ok(order.is_lt()),
            "=" | "==" => Ok(order.is_eq()),
            _ => Err(Error::Validation(format!(
                "`os = \"{wanted}\"`: write `>=`, `<=`, `>`, `<` or `=`"
            ))),
        }
    }
}

/// Checks each `os` for a sign that bashrs knows.
pub(crate) fn check_systems(systems: &[String]) -> Result<()> {
    for wanted in systems {
        let host = Host {
            os: wanted
                .split(['<', '>', '='])
                .next()
                .unwrap_or("")
                .trim()
                .to_string(),
            version: String::new(),
            arch: String::new(),
            is_root: false,
        };
        host.is_system(wanted)?;
    }
    Ok(())
}

/// `20.04` comes before `22.04`, and `9` before `10`.
fn order(a: &str, b: &str) -> std::cmp::Ordering {
    let parts = |version: &str| -> Vec<u64> {
        let parts = version.split('.').map(|part| part.parse().unwrap_or(0));
        let mut parts: Vec<u64> = parts.collect();
        while parts.last() == Some(&0) {
            parts.pop();
        }
        parts
    };
    parts(a).cmp(&parts(b))
}

fn arch(name: &str) -> &str {
    match name {
        "amd64" | "x64" => "x86_64",
        "arm64" => "aarch64",
        other => other,
    }
}

/// The variable that holds the path of an artifact: `docker-key` is in `ARTIFACT_docker_key`.
pub(crate) fn artifact_variable(id: &str) -> String {
    let safe = |c: char| if c.is_ascii_alphanumeric() { c } else { '_' };
    format!("ARTIFACT_{}", id.chars().map(safe).collect::<String>())
}

/// The hash of `file` in the text of a `SHA256SUMS`, or the only hash in it.
pub(crate) fn hash_of<'a>(sums: &'a str, file: &str) -> Option<&'a str> {
    let is_hash = |word: &&str| is_sha256(word);
    let mut lines = sums.lines().map(str::split_whitespace);
    let named = lines.find_map(|mut words| {
        let hash = words.next().filter(is_hash)?;
        let name = words.next()?.trim_start_matches(['*', '.', '/']);
        (name == file).then_some(hash)
    });
    let mut words = sums.split_whitespace();
    named.or_else(|| {
        words
            .next()
            .filter(is_hash)
            .filter(|_| words.next().is_none())
    })
}

pub(crate) fn is_sha256(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

/// `/etc/a.conf:644` is the path and the mode.
pub(crate) fn file_and_mode(text: &str) -> Result<(&str, u32)> {
    let parts = text.rsplit_once(':');
    let parts = parts.and_then(|(file, mode)| Some((file, u32::from_str_radix(mode, 8).ok()?)));
    parts.ok_or_else(|| {
        Error::Validation(format!(
            "`file_mode = \"{text}\"`: write the path and the mode, such as `/etc/a.conf:644`"
        ))
    })
}

/// Refuses a value of a step that a run could not read.
pub(crate) fn check_step(step: &Step) -> Result<()> {
    if let Some(timeout) = &step.timing.timeout {
        duration(timeout)?;
    }
    if let Some(retry) = &step.timing.retry {
        delay_before(retry, 2)?;
    }
    if let Some(mode) = &step.postconditions.file_mode {
        file_and_mode(mode)?;
    }
    let before = step.preconditions.env_matches.values();
    for pattern in before.chain(step.postconditions.env_matches.values()) {
        matches(pattern, "")?;
    }
    check_patterns(&step.environment)?;
    check_privileges(step.privileges.as_deref().unwrap_or("user"))?;
    let on_failure = step.on_failure.as_ref();
    match on_failure.map_or("stop", |on_failure| &on_failure.action) {
        "stop" | "abort" | "continue" => {}
        "retry" if step.timing.retry.is_some() => {}
        "retry" => {
            return Err(Error::Validation(
                "`on_failure.action = \"retry\"` needs `timing.retry`".to_string(),
            ))
        }
        other => {
            return Err(Error::Validation(format!(
                "`on_failure.action = \"{other}\"`: write `stop`, `abort`, `continue` or `retry`"
            )))
        }
    }
    if on_failure.is_some_and(|on_failure| !on_failure.notify.is_empty()) {
        return Err(Error::Unsupported(
            "`on_failure.notify`: bashrs sends no messages".to_string(),
        ));
    }
    Ok(())
}

pub(crate) fn check_privileges(privileges: &str) -> Result<()> {
    match privileges {
        "" | "user" | "root" => Ok(()),
        other => Err(Error::Validation(format!(
            "`privileges = \"{other}\"`: write `root` or `user`"
        ))),
    }
}

/// Refuses a `validate` that is not a regular expression.
pub(crate) fn check_patterns(specs: &HashMap<String, EnvVarSpec>) -> Result<()> {
    for spec in specs.values() {
        if let EnvVarSpec::Complex {
            validate: Some(pattern),
            ..
        } = spec
        {
            matches(pattern, "")?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "settings_tests.rs"]
mod tests;
