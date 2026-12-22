//! Typed action contract (`action-contract/v1`): types, parser and validation.
use crate::gate_allowlist::file_name;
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
    #[error("steps[{step}]: step id must be ASCII")]
    StepId { step: String },
    #[error("steps[{step}]: duplicate id `{step}`")]
    DuplicateId { step: String },
    #[error(
        "steps[{step}].bin: `{bin}` must be one program name (no `eval`, spaces or shell control)"
    )]
    StepBin { step: String, bin: String },
    #[error("steps[{step}].timeout_s: {value} outside 1..=600")]
    Timeout { step: String, value: i64 },
    #[error("steps[{step}] arg {index}: a param is not allowed in an action")]
    Param { step: String, index: usize },
    #[error("steps[{step}] arg {index}: `eval` is not allowed as an argument's first word")]
    ArgEval { step: String, index: usize },
    #[error("steps[{step}] arg {index}: shell control characters are not allowed in args")]
    ArgControl { step: String, index: usize },
    #[error("steps[{step}]: output path `{path}` is not declared in side_effects.paths")]
    UndeclaredOutput { step: String, path: String },
    #[error("side_effects.paths: `{path}` must be relative with no `..` or NUL")]
    BadPath { path: String },
    #[error("contract: {0}")]
    Shape(String),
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

/// A step runs a program directly: its bin must be one plain word, and
/// `eval` (which re-parses its arguments as shell) is refused outright.
fn bad_bin(b: &str) -> bool {
    b == "eval"
        || b.is_empty()
        || b.chars()
            .any(|c| c.is_whitespace() || c.is_control() || ";&|<>()$`\\\"'*?[]{}!#~=%".contains(c))
}

/// Characters that a shell would interpret. An arg is passed as argv and
/// never re-parsed, but these have no business in one, so they are refused.
const SHELL_CONTROL: &str = ";&|<>()$`\\";

fn check_args(s: &Step) -> Result<(), ActionError> {
    for (index, a) in s.args.iter().enumerate() {
        let text = match a {
            Arg::Param { .. } => {
                return Err(ActionError::Param {
                    step: s.id.clone(),
                    index,
                })
            }
            Arg::Literal(t) => t,
        };
        if text.split_whitespace().next() == Some("eval") {
            return Err(ActionError::ArgEval {
                step: s.id.clone(),
                index,
            });
        }
        if text
            .chars()
            .any(|c| c.is_control() || SHELL_CONTROL.contains(c))
        {
            return Err(ActionError::ArgControl {
                step: s.id.clone(),
                index,
            });
        }
    }
    Ok(())
}

/// Long options that name an output.
const OUTPUT_NAMES: [&str; 4] = [
    "output",
    "output-file",
    "output-document",
    "output-directory",
];

/// Programs whose `-o` prints only the match; none of them writes a file.
const MATCHERS: [&str; 4] = ["grep", "egrep", "fgrep", "rg"];

/// Long-option names that are an output name or an abbreviation of one (3+ letters).
fn is_output_long_name(name: &str) -> bool {
    name.len() >= 3 && OUTPUT_NAMES.iter().any(|full| full.starts_with(name))
}

/// A short-option cluster whose last letter is `o`, such as `-ro`. The next
/// argument is then its value. `-o...` is handled before this rule.
fn is_clustered_o(a: &str) -> bool {
    a.len() > 2
        && a.starts_with('-')
        && !a.starts_with("--")
        && a[1..].chars().all(|c| c.is_ascii_alphabetic())
        && a.ends_with('o')
}

/// Reads one argv word as an output option. Returns the path it names (if
/// any) and how many words the option uses, or `None` when it is not one.
/// `-o`, `-oPATH`, `-o=PATH`, `--output`/`--out`/... and `--out=PATH` forms
/// are read; so is a clustered `-ro` whose value is the next word.
fn output_option<'a>(a: &'a str, next: Option<&'a str>) -> Option<(Option<&'a str>, usize)> {
    if let Some(rest) = a.strip_prefix("--") {
        let (name, inline) = match rest.split_once('=') {
            Some((n, v)) => (n, Some(v)),
            None => (rest, None),
        };
        if !is_output_long_name(name) {
            return None;
        }
        return Some(match inline {
            Some(v) => (Some(v), 1),
            None => (next, 2),
        });
    }
    if a == "-o" {
        return Some((next, 2));
    }
    if let Some(v) = a.strip_prefix("-o") {
        return Some((Some(v.strip_prefix('=').unwrap_or(v)), 1));
    }
    is_clustered_o(a).then_some((next, 2))
}

