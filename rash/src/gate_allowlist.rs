//! Allowlist (`gate-allowlist/v1`): parser and the check of a contract against it.
//!
//! Fails closed: a bin, subcommand or flag that is not listed is refused.
//! The library takes text; it does no file I/O.

use crate::gate_contract::{Arg, GateContract, Step};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

/// Bins that can run another program; never listable, whatever their schema.
const RUNNERS: &[&str] = &[
    "sh",
    "bash",
    "dash",
    "zsh",
    "ksh",
    "fish",
    "env",
    "xargs",
    "find",
    "sudo",
    "su",
    "doas",
    "nice",
    "nohup",
    "timeout",
    "setsid",
    "ssh",
    "make",
    "awk",
    "gawk",
    "mawk",
    "sed",
    "perl",
    "python",
    "python3",
    "ruby",
    "node",
    "eval",
    "exec",
    "parallel",
    "watch",
    // Exec wrappers: each runs the program named in its arguments.
    "time",
    "stdbuf",
    "chroot",
    "flock",
    "busybox",
    "unshare",
    "nsenter",
    "systemd-run",
    "strace",
    "ltrace",
    "command",
    "ionice",
    "taskset",
    "chrt",
    "prlimit",
    "setpriv",
    "runuser",
    "script",
    "unbuffer",
];

/// Verbs that run a program named in their arguments: (bin, subcommand, verb).
/// A subcommand of `None` means the verb may appear anywhere in the bin's words.
const PROGRAM_VERBS: &[(&str, Option<&str>, &str)] = &[
    ("git", Some("bisect"), "run"),
    ("git", Some("submodule"), "foreach"),
    ("cargo", None, "run"),
    // `r` is cargo's built-in alias for `run`.
    ("cargo", None, "r"),
    ("go", None, "run"),
    ("docker", None, "run"),
    ("docker", None, "exec"),
];

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AllowlistError {
    #[error("allowlist yaml: {0}")]
    Syntax(String),
    #[error("allowlist shape: {0}")]
    Shape(String),
    #[error("allowlist: schema must be gate-allowlist/v1")]
    Schema,
    #[error("allowlist: no bins listed")]
    Empty,
    #[error("allowlist: bin `{bin}` can run other programs and may not be listed")]
    Runner { bin: String },
    #[error("allowlist: bin `{bin}` needs `subcommands` or `flags`, not both, not neither")]
    BinShape { bin: String },
    #[error("step `{step}`: bin `{bin}` is not on the allowlist")]
    UnknownBin { step: String, bin: String },
    #[error("step `{step}` arg {index}: `{arg}` is not a listed subcommand")]
    Subcommand {
        step: String,
        index: usize,
        arg: String,
    },
    #[error("step `{step}` arg {index}: flag `{arg}` is not listed")]
    Flag {
        step: String,
        index: usize,
        arg: String,
    },
    #[error("step `{step}` arg {index}: flag `{arg}` has no value")]
    MissingValue {
        step: String,
        index: usize,
        arg: String,
    },
    #[error("step `{step}` arg {index}: a param is allowed only as a flag value or after `--`")]
    Param { step: String, index: usize },
    #[error("step `{step}`: bin `{bin}` runs the program named in its arguments through `{verb}`, which is refused")]
    ProgramVerb {
        step: String,
        bin: String,
        verb: String,
    },
}

use AllowlistError as E;

