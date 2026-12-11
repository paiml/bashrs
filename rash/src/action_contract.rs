//! Typed action contract (`action-contract/v1`): types, parser and validation.
//! Write check is a heuristic: `-o P`, `-oP`, `-o=P`, `--output P`, `--output=P`.

use crate::gate_contract::{valid_id, Arg, Step};
use serde::{Deserialize, Serialize};

pub const SCHEMA: &str = "action-contract/v1";

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ActionError {
    #[error("yaml: {0}")]
    Syntax(String),
    #[error("schema must be action-contract/v1")]
    Schema,
    #[error("does must be one non-empty line")]
    Does,
    #[error("steps: at least one step is required")]
    EmptySteps,
    #[error("guarded_by: at least one gate id is required")]
    EmptyGuard,
    #[error("guarded_by: invalid gate id `{id}`")]
    GuardId { id: String },
    #[error("steps[{step}].timeout_s: {value} outside 1..=600")]
    Timeout { step: String, value: i64 },
    #[error("steps[{step}]: bin `{bin}` must be a bare name, not eval or a shell")]
    BinName { step: String, bin: String },
    #[error("steps[{step}] arg {index}: `{arg}` is refused (shell control or eval)")]
    ArgRefused {
        step: String,
        index: usize,
        arg: String,
    },
    #[error("steps[{step}] arg {index}: a param is not allowed in an action")]
    Param { step: String, index: usize },
    #[error("side_effects.paths: `{path}` must be relative with no `..` or NUL")]
    BadPath { path: String },
    #[error("steps[{step}]: writes `{path}`, not in side_effects.paths")]
    Undeclared { step: String, path: String },
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ActionContract {
    pub schema: String,
    pub does: String,
    pub steps: Vec<Step>,
    #[serde(default)]
    pub side_effects: SideEffects,
    pub guarded_by: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SideEffects {
    #[serde(default)]
    pub paths: Vec<String>,
    #[serde(default)]
    pub services: Vec<String>,
    #[serde(default)]
    pub remote: Vec<String>,
}

pub fn parse(text: &str) -> Result<ActionContract, ActionError> {
    let options = serde_saphyr::options! {
        duplicate_keys: serde_saphyr::options::DuplicateKeyPolicy::Error,
        merge_keys: serde_saphyr::options::MergeKeyPolicy::Error,
        alias_limits: serde_saphyr::alias_limits! { max_total_replayed_events: 0 },
        budget: serde_saphyr::budget! { max_documents: 1 },
    };
    let c: ActionContract = serde_saphyr::from_str_with_options(text, options)
        .map_err(|e| ActionError::Syntax(e.to_string()))?;
    c.validate()?;
    Ok(c)
}

fn bad_path(p: &str) -> bool {
    p.is_empty() || p.starts_with('/') || p.split('/').any(|c| c == "..") || p.contains('\0')
}

/// Shell control and expansion characters; an action never runs through a shell.
const SHELL: &[char] = &['|', '&', ';', '<', '>', '(', ')', '`', '$', '\n', '\r'];

/// A bin is a bare program name: not `eval`, no shell words, no path, no NUL.
fn bare_bin(b: &str) -> bool {
    !(b.is_empty()
        || b == "."
        || b == ".."
        || b == "eval"
        || b.contains(['/', '\0'])
        || b.contains(char::is_whitespace)
        || b.contains(SHELL))
}

fn check_args(s: &Step) -> Result<(), ActionError> {
    for (index, a) in s.args.iter().enumerate() {
        let step = s.id.clone();
        match a {
            Arg::Param { .. } => return Err(ActionError::Param { step, index }),
            Arg::Literal(l) if l.contains(SHELL) || l.split_whitespace().next() == Some("eval") => {
                return Err(ActionError::ArgRefused {
                    step,
                    index,
                    arg: l.clone(),
                })
            }
            Arg::Literal(_) => {}
        }
    }
    Ok(())
}

fn written(args: &[Arg]) -> Vec<&str> {
    let mut out = Vec::new();
    let mut after_flag = false;
    for a in args {
        let Arg::Literal(l) = a else { continue };
        if after_flag {
            out.push(l.as_str());
        }
        after_flag = ["-o", "--output"].contains(&l.as_str());
        if let Some(p) = l.strip_prefix("--output=") {
            out.push(p);
        } else if let Some(p) = l.strip_prefix("-o") {
            let p = p.strip_prefix('=').unwrap_or(p);
            if !p.is_empty() {
                out.push(p);
            }
        }
    }
    out
}

impl ActionContract {
    /// Shape and cross-field rules.
    pub fn validate(&self) -> Result<(), ActionError> {
        if self.schema != SCHEMA {
            return Err(ActionError::Schema);
        }
        if self.does.trim().is_empty() || self.does.contains(['\n', '\r', '\0']) {
            return Err(ActionError::Does);
        }
        if self.steps.is_empty() {
            return Err(ActionError::EmptySteps);
        }
        if self.guarded_by.is_empty() {
            return Err(ActionError::EmptyGuard);
        }
        if let Some(id) = self.guarded_by.iter().find(|id| !valid_id(id)) {
            return Err(ActionError::GuardId { id: id.clone() });
        }
        self.check_steps()?;
        if let Some(p) = self.side_effects.paths.iter().find(|p| bad_path(p)) {
            return Err(ActionError::BadPath { path: p.clone() });
        }
        self.check_writes()
    }

    fn check_steps(&self) -> Result<(), ActionError> {
        for s in &self.steps {
            if !(1..=600).contains(&s.timeout_s) {
                let (step, value) = (s.id.clone(), s.timeout_s);
                return Err(ActionError::Timeout { step, value });
            }
            if !bare_bin(&s.bin) {
                let (step, bin) = (s.id.clone(), s.bin.clone());
                return Err(ActionError::BinName { step, bin });
            }
            check_args(s)?;
        }
        Ok(())
    }

    fn check_writes(&self) -> Result<(), ActionError> {
        for s in &self.steps {
            for path in written(&s.args) {
                if !self.side_effects.paths.iter().any(|p| p.as_str() == path) {
                    let (step, path) = (s.id.clone(), path.to_string());
                    return Err(ActionError::Undeclared { step, path });
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "schema: action-contract/v1\ndoes: build the bundle\nsteps:\n  - id: build\n    bin: jq\n    args: [-r, .a]\n    timeout_s: 10\nside_effects:\n  paths: [out/bundle.txt]\nguarded_by: [ship-gate]\n";

    #[test]
    fn accepts_and_refuses() {
        assert!(parse(&BASE.replacen("[-r, .a]", "[-r, -o, out/bundle.txt]", 1)).is_ok());
        let cases = [
            ("schema: action-contract/v1", "schema: x/v1", "Schema"),
            ("does: build the bundle", "does: \"\"", "Does"),
            ("does: build the bundle", "does: \"a\\nb\"", "Does"),
            ("guarded_by: [ship-gate]", "guarded_by: []", "EmptyGuard"),
            ("ship-gate", "Ship_Gate", "GuardId"),
            ("timeout_s: 10", "timeout_s: 0", "Timeout"),
            ("[-r, .a]", "[-r, a|b]", "ArgRefused"),
            ("[-r, .a]", "[eval]", "ArgRefused"),
            ("[-r, .a]", "[{param: p}]", "Param"),
            ("paths: [out/bundle.txt]", "paths: [\"\"]", "BadPath"),
            ("paths: [out/bundle.txt]", "paths: [../x]", "BadPath"),
            ("[-r, .a]", "[-r, -o, other.txt]", "Undeclared"),
            ("guarded_by:", "extra: 1\nguarded_by:", "Syntax"),
            (
                "steps:\n  - id: build\n    bin: jq\n    args: [-r, .a]\n    timeout_s: 10\n",
                "steps: []\n",
                "EmptySteps",
            ),
        ];
        for (from, to, name) in cases {
            let e = parse(&BASE.replacen(from, to, 1)).unwrap_err();
            assert!(format!("{e:?}").starts_with(name), "{to}: {e:?}");
        }
    }

    fn doc(bin: &str, args: &str, paths: &str) -> String {
        format!("schema: action-contract/v1\ndoes: build the bundle\nsteps:\n  - id: build\n    bin: {bin}\n    args: {args}\n    timeout_s: 10\nside_effects:\n  paths: {paths}\nguarded_by: [ship-gate]\n")
    }

    #[test]
    fn refuses_eval_bin_and_attached_output() {
        let refused = [
            (doc("eval", "[-r, .a]", "[out/bundle.txt]"), "BinName"),
            (
                doc("\"sh -c x\"", "[-r, .a]", "[out/bundle.txt]"),
                "BinName",
            ),
            (
                doc("sh", "[-c, \"eval rm -rf out\"]", "[out/bundle.txt]"),
                "ArgRefused",
            ),
            (doc("jq", "[\"a;b\"]", "[out/bundle.txt]"), "ArgRefused"),
            (doc("jq", "[\"-oout/evil.txt\"]", "[]"), "Undeclared"),
            (doc("jq", "[\"-o=out/evil.txt\"]", "[]"), "Undeclared"),
            (doc("jq", "[\"--output=out/evil.txt\"]", "[]"), "Undeclared"),
        ];
        let mut misses = Vec::new();
        for (text, name) in refused {
            match parse(&text) {
                Err(e) if format!("{e:?}").starts_with(name) => {}
                other => misses.push(format!("expected {name}, got {other:?} for {text:?}")),
            }
        }
        for args in [
            "[\"-oout/bundle.txt\"]",
            "[\"-o=out/bundle.txt\"]",
            "[\"--output=out/bundle.txt\"]",
        ] {
            if parse(&doc("jq", args, "[out/bundle.txt]")).is_err() {
                misses.push(format!("declared output refused: {args}"));
            }
        }
        assert!(misses.is_empty(), "{}", misses.join("\n"));
    }
}