/// An output path passed in argv (`-oPATH`, `-o=PATH`, `--output=PATH`,
/// `-o`/`--output` followed by PATH, a clustered `-ro PATH`, or an
/// abbreviated `--out=PATH` / `--out PATH`) must be declared in
/// `side_effects.paths`. Outputs a program names in its own way are read from
/// the allowlist (`gate_allowlist::check_action`). The one-letter forms of a
/// matcher are skipped, because its `-o` prints; its long options are not.
fn check_outputs(s: &Step, declared: &[String]) -> Result<(), ActionError> {
    let prints_with_o = MATCHERS.contains(&file_name(&s.bin));
    let lits: Vec<&str> = s
        .args
        .iter()
        .filter_map(|a| match a {
            Arg::Literal(t) => Some(t.as_str()),
            Arg::Param { .. } => None,
        })
        .collect();
    let mut i = 0;
    while i < lits.len() {
        let next = lits.get(i + 1).copied();
        let option = output_option(lits[i], next);
        let Some((path, step)) = option.filter(|_| !prints_with_o || lits[i].starts_with("--"))
        else {
            i += 1;
            continue;
        };
        if let Some(p) = path.filter(|p| !p.is_empty()) {
            if !declared.iter().any(|d| d == p) {
                return Err(ActionError::UndeclaredOutput {
                    step: s.id.clone(),
                    path: p.to_string(),
                });
            }
        }
        i += step;
    }
    Ok(())
}