static NO_FLAGS: BTreeSet<String> = BTreeSet::new();

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Spec {
    flags: Option<BTreeSet<String>>,
    #[serde(default)]
    flags_with_value: BTreeSet<String>,
    subcommands: Option<BTreeMap<String, Sub>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Sub {
    flags: BTreeSet<String>,
    #[serde(default)]
    flags_with_value: BTreeSet<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Allowlist {
    schema: String,
    bins: BTreeMap<String, Spec>,
}

/// Parse and validate an allowlist; refuses runner bins and ambiguous bins.
pub fn parse_allowlist(text: &str) -> Result<Allowlist, AllowlistError> {
    let options = serde_saphyr::options! {
        duplicate_keys: serde_saphyr::options::DuplicateKeyPolicy::Error,
        merge_keys: serde_saphyr::options::MergeKeyPolicy::Error,
        alias_limits: serde_saphyr::alias_limits! { max_total_replayed_events: 0 },
        budget: serde_saphyr::budget! { max_documents: 1 },
    };
    let list: Allowlist =
        serde_saphyr::from_str_with_options(text, options).map_err(|e| E::Syntax(e.to_string()))?;
    if list.schema != "gate-allowlist/v1" {
        return Err(E::Schema);
    }
    if list.bins.is_empty() {
        return Err(E::Empty);
    }
    for (bin, s) in &list.bins {
        if RUNNERS.contains(&bin.as_str()) {
            return Err(E::Runner { bin: bin.clone() });
        }
        let own = s.flags.is_some() || !s.flags_with_value.is_empty();
        if own == s.subcommands.is_some() {
            return Err(E::BinShape { bin: bin.clone() });
        }
    }
    Ok(list)
}

/// Check every measure step of a contract; the first refusal names step and index.
pub fn check_contract(c: &GateContract, list: &Allowlist) -> Result<(), AllowlistError> {
    check_steps(&c.measure, list)
}

/// Check a list of steps (a gate's measure steps, or an action's steps) against
/// the allowlist; the first refusal names the step id.
pub fn check_steps(steps: &[Step], list: &Allowlist) -> Result<(), AllowlistError> {
    steps.iter().try_for_each(|s| check_step(s, list))
}

type Flags<'a> = (&'a BTreeSet<String>, &'a BTreeSet<String>);

/// The flag sets that apply to a step, and the index where flags start.
fn flag_sets<'a>(s: &Step, spec: &'a Spec) -> Result<(usize, Flags<'a>), AllowlistError> {
    let Some(subs) = &spec.subcommands else {
        let own = spec.flags.as_ref().unwrap_or(&NO_FLAGS);
        return Ok((0, (own, &spec.flags_with_value)));
    };
    let sub = match s.args.first() {
        Some(Arg::Literal(a)) => subs.get(a),
        _ => None,
    };
    let sub = sub.ok_or_else(|| E::Subcommand {
        step: s.id.clone(),
        index: 0,
        arg: arg_text(s.args.first()),
    })?;
    Ok((1, (&sub.flags, &sub.flags_with_value)))
}

/// What a literal flag did to the scan.
enum Seen {
    Plain,
    DashDash,
    TakesNext,
}

fn check_flag(
    s: &Step,
    i: usize,
    a: &str,
    (flags, with_value): Flags<'_>,
) -> Result<Seen, AllowlistError> {
    let (step, arg) = (s.id.clone(), a.to_string());
    if flags.contains(a) {
        return Ok(if a == "--" {
            Seen::DashDash
        } else {
            Seen::Plain
        });
    }
    if with_value.contains(a) {
        if i + 1 >= s.args.len() {
            return Err(E::MissingValue {
                step,
                index: i,
                arg,
            });
        }
        return Ok(Seen::TakesNext);
    }
    match a.split_once('=') {
        Some((f, _)) if with_value.contains(f) => Ok(Seen::Plain),
        _ => Err(E::Flag {
            step,
            index: i,
            arg,
        }),
    }
}

/// Refuse a step whose words name a program-running verb, listed or not.
/// Words are the literal args before the first `--`; a param is skipped here
/// and refused by the flag scan, so a verb after `--features {param}` still counts.
fn check_verbs(s: &Step) -> Result<(), AllowlistError> {
    let words: Vec<&str> = s
        .args
        .iter()
        .take_while(|a| !matches!(a, Arg::Literal(w) if w == "--"))
        .filter_map(|a| match a {
            Arg::Literal(w) => Some(w.as_str()),
            Arg::Param { .. } => None,
        })
        .collect();
    for (bin, sub, verb) in PROGRAM_VERBS {
        if *bin == s.bin && verb_follows(&words, *sub, verb) {
            return Err(E::ProgramVerb {
                step: s.id.clone(),
                bin: s.bin.clone(),
                verb: verb.to_string(),
            });
        }
    }
    Ok(())
}

/// True when `verb` comes after the subcommand `sub` (anywhere, if `sub` is None).
/// The subcommand is searched for, not taken as the first word, so a global flag
/// before it (`git -C x bisect run`) does not hide it. Fails closed: a value that
/// equals the subcommand word is also treated as the subcommand.
fn verb_follows(words: &[&str], sub: Option<&str>, verb: &str) -> bool {
    let from = match sub {
        None => 0,
        Some(w) => match words.iter().position(|x| *x == w) {
            Some(p) => p + 1,
            None => return false,
        },
    };
    words[from..].contains(&verb)
}

fn check_step(s: &Step, list: &Allowlist) -> Result<(), AllowlistError> {
    let spec = list.bins.get(&s.bin).ok_or_else(|| E::UnknownBin {
        step: s.id.clone(),
        bin: s.bin.clone(),
    })?;
    let (start, sets) = flag_sets(s, spec)?;
    check_verbs(s)?;
    let mut after_dd = false;
    let mut i = start;
    while i < s.args.len() {
        match &s.args[i] {
            Arg::Param { .. } if !after_dd => {
                return Err(E::Param {
                    step: s.id.clone(),
                    index: i,
                });
            }
            Arg::Literal(a) if !after_dd && a.starts_with('-') => {
                match check_flag(s, i, a, sets)? {
                    Seen::Plain => {}
                    Seen::DashDash => after_dd = true,
                    Seen::TakesNext => i += 1, // the value, literal or param, is consumed
                }
            }
            _ => {}
        }
        i += 1;
    }
    Ok(())
}

fn arg_text(a: Option<&Arg>) -> String {
    match a {
        Some(Arg::Literal(s)) => s.clone(),
        Some(Arg::Param { param }) => format!("{{param: {param}}}"),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gate_contract;

    const LIST: &str = "schema: gate-allowlist/v1\nbins:\n  jq:\n    flags: [\"-r\", \"--\"]\n    flags_with_value: [\"--arg\"]\n  git:\n    subcommands:\n      rev-parse: {flags: [\"--short\"]}\n";

    fn contract(bin: &str, args: &str) -> GateContract {
        let y = format!("schema: gate-contract/v1\nid: g\nasks: q?\nparams: [{{name: p, type: string}}]\nmeasure:\n  - id: s\n    bin: {bin}\n    args: {args}\n    timeout_s: 5\nextract:\n  - {{id: o, from: s, source: stdout, as: string}}\npredicate: {{id: ok, left: o, op: eq, right: x}}\nunmeasured:\n  - when: step-nonzero-exit\nfalsifier: {{target: f, patch: x}}\n");
        gate_contract::parse(&y).unwrap()
    }

    fn run(bin: &str, args: &str) -> Result<(), AllowlistError> {
        check_contract(&contract(bin, args), &parse_allowlist(LIST).unwrap())
    }

    #[test]
    fn accepts_listed() {
        assert_eq!(
            run("jq", "[-r, --arg, {param: p}, .a, \"--\", {param: p}, -x]"),
            Ok(())
        );
        assert_eq!(run("jq", "['--arg=x', f]"), Ok(()));
        assert_eq!(run("git", "[rev-parse, --short, HEAD]"), Ok(()));
    }

    #[test]
    fn refuses_unlisted() {
        let step = |s: &str| s.to_string();
        assert_eq!(
            run("curl", "[x]"),
            Err(E::UnknownBin {
                step: step("s"),
                bin: step("curl")
            })
        );
        assert!(matches!(
            run("git", "[push]"),
            Err(E::Subcommand { index: 0, .. })
        ));
        assert!(matches!(
            run("git", "[-c, x, rev-parse]"),
            Err(E::Subcommand { index: 0, .. })
        ));
        assert!(matches!(
            run("git", "[]"),
            Err(E::Subcommand { index: 0, .. })
        ));
        assert!(matches!(
            run("git", "[{param: p}]"),
            Err(E::Subcommand { index: 0, .. })
        ));
        assert!(matches!(
            run("git", "[rev-parse, --exec]"),
            Err(E::Flag { index: 1, .. })
        ));
        assert!(matches!(run("jq", "[-rs]"), Err(E::Flag { index: 0, .. })));
        assert!(matches!(
            run("jq", "[-r, --argx=1]"),
            Err(E::Flag { index: 1, .. })
        ));
        assert!(matches!(
            run("jq", "[--arg]"),
            Err(E::MissingValue { index: 0, .. })
        ));
        assert!(matches!(
            run("jq", "[{param: p}]"),
            Err(E::Param { index: 0, .. })
        ));
    }

    const VERB_LIST: &str = "schema: gate-allowlist/v1\nbins:\n  git:\n    subcommands:\n      bisect: {flags: []}\n      submodule: {flags: []}\n  cargo: {flags: [\"--\", \"--release\"]}\n  go: {flags: []}\n  docker: {flags: []}\n";

    fn run_verbs(bin: &str, args: &str) -> Result<(), AllowlistError> {
        check_contract(&contract(bin, args), &parse_allowlist(VERB_LIST).unwrap())
    }

    #[test]
    fn refuses_program_verbs_even_when_bin_is_listed() {
        for (bin, args) in [
            ("git", "[bisect, run, curl, x]"),
            ("git", "[submodule, foreach, curl]"),
            ("cargo", "[run, curl, x]"),
            ("cargo", "[--release, run, curl]"),
            ("go", "[run, x]"),
            ("docker", "[run, x]"),
            ("docker", "[exec, x]"),
        ] {
            assert!(
                run_verbs(bin, args).is_err(),
                "{bin} {args} must be refused"
            );
        }
    }

    #[test]
    fn program_verb_refusal_names_step_and_bin() {
        let msg = run_verbs("git", "[bisect, run, curl, x]")
            .unwrap_err()
            .to_string();
        assert!(msg.contains("`s`") && msg.contains("`git`"), "{msg}");
    }

    #[test]
    fn accepts_benign_verb_uses() {
        assert_eq!(run_verbs("git", "[bisect, start]"), Ok(()));
        assert_eq!(run_verbs("git", "[bisect, good]"), Ok(()));
        assert_eq!(run_verbs("git", "[bisect, bad]"), Ok(()));
        assert_eq!(run_verbs("git", "[submodule, status]"), Ok(()));
        assert_eq!(run_verbs("cargo", "[test, --release]"), Ok(()));
        assert_eq!(run_verbs("cargo", "[test, --, run]"), Ok(()));
    }

    const FLAGS_VERB_LIST: &str = "schema: gate-allowlist/v1\nbins:\n  git: {flags: [\"--no-pager\"], flags_with_value: [\"-C\"]}\n  cargo: {flags: [\"--\", \"--release\"]}\n";

    fn run_flags_verbs(bin: &str, args: &str) -> Result<(), AllowlistError> {
        check_contract(
            &contract(bin, args),
            &parse_allowlist(FLAGS_VERB_LIST).unwrap(),
        )
    }

    #[test]
    fn refuses_program_verbs_behind_a_leading_flag() {
        let accepted: Vec<String> = [
            ("git", "[-C, x, bisect, run, curl]"),
            ("git", "[--no-pager, bisect, run, curl]"),
            ("git", "[--no-pager, submodule, foreach, curl]"),
            ("cargo", "[r, x]"),
        ]
        .into_iter()
        .filter(|(bin, args)| run_flags_verbs(bin, args).is_ok())
        .map(|(bin, args)| format!("{bin} {args}"))
        .collect();
        assert!(accepted.is_empty(), "must be refused: {accepted:?}");
    }

    #[test]
    fn accepts_benign_flag_first_verb_uses() {
        assert_eq!(run_flags_verbs("git", "[-C, x, bisect, start]"), Ok(()));
        assert_eq!(run_flags_verbs("git", "[-C, x, status]"), Ok(()));
        assert_eq!(run_flags_verbs("git", "[--no-pager, log]"), Ok(()));
        assert_eq!(run_flags_verbs("cargo", "[test, --release]"), Ok(()));
    }

    #[test]
    fn parser_refuses() {
        let p = |t: &str| parse_allowlist(t);
        assert!(matches!(p(""), Err(E::Syntax(_))));
        assert!(matches!(
            p("schema: gate-allowlist/v1\nbins: {}\n"),
            Err(E::Empty)
        ));
        assert!(matches!(
            p("schema: x\nbins: {jq: {flags: []}}\n"),
            Err(E::Schema)
        ));
        assert!(matches!(
            p("schema: gate-allowlist/v1\nbins: {jq: {flags: [], z: 1}}\n"),
            Err(E::Syntax(_))
        ));
        assert!(matches!(
            p("schema: gate-allowlist/v1\nbins: {env: {flags: []}}\n"),
            Err(E::Runner { .. })
        ));
        assert!(matches!(
            p("schema: gate-allowlist/v1\nbins: {jq: {}}\n"),
            Err(E::BinShape { .. })
        ));
        let both =
            "schema: gate-allowlist/v1\nbins: {git: {flags: [], subcommands: {a: {flags: []}}}}\n";
        assert!(matches!(p(both), Err(E::BinShape { .. })));
    }

    #[test]
    fn refuses_exec_wrappers() {
        for bin in [
            "time",
            "stdbuf",
            "chroot",
            "flock",
            "busybox",
            "unshare",
            "nsenter",
            "systemd-run",
            "strace",
            "ltrace",
            "command",
            "ionice",
            "taskset",
            "chrt",
            "prlimit",
            "setpriv",
            "runuser",
            "script",
            "unbuffer",
        ] {
            let text = format!("schema: gate-allowlist/v1\nbins: {{{bin}: {{flags: []}}}}\n");
            assert_eq!(
                parse_allowlist(&text),
                Err(E::Runner {
                    bin: bin.to_string()
                }),
                "{bin} must be refused as a runner"
            );
        }
    }
}
