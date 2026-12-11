//! Typed action contract (`action-contract/v1`): types, parser and validation.
//! Write check is a heuristic: `-o P`, `--output P`, `--output=P` only.

use crate::gate_allowlist::{check_steps, Allowlist, AllowlistError};
use crate::gate_contract::{valid_id, Arg, Step};
use serde::{Deserialize, Serialize};

/// Schema string every action contract must carry.
pub const SCHEMA: &str = "action-contract/v1";
const WRITE_FLAGS: &[&str] = &["-o", "--output"];

/// One variant per refused rule.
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
    #[error("steps[{step}] arg {index}: `{arg}` is refused (pipe or eval)")]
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
    #[error(transparent)]
    Allowlist(AllowlistError),
}

/// A work-step contract. Steps reuse the gate step type and allowlist rules.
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

/// Declared effects. Services and remote targets are recorded, not checked.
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

/// Parse YAML text into an action contract, then run the shape rules.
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

/// Check every step against the allowlist (same rules as gate measure steps).
pub fn check(c: &ActionContract, list: &Allowlist) -> Result<(), ActionError> {
    check_steps(&c.steps, list).map_err(ActionError::Allowlist)
}

fn bad_path(p: &str) -> bool {
    p.is_empty() || p.starts_with('/') || p.split('/').any(|c| c == "..") || p.contains('\0')
}

/// Refuse params, pipes and `eval` in step argv.
fn check_args(s: &Step) -> Result<(), ActionError> {
    for (index, a) in s.args.iter().enumerate() {
        let (step, arg) = (s.id.clone(), a);
        match arg {
            Arg::Param { .. } => return Err(ActionError::Param { step, index }),
            Arg::Literal(l) if l.contains('|') || l == "eval" => {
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

/// Paths a step writes that are visible in its argv.
fn written(args: &[Arg]) -> Vec<&str> {
    let mut out = Vec::new();
    let mut after_flag = false;
    for a in args {
        let Arg::Literal(l) = a else { continue };
        if after_flag {
            out.push(l.as_str());
        }
        after_flag = WRITE_FLAGS.contains(&l.as_str());
        if let Some(p) = l.strip_prefix("--output=") {
            out.push(p);
        }
    }
    out
}

impl ActionContract {
    /// Shape and cross-field rules. The allowlist is checked by [`check`].
    pub fn validate(&self) -> Result<(), ActionError> {
        if self.schema != SCHEMA {
            return Err(ActionError::Schema);
        }
        let d = &self.does;
        if d.trim().is_empty() || d.contains(['\n', '\r', '\0']) {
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
    use crate::gate_allowlist::parse_allowlist;

    const BASE: &str = "schema: action-contract/v1\ndoes: build the bundle\nsteps:\n  - id: build\n    bin: jq\n    args: [-r, .a]\n    timeout_s: 10\nside_effects:\n  paths: [out/bundle.txt]\nguarded_by: [ship-gate]\n";
    const LIST: &str = "schema: gate-allowlist/v1\nbins:\n  jq:\n    flags: [\"-r\"]\n";

    fn with(from: &str, to: &str) -> String {
        assert!(BASE.contains(from), "{from}");
        BASE.replacen(from, to, 1)
    }

    #[test]
    fn accepts_and_refuses() {
        assert!(parse(BASE).is_ok());
        assert!(parse(&with("[-r, .a]", "[-r, -o, out/bundle.txt]")).is_ok());
        assert!(parse(&with("[-r, .a]", "[-r, -o]")).is_ok());
        assert!(parse(&with("[-r, .a]", "[--output=out/bundle.txt]")).is_ok());
        let cases = [
            ("schema: action-contract/v1", "schema: x/v1", "Schema"),
            ("does: build the bundle", "does: \"\"", "Does"),
            ("does: build the bundle", "does: \"a\\nb\"", "Does"),
            ("does: build the bundle", "does: \"a\\0\"", "Does"),
            ("guarded_by: [ship-gate]", "guarded_by: []", "EmptyGuard"),
            ("ship-gate", "Ship_Gate", "GuardId"),
            ("timeout_s: 10", "timeout_s: 0", "Timeout"),
            ("[-r, .a]", "[-r, a|b]", "ArgRefused"),
            ("[-r, .a]", "[eval]", "ArgRefused"),
            ("[-r, .a]", "[{param: p}]", "Param"),
            ("paths: [out/bundle.txt]", "paths: [\"\"]", "BadPath"),
            ("paths: [out/bundle.txt]", "paths: [/etc/x]", "BadPath"),
            ("paths: [out/bundle.txt]", "paths: [../x]", "BadPath"),
            ("paths: [out/bundle.txt]", "paths: [\"a\\0\"]", "BadPath"),
            ("[-r, .a]", "[-r, -o, other.txt]", "Undeclared"),
            ("[-r, .a]", "[--output=other.txt]", "Undeclared"),
            ("guarded_by:", "extra: 1\nguarded_by:", "Syntax"),
        ];
        for (from, to, name) in cases {
            let e = parse(&with(from, to)).unwrap_err();
            assert!(format!("{e:?}").starts_with(name), "{to}: {e:?}");
        }
        let empty = "schema: action-contract/v1\ndoes: x\nsteps: []\nguarded_by: [g]\n";
        assert_eq!(parse(empty).unwrap_err(), ActionError::EmptySteps);
    }

    #[test]
    fn allowlist_refuses_unlisted_bin() {
        let list = parse_allowlist(LIST).unwrap();
        assert!(check(&parse(BASE).unwrap(), &list).is_ok());
        let c = parse(&with("bin: jq", "bin: curl")).unwrap();
        assert!(matches!(check(&c, &list), Err(ActionError::Allowlist(_))));
    }
}