impl ActionContract {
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
        Ok(())
    }

    fn check_steps(&self) -> Result<(), ActionError> {
        let mut seen = std::collections::HashSet::new();
        for s in &self.steps {
            if !s.id.is_ascii() {
                return Err(ActionError::StepId { step: s.id.clone() });
            }
            if !seen.insert(s.id.to_ascii_lowercase()) {
                return Err(ActionError::DuplicateId { step: s.id.clone() });
            }
            if bad_bin(&s.bin) {
                let (step, bin) = (s.id.clone(), s.bin.clone());
                return Err(ActionError::StepBin { step, bin });
            }
            if !(1..=600).contains(&s.timeout_s) {
                let (step, value) = (s.id.clone(), s.timeout_s);
                return Err(ActionError::Timeout { step, value });
            }
            check_args(s)?;
            check_outputs(s, &self.side_effects.paths)?;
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
            ("[-r, .a]", "[{param: p}]", "Param"),
            ("paths: [out/bundle.txt]", "paths: [\"\"]", "BadPath"),
            ("paths: [out/bundle.txt]", "paths: [../x]", "BadPath"),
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

    #[test]
    fn refuses_duplicate_step_ids() {
        let two = BASE.replacen(
            "    timeout_s: 10\n",
            "    timeout_s: 10\n  - id: build\n    bin: jq\n    args: [-r, .b]\n    timeout_s: 10\n",
            1,
        );
        let e = parse(&two).unwrap_err();
        assert!(format!("{e:?}").starts_with("DuplicateId"), "{e:?}");
    }

    #[test]
    fn refuses_non_ascii_step_id() {
        let text = BASE.replacen("  - id: build", "  - id: Ä", 1);
        let e = parse(&text).unwrap_err();
        assert!(format!("{e:?}").starts_with("StepId"), "{e:?}");
    }

    #[test]
    fn refuses_nfd_step_id() {
        let text = BASE.replacen("  - id: build", "  - id: e\u{301}", 1);
        let e = parse(&text).unwrap_err();
        assert!(format!("{e:?}").starts_with("StepId"), "{e:?}");
    }

    #[test]
    fn refuses_eval_or_shell_control_bin() {
        for bin in [
            "eval",
            "\"\"",
            "\"jq x\"",
            "\"jq;rm\"",
            "\"jq|cat\"",
            "\"$(id)\"",
            "\"a\\tb\"",
        ] {
            let text = BASE.replacen("bin: jq", &format!("bin: {bin}"), 1);
            let e = parse(&text).unwrap_err();
            assert!(format!("{e:?}").starts_with("StepBin"), "{bin}: {e:?}");
        }
    }

    #[test]
    fn refuses_every_bin_shell_character() {
        // Single-quoted YAML: only `'` needs doubling.
        for c in ";&|<>()$`\\\"'*?[]{}!#~=%".chars() {
            let quoted = if c == '\'' {
                "''".to_string()
            } else {
                c.to_string()
            };
            let text = BASE.replacen("bin: jq", &format!("bin: 'jq{quoted}'"), 1);
            let e = parse(&text).unwrap_err();
            assert!(format!("{e:?}").starts_with("StepBin"), "{c}: {e:?}");
        }
    }

    #[test]
    fn refuses_eval_or_shell_control_arg() {
        for (arg, name) in [
            ("eval", "ArgEval"),
            ("\"eval $(id)\"", "ArgEval"),
            ("\"a;b\"", "ArgControl"),
            ("\"a|b\"", "ArgControl"),
            ("\"$(id)\"", "ArgControl"),
            ("\"a`b\"", "ArgControl"),
            ("\"a>b\"", "ArgControl"),
            ("\"a&b\"", "ArgControl"),
            ("\"a<b\"", "ArgControl"),
            ("\"a(b\"", "ArgControl"),
            ("\"a)b\"", "ArgControl"),
            ("\"a\\\\b\"", "ArgControl"),
            ("\"a\\nb\"", "ArgControl"),
        ] {
            let text = BASE.replacen("[-r, .a]", &format!("[-r, {arg}]"), 1);
            let e = parse(&text).unwrap_err();
            assert!(format!("{e:?}").starts_with(name), "{arg}: {e:?}");
        }
    }

    #[test]
    fn refuses_undeclared_output_path_in_argv() {
        for args in [
            "[-r, -oout/other.txt]",
            "[-r, -o=out/other.txt]",
            "[-r, --output=out/other.txt]",
            "[-r, -o, out/other.txt]",
            "[-r, --output, out/other.txt]",
        ] {
            let text = BASE.replacen("[-r, .a]", args, 1);
            let e = parse(&text).unwrap_err();
            assert!(
                format!("{e:?}").starts_with("UndeclaredOutput"),
                "{args}: {e:?}"
            );
        }
    }

    #[test]
    fn accepts_declared_output_path_in_argv() {
        for args in [
            "[-r, -oout/bundle.txt]",
            "[-r, -o=out/bundle.txt]",
            "[-r, --output=out/bundle.txt]",
            "[-r, --output, out/bundle.txt]",
        ] {
            let text = BASE.replacen("[-r, .a]", args, 1);
            assert!(parse(&text).is_ok(), "{args}");
        }
    }

    #[test]
    fn refuses_undeclared_clustered_and_abbreviated_output_path() {
        for args in [
            "[-ro, out/other.txt]",
            "[-r, -ro, out/other.txt]",
            "[--out=out/other.txt]",
            "[--outp=out/other.txt]",
            "[--outpu=out/other.txt]",
            "[--out, out/other.txt]",
        ] {
            let text = BASE.replacen("[-r, .a]", args, 1);
            let e = parse(&text).unwrap_err();
            assert!(
                format!("{e:?}").starts_with("UndeclaredOutput"),
                "{args}: {e:?}"
            );
        }
    }

    #[test]
    fn accepts_declared_clustered_and_abbreviated_output_path() {
        for args in [
            "[-ro, out/bundle.txt]",
            "[-r, -ro, out/bundle.txt]",
            "[--out=out/bundle.txt]",
            "[--outp=out/bundle.txt]",
            "[--outpu=out/bundle.txt]",
            "[--out, out/bundle.txt]",
            "[-r, -ro]",
        ] {
            let text = BASE.replacen("[-r, .a]", args, 1);
            assert!(parse(&text).is_ok(), "{args}");
        }
    }

    #[test]
    fn an_unknown_programs_dash_o_cluster_is_an_output() {
        // Only programs known to print matches may use `-oE` freely (#1099).
        // Not changed by the clustered rule; this pins the current refusal.
        let text = BASE.replacen("[-r, .a]", "[-oE, out/bundle.txt]", 1);
        let e = parse(&text).unwrap_err();
        assert!(format!("{e:?}").starts_with("UndeclaredOutput"), "{e:?}");
    }

    #[test]
    fn refuses_case_variant_step_ids() {
        let two = BASE.replacen(
            "    timeout_s: 10\n",
            "    timeout_s: 10\n  - id: Build\n    bin: jq\n    args: [-r, .b]\n    timeout_s: 10\n",
            1,
        );
        let e = parse(&two).unwrap_err();
        assert!(format!("{e:?}").starts_with("DuplicateId"), "{e:?}");
        assert!(format!("{e}").contains("Build"), "{e}");
    }

    /// `is_clustered_o` is the clustered `-ro` rule: a letters-only cluster of 3+ characters
    /// that starts with `-` and ends in `o`. `-o` (2 characters) is read by `output_option`
    /// before this rule, so it is not a cluster here.
    #[test]
    fn is_clustered_o_needs_short_alpha_cluster_ending_in_o() {
        assert!(is_clustered_o("-ro"));
        assert!(!is_clustered_o("-o"), "a 2-character word is not a cluster");
        assert!(!is_clustered_o("-rx"), "a cluster must end in o");
        assert!(!is_clustered_o("-1o"), "a cluster must be letters only");
        assert!(!is_clustered_o("rxo"), "a cluster must start with -");
    }
}

#[cfg(test)]
mod output_long_name_boundary_tests {
    use super::*;

    #[test]
    fn accepts_exactly_three_or_more_letters_of_output() {
        assert!(
            is_output_long_name("out"),
            "3 letters is the shortest prefix"
        );
        assert!(
            is_output_long_name("output"),
            "the full word is a prefix of itself"
        );
        assert!(
            !is_output_long_name("ou"),
            "2 letters is too short to name the option"
        );
        assert!(!is_output_long_name(""), "an empty name is not an option");
    }

    #[test]
    fn refuses_names_that_are_not_a_prefix_of_output() {
        assert!(
            !is_output_long_name("put"),
            "a substring of output is not a prefix"
        );
        assert!(
            !is_output_long_name("outx"),
            "a name must follow output's letters"
        );
        assert!(
            !is_output_long_name("outputs"),
            "a name longer than output is not one"
        );
    }
}

#[cfg(test)]
mod output_option_reads {
    use super::output_option;

    #[test]
    fn long_forms_take_the_path_inline_or_from_the_next_word() {
        assert_eq!(
            output_option("--output", Some("out.txt")),
            Some((Some("out.txt"), 2))
        );
        assert_eq!(output_option("--out=a.txt", None), Some((Some("a.txt"), 1)));
        assert_eq!(output_option("--out", None), Some((None, 2)));
    }

    #[test]
    fn short_forms_take_the_path_attached_or_from_the_next_word() {
        assert_eq!(output_option("-o", Some("f.bin")), Some((Some("f.bin"), 2)));
        assert_eq!(output_option("-oPATH", None), Some((Some("PATH"), 1)));
        assert_eq!(output_option("-o=PATH", None), Some((Some("PATH"), 1)));
    }

    #[test]
    fn clustered_o_reads_the_next_word_as_its_path() {
        assert_eq!(
            output_option("-ro", Some("f.txt")),
            Some((Some("f.txt"), 2))
        );
    }

    #[test]
    fn other_words_are_not_output_options() {
        assert_eq!(output_option("-x", Some("f")), None);
        assert_eq!(output_option("--outside", None), None);
        assert_eq!(output_option("--ou", None), None);
        assert_eq!(output_option("plain", None), None);
    }

    #[test]
    fn dash_o_followed_by_letters_is_read_as_a_path() {
        // Right for a program that writes; `grep` and its kin are left out by the
        // caller, `check_outputs` (#1099).
        assert_eq!(output_option("-oE", None), Some((Some("E"), 1)));
    }
}
