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
    "npx",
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

/// Word runs that make a bin run a program named in its arguments. Matched over
/// a step's literal words that are not flags, wherever they sit: positional
/// words are not checked against the allowlist, so neither a subcommand nor a
/// flags-only entry stops them.
const RUNNER_WORDS: &[(&str, &[&str])] = &[
    ("git", &["bisect", "run"]),
    ("git", &["submodule", "foreach"]),
    ("cargo", &["run"]),
    ("go", &["run"]),
    ("docker", &["run"]),
    ("docker", &["exec"]),
    ("npm", &["exec"]),
];

/// Bins that pick a program from their first positional word. A flags-only
/// entry checks no positional word, so these must be listed by subcommand.
const DISPATCHERS: &[&str] = &["git", "cargo", "go", "docker", "npm"];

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
    #[error(
        "allowlist: `{bin} {sub}` runs a program named in its arguments and may not be listed"
    )]
    RunnerSub { bin: String, sub: String },
    #[error("allowlist: bin `{bin}` picks a program from its words; list `subcommands`, not only `flags`")]
    FlagsOnly { bin: String },
    #[error("step `{step}`: bin `{bin}` runs a program named in its arguments (`{word}`)")]
    Runs {
        step: String,
        bin: String,
        word: String,
    },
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
    list.bins
        .iter()
        .try_for_each(|(bin, s)| check_bin(bin, s))?;
    Ok(list)
}

/// Refuse a bin that cannot be listed: a runner, an ambiguous shape, a flags-only
/// dispatcher, or a subcommand that runs a program named after it.
fn check_bin(bin: &str, s: &Spec) -> Result<(), AllowlistError> {
    if RUNNERS.contains(&bin) {
        return Err(E::Runner { bin: bin.into() });
    }
    let own = s.flags.is_some() || !s.flags_with_value.is_empty();
    if own == s.subcommands.is_some() {
        return Err(E::BinShape { bin: bin.into() });
    }
    match &s.subcommands {
        None if DISPATCHERS.contains(&bin) => Err(E::FlagsOnly { bin: bin.into() }),
        Some(subs) => match subs.keys().find(|sub| runs_alone(bin, sub)) {
            Some(sub) => Err(E::RunnerSub {
                bin: bin.into(),
                sub: sub.clone(),
            }),
            None => Ok(()),
        },
        None => Ok(()),
    }
}

/// True when the single word `sub` of `bin` runs a program named after it.
fn runs_alone(bin: &str, sub: &str) -> bool {
    RUNNER_WORDS
        .iter()
        .any(|(b, words)| *b == bin && words.len() == 1 && words[0] == sub)
}

/// Check every measure step of a contract; the first refusal names step and index.
pub fn check_contract(c: &GateContract, list: &Allowlist) -> Result<(), AllowlistError> {
    c.measure.iter().try_for_each(|s| check_step(s, list))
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

fn check_step(s: &Step, list: &Allowlist) -> Result<(), AllowlistError> {
    let spec = list.bins.get(&s.bin).ok_or_else(|| E::UnknownBin {
        step: s.id.clone(),
        bin: s.bin.clone(),
    })?;
    let (start, sets) = flag_sets(s, spec)?;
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
    check_runs(s)
}

/// Refuse a step whose literal words run a program (see `RUNNER_WORDS`).
fn check_runs(s: &Step) -> Result<(), AllowlistError> {
    let patterns: Vec<&[&str]> = RUNNER_WORDS
        .iter()
        .filter(|(bin, _)| *bin == s.bin)
        .map(|(_, words)| *words)
        .collect();
    if patterns.is_empty() {
        return Ok(());
    }
    let mut words = Vec::new();
    for a in &s.args {
        match a {
            Arg::Literal(w) if !w.starts_with('-') => words.push(w.as_str()),
            // A param can carry any word, so it may be the word that runs a program.
            Arg::Param { .. } => {
                return Err(E::Runs {
                    step: s.id.clone(),
                    bin: s.bin.clone(),
                    word: arg_text(Some(a)),
                });
            }
            _ => {}
        }
    }
    match patterns
        .into_iter()
        .find(|p| words.windows(p.len()).any(|w| w == *p))
    {
        Some(p) => Err(E::Runs {
            step: s.id.clone(),
            bin: s.bin.clone(),
            word: p.join(" "),
        }),
        None => Ok(()),
    }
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
    fn refuses_program_runner_words() {
        // The reported case: `git bisect` listed, `run` among the positional words.
        let git = "schema: gate-allowlist/v1\nbins:\n  git:\n    subcommands:\n      bisect: {flags: [\"--\"]}\n      submodule: {flags: []}\n";
        let list = parse_allowlist(git).unwrap();
        let check = |bin: &str, args: &str| check_contract(&contract(bin, args), &list);
        assert!(matches!(
            check("git", "[bisect, run, curl, x]"),
            Err(E::Runs { .. })
        ));
        assert!(matches!(
            check("git", "[submodule, foreach, curl]"),
            Err(E::Runs { .. })
        ));
        assert!(matches!(
            check("git", "[bisect, --, run]"),
            Err(E::Runs { .. })
        ));
        // A param can carry the word; refused, not passed through unchecked.
        assert!(matches!(
            check("git", "[bisect, --, {param: p}]"),
            Err(E::Runs { .. })
        ));
        assert_eq!(check("git", "[bisect, --, good]"), Ok(()));
        // Flags-only dispatchers check no word, so they cannot be listed.
        let cargo_flags = "schema: gate-allowlist/v1\nbins:\n  cargo: {flags: []}\n";
        assert!(matches!(
            parse_allowlist(cargo_flags),
            Err(E::FlagsOnly { .. })
        ));
        let cargo = "schema: gate-allowlist/v1\nbins:\n  cargo:\n    subcommands:\n      build: {flags: []}\n";
        let list = parse_allowlist(cargo).unwrap();
        assert!(matches!(
            check_contract(&contract("cargo", "[build, run, curl]"), &list),
            Err(E::Runs { .. })
        ));
        assert_eq!(
            check_contract(&contract("cargo", "[build, x]"), &list),
            Ok(())
        );
        let cargo_run = "schema: gate-allowlist/v1\nbins:\n  cargo:\n    subcommands:\n      run: {flags: []}\n";
        assert!(matches!(
            parse_allowlist(cargo_run),
            Err(E::RunnerSub { .. })
        ));
        let docker = "schema: gate-allowlist/v1\nbins:\n  docker:\n    subcommands:\n      ps: {flags: []}\n";
        let list = parse_allowlist(docker).unwrap();
        assert!(matches!(
            check_contract(&contract("docker", "[ps, run, alpine]"), &list),
            Err(E::Runs { .. })
        ));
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
            "npx",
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
