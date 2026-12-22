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

/// Programs whose purpose is to write files. An action may use one only where
/// the allowlist says how it writes. A mark on `mv` should cover all operands,
/// because the source goes away.
const WRITERS: &[&str] = &[
    "cp", "csplit", "dd", "install", "ln", "mkdir", "mkfifo", "mv", "rm", "rmdir", "rsync",
    "shred", "split", "tee", "touch", "truncate", "unlink",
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
    #[error("allowlist: `{bin}`: `writes` must name at least one flag, prefix or operand")]
    EmptyWrites { bin: String },
    #[error("allowlist: `{bin}`: `writes` flag `{flag}` must be in `flags_with_value` and not in `flags`")]
    WritesFlag { bin: String, flag: String },
    #[error("allowlist: `{bin}`: flag `{flag}` may stand for `{marked}`, which `writes` marks; list `{marked}` on its own")]
    HiddenWrite {
        bin: String,
        flag: String,
        marked: String,
    },
    #[error("step `{step}`: `{bin}` writes files, but the allowlist does not mark how (`writes`)")]
    UnmarkedWrite { step: String, bin: String },
    #[error("step `{step}`: `{bin}` writes `{path}`, which is not declared in side_effects.paths")]
    UndeclaredWrite {
        step: String,
        bin: String,
        path: String,
    },
    #[error("step `{step}`: `{bin}` would write `{path}`, but a gate only measures")]
    GateWrite {
        step: String,
        bin: String,
        path: String,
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
    writes: Option<Writes>,
}

/// Where a program's arguments name the files it writes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Writes {
    /// Flags whose value is written, such as `-o`.
    #[serde(default)]
    flags: BTreeSet<String>,
    /// Flags whose value is written instead of the operands, such as `-t` of
    /// `cp`. A step with one of them only reads its operands.
    #[serde(default)]
    target_flags: BTreeSet<String>,
    /// Starts of operands whose rest is written, such as `of=`.
    #[serde(default)]
    prefixes: BTreeSet<String>,
    operands: Option<Operands>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Operands {
    All,
    Last,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Sub {
    flags: BTreeSet<String>,
    #[serde(default)]
    flags_with_value: BTreeSet<String>,
    writes: Option<Writes>,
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
        if RUNNERS.contains(&file_name(bin)) {
            return Err(E::Runner { bin: bin.clone() });
        }
        let own = s.flags.is_some() || !s.flags_with_value.is_empty();
        if own == s.subcommands.is_some() || (s.subcommands.is_some() && s.writes.is_some()) {
            return Err(E::BinShape { bin: bin.clone() });
        }
        let plain = s.flags.as_ref().unwrap_or(&NO_FLAGS);
        check_mark(bin, s.writes.as_ref(), plain, &s.flags_with_value)?;
        for (name, sub) in s.subcommands.iter().flatten() {
            let name = format!("{bin} {name}");
            check_mark(
                &name,
                sub.writes.as_ref(),
                &sub.flags,
                &sub.flags_with_value,
            )?;
        }
    }
    Ok(list)
}

/// The program a bin names, without its directory.
pub(crate) fn file_name(bin: &str) -> &str {
    bin.rsplit('/').next().unwrap_or(bin)
}

/// A mark that can never match, or that a listed flag goes around, would turn the
/// check off without a word.
fn check_mark(
    bin: &str,
    writes: Option<&Writes>,
    plain: &BTreeSet<String>,
    with_value: &BTreeSet<String>,
) -> Result<(), AllowlistError> {
    let Some(w) = writes else {
        return Ok(());
    };
    let bin = bin.to_string();
    let always_has_value = |f: &String| with_value.contains(f) && !plain.contains(f);
    if let Some(flag) = w.output_flags().find(|f| !always_has_value(f)).cloned() {
        return Err(E::WritesFlag { bin, flag });
    }
    let empty = w.output_flags().next().is_none() && w.prefixes.is_empty() && w.operands.is_none();
    if empty || w.prefixes.contains("") {
        return Err(E::EmptyWrites { bin });
    }
    let listed = plain.iter().map(|f| (f, false));
    for (flag, takes_next) in listed.chain(with_value.iter().map(|f| (f, true))) {
        if let Some(marked) = w
            .output_flags()
            .find(|m| w.goes_around(flag, takes_next, m))
        {
            let (flag, marked) = (flag.clone(), marked.clone());
            return Err(E::HiddenWrite { bin, flag, marked });
        }
    }
    Ok(())
}

/// Check every measure step of a gate; the first refusal names step and index.
/// A gate measures, so a step that names a marked output is refused.
#[contract("action-outputs-v1", equation = "gate_step")]
pub fn check_contract(c: &GateContract, list: &Allowlist) -> Result<(), AllowlistError> {
    check_steps(&c.measure, list)?;
    for s in &c.measure {
        if let Some(path) = step_outputs(s, list).into_iter().next() {
            let (step, bin) = (s.id.clone(), s.bin.clone());
            return Err(E::GateWrite { step, bin, path });
        }
    }
    Ok(())
}

/// Check every step of an action: it is listed, a program that writes is marked,
/// and each output it names is one of `declared`.
#[contract("action-outputs-v1", equation = "action_step")]
pub fn check_action(
    steps: &[Step],
    declared: &[String],
    list: &Allowlist,
) -> Result<(), AllowlistError> {
    for s in steps {
        check_step(s, list)?;
        let (step, bin) = (s.id.clone(), s.bin.clone());
        if WRITERS.contains(&file_name(&s.bin)) && mark_of(s, list).is_none() {
            return Err(E::UnmarkedWrite { step, bin });
        }
        let mut outputs = step_outputs(s, list).into_iter();
        if let Some(path) = outputs.find(|p| !declared.contains(p)) {
            return Err(E::UndeclaredWrite { step, bin, path });
        }
    }
    Ok(())
}

/// The `writes` mark that applies to a step.
fn mark_of<'a>(s: &Step, list: &'a Allowlist) -> Option<&'a Writes> {
    let spec = list.bins.get(&s.bin)?;
    match (&spec.subcommands, s.args.first()) {
        (Some(subs), Some(Arg::Literal(a))) => subs.get(a)?.writes.as_ref(),
        (Some(_), _) => None,
        (None, _) => spec.writes.as_ref(),
    }
}

/// The words of a listed step that name a file it writes, by the step's mark.
#[contract("action-outputs-v1", equation = "step_outputs")]
fn step_outputs(s: &Step, list: &Allowlist) -> Vec<String> {
    let (Some(mark), Some(spec)) = (mark_of(s, list), list.bins.get(&s.bin)) else {
        return Vec::new();
    };
    let Ok((start, sets)) = flag_sets(s, spec) else {
        return Vec::new();
    };
    let words: Vec<String> = s.args[start..].iter().map(|a| arg_text(Some(a))).collect();
    let mut outputs = Vec::new();
    let mut operands = Vec::new();
    let mut after_dd = false;
    let mut has_target = false;
    let mut i = 0;
    while i < words.len() {
        let word = words[i].as_str();
        let index = start + i;
        i += 1;
        if after_dd || !word.starts_with('-') || word == "-" {
            operands.push(&s.args[index]);
            continue;
        }
        // The reading that accepted the step, so that no word is seen two ways
        let seen = check_flag(s, index, word, sets);
        if matches!(seen, Ok(Seen::DashDash)) {
            after_dd = true;
        } else if matches!(seen, Ok(Seen::TakesNext)) {
            let value = words
                .get(i)
                .filter(|_| mark.output_flags().any(|f| f == word));
            outputs.extend(value.cloned());
            has_target |= mark.target_flags.contains(word);
            i += 1;
        } else {
            outputs.extend(inline_value(mark.output_flags(), word));
            has_target |= !inline_value(mark.target_flags.iter(), word).is_empty();
        }
    }
    outputs.extend(operands.iter().filter_map(|arg| mark.after_prefix(arg)));
    match mark.operands.filter(|_| !has_target) {
        Some(Operands::All) => outputs.extend(operands.iter().map(|a| arg_text(Some(a)))),
        Some(Operands::Last) => outputs.extend(operands.last().map(|a| arg_text(Some(a)))),
        None => {}
    }
    outputs
}

/// The value in `-oV` or `--output=V`, if the word is one of the flags. `-o=V` and
/// `-ro=V` give both `V` and `=V`: programs differ in which of the two they write.
fn inline_value<'a>(flags: impl Iterator<Item = &'a String>, word: &str) -> Vec<String> {
    flags
        .filter_map(|flag| {
            let rest = word.strip_prefix(flag.as_str())?;
            let is_long = flag.starts_with("--");
            let value = rest.strip_prefix('=').map(str::to_string);
            Some(
                value
                    .into_iter()
                    .chain((!is_long).then(|| rest.to_string())),
            )
        })
        .flatten()
        .collect()
}

impl Writes {
    /// Every flag whose value is written.
    fn output_flags(&self) -> impl Iterator<Item = &String> {
        self.flags.iter().chain(&self.target_flags)
    }

    /// Whether the program may read the listed `flag` as the output flag `marked`
    /// while the output check does not: `-rt` holds `-t`, and `--targ` is short for
    /// `--target-directory`. The check does read `-tDIR` and `--target-directory=DIR`,
    /// unless they are listed as flags that take the next word (`takes_next`).
    fn goes_around(&self, flag: &str, takes_next: bool, marked: &str) -> bool {
        if flag == marked {
            return false;
        }
        let is_marked = self.output_flags().any(|m| m == flag);
        if let Some(long) = flag.strip_prefix("--") {
            let (name, glued) = long
                .split_once('=')
                .map_or((long, false), |(n, _)| (n, true));
            let Some(full) = marked.strip_prefix("--").filter(|_| !name.is_empty()) else {
                return false;
            };
            return if name == full {
                takes_next
            } else {
                full.starts_with(name) && (glued || !is_marked)
            };
        }
        let mut marked = marked.chars().skip(1);
        let (Some(letter), None) = (marked.next(), marked.next()) else {
            return false;
        };
        match flag.chars().skip(1).position(|c| c == letter) {
            None => false,
            Some(0) => takes_next,
            Some(at) => at + 2 != flag.chars().count() || !is_marked,
        }
    }

    /// What the operand writes through a prefix. A param may hold the prefix, so it
    /// counts as an output.
    fn after_prefix(&self, operand: &Arg) -> Option<String> {
        let mut starts = self.prefixes.iter();
        match operand {
            Arg::Literal(word) => {
                starts.find_map(|p| word.strip_prefix(p.as_str()).map(str::to_string))
            }
            Arg::Param { .. } => starts.next().map(|_| arg_text(Some(operand))),
        }
    }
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
        if *bin == file_name(&s.bin) && verb_follows(&words, *sub, verb) {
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

#[cfg(test)]
mod output_tests {
    use super::*;
    use crate::action_contract;
    use crate::gate_contract;
    use proptest::prelude::*;

    const MARKED: &str = "schema: gate-allowlist/v1
bins:
  cp: {flags: ['-r', '--'], flags_with_value: ['-t', '-S', '--target-directory'], writes: {target_flags: ['-t', '--target-directory'], operands: last}}
  tee: {flags: ['-a'], writes: {operands: all}}
  dd: {flags: ['--'], writes: {prefixes: ['of=']}}
  sort: {flags: ['-r', '-oout/file', '-oout/other'], flags_with_value: ['-o', '--output', '-k'], writes: {flags: ['-o', '--output']}}
  grep: {flags: ['-oE', '-o']}
  /bin/grep: {flags: ['-oE']}
  tool: {flags: ['--output-file=out/file', '--output-file=out/other', '--output-format=json']}
  git:
    subcommands:
      archive: {flags: [], flags_with_value: ['--output'], writes: {flags: ['--output']}}
      status: {flags: []}
";

    /// The first refusal of an action with one step that declares out/file.
    fn action(list: &str, bin: &str, args: &str) -> Result<(), String> {
        let text = format!("schema: action-contract/v1\ndoes: d\nsteps:\n  - {{id: s, bin: {bin}, args: {args}, timeout_s: 5}}\nside_effects: {{paths: [out/file]}}\nguarded_by: [g]\n");
        let c = action_contract::parse(&text).map_err(|e| e.to_string())?;
        let list = parse_allowlist(list).map_err(|e| e.to_string())?;
        check_action(&c.steps, &c.side_effects.paths, &list).map_err(|e| e.to_string())
    }

    fn gate(bin: &str, args: &str) -> Result<(), AllowlistError> {
        let text = format!("schema: gate-contract/v1\nid: g\nasks: q?\nparams: [{{name: p, type: string}}]\nmeasure:\n  - {{id: s, bin: {bin}, args: {args}, timeout_s: 5}}\nextract:\n  - {{id: o, from: s, source: stdout, as: string}}\npredicate: {{id: ok, left: o, op: eq, right: x}}\nunmeasured:\n  - when: step-nonzero-exit\nfalsifier: {{target: f, patch: x}}\n");
        let c = gate_contract::parse(&text).unwrap();
        check_contract(&c, &parse_allowlist(MARKED).unwrap())
    }

    #[test]
    fn falsify_ACTOUT_001_an_unmarked_writer_is_refused() {
        for bin in WRITERS {
            for name in [bin.to_string(), format!("/usr/bin/{bin}")] {
                let list = format!("schema: gate-allowlist/v1\nbins:\n  {name}: {{flags: []}}\n");
                let refusal = action(&list, &name, "[out/file]").unwrap_err();
                assert!(
                    refusal.contains(&name) && refusal.contains("`s`"),
                    "{refusal}"
                );
                assert!(refusal.contains("does not mark"), "{refusal}");
            }
        }
        // A subcommand without a mark is not covered by its neighbour's mark.
        assert_eq!(action(MARKED, "git", "[status]"), Ok(()));
    }

    #[test]
    fn falsify_ACTOUT_002_marked_outputs_must_be_declared() {
        for (bin, args) in [
            ("cp", "[a, OUT]"),
            ("cp", "['-r', '--', a, OUT]"),
            ("cp", "['-S', x, a, OUT]"),
            ("cp", "['-t', OUT]"),
            ("cp", "['-t', OUT, a, b]"),
            ("cp", "[a, '-t', OUT, '--', b]"),
            ("cp", "['--target-directory=OUT', a, b]"),
            ("tee", "['-a', OUT]"),
            ("tee", "[out/file, OUT, out/file]"),
            ("dd", "['if=a', 'of=OUT', 'bs=1']"),
            ("sort", "['-k', '1', '-o', OUT, a]"),
            ("sort", "['-oOUT', a]"),
            ("sort", "['--output=OUT', a]"),
            ("git", "[archive, '--output', OUT, HEAD]"),
        ] {
            let declared = args.replace("OUT", "out/file");
            assert_eq!(action(MARKED, bin, &declared), Ok(()), "{bin} {declared}");
            let other = args.replace("OUT", "out/other");
            let refusal = action(MARKED, bin, &other).unwrap_err();
            assert!(refusal.contains("`out/other`"), "{bin} {other}: {refusal}");
        }
    }

    /// GNU `sort -o=f` writes a file named `=f`; a Go program writes `f`.
    #[test]
    fn falsify_ACTOUT_007_a_short_flag_with_an_equals_sign_needs_both_names() {
        let refusal = action(MARKED, "sort", "['-o=out/file', a]").unwrap_err();
        assert!(refusal.contains("`=out/file`"), "{refusal}");
        let list = parse_allowlist(MARKED).unwrap();
        let step = Step {
            id: "s".into(),
            bin: "sort".into(),
            args: vec![Arg::Literal("-o=f".into())],
            timeout_s: 5,
        };
        let check = |declared: &[&str]| {
            let declared: Vec<String> = declared.iter().map(|d| d.to_string()).collect();
            check_action(std::slice::from_ref(&step), &declared, &list).is_ok()
        };
        assert!(check(&["f", "=f"]));
        assert!(!check(&["f"]) && !check(&["=f"]));
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(512))]
        #[test]
        fn falsify_ACTOUT_003_accepted_exactly_when_every_output_is_declared(
            picks in proptest::collection::vec((0usize..9, any::<bool>()), 0..7),
        ) {
            let list = parse_allowlist("schema: gate-allowlist/v1\nbins:\n  w: {flags: ['-r', '-b', '--'], flags_with_value: ['-w', '--write', '-k', '-b'], writes: {flags: ['-w', '--write'], prefixes: ['of=']}}\n").unwrap();
            let mut args: Vec<String> = Vec::new();
            let mut all_declared = true;
            let mut only_operands = false;
            for (shape, declared) in picks {
                let path = if declared { "yes" } else { "no" };
                let (words, writes): (Vec<String>, bool) = match shape {
                    0 => (vec!["-w".into(), path.into()], true),
                    1 => (vec![format!("--write={path}")], true),
                    2 => (vec![format!("of={path}")], true),
                    3 => (vec!["-k".into(), format!("of={path}")], false),
                    4 => (vec!["-r".into()], false),
                    5 => (vec![path.into()], false),
                    6 => (vec![format!("-w{path}")], true),
                    // `-b` is listed with and without a value; on its own it has none
                    7 => (vec!["-b".into(), format!("of={path}")], true),
                    _ => (vec!["--".into()], false),
                };
                // After `--` only an `of=` operand still names an output, also
                // where it would otherwise be the value of `-k`.
                let writes = if only_operands { [2, 3, 7].contains(&shape) } else { writes };
                only_operands |= shape == 8;
                // The flag list never accepts a value glued to `-w`
                all_declared &= (declared && shape != 6) || !writes;
                args.extend(words);
            }
            let step = Step {
                id: "s".into(),
                bin: "w".into(),
                args: args.iter().cloned().map(Arg::Literal).collect(),
                timeout_s: 5,
            };
            let done = check_action(&[step], &["yes".to_string()], &list);
            prop_assert_eq!(done.is_ok(), all_declared, "{:?}: {:?}", args, done);
        }
    }

    #[test]
    fn falsify_ACTOUT_004_a_gate_step_may_not_write() {
        assert_eq!(gate("sort", "['-r', a]"), Ok(()));
        assert_eq!(gate("dd", "['--', 'if=a']"), Ok(()));
        // Without a mark for operands, a param after `--` is only read
        assert_eq!(gate("sort", "['-k', {param: p}, a]"), Ok(()));
        for (bin, args) in [
            ("sort", "['-o', a, a]"),
            ("sort", "['-o', {param: p}]"),
            ("tee", "[a]"),
            ("cp", "['--', a, {param: p}]"),
            ("dd", "['--', {param: p}]"),
            ("dd", "['--', 'of=a']"),
        ] {
            let refusal = gate(bin, args).unwrap_err();
            assert!(
                matches!(refusal, E::GateWrite { .. }),
                "{bin} {args}: {refusal}"
            );
        }
    }

    #[test]
    fn falsify_ACTOUT_005_a_mark_without_effect_is_refused() {
        let list = |spec: &str| {
            parse_allowlist(&format!("schema: gate-allowlist/v1\nbins:\n  m: {spec}\n"))
        };
        for (spec, flag) in [
            ("{flags: ['-o'], writes: {flags: ['-o']}}", "-o"),
            ("{flags: ['-t'], writes: {target_flags: ['-t']}}", "-t"),
            // Bare `-o` would be read as a flag without a value
            (
                "{flags: ['-o'], flags_with_value: ['-o'], writes: {flags: ['-o']}}",
                "-o",
            ),
            (
                "{subcommands: {a: {flags: [], writes: {flags: ['-x']}}}}",
                "-x",
            ),
        ] {
            let refusal = list(spec).unwrap_err();
            assert!(
                matches!(&refusal, E::WritesFlag { flag: f, .. } if f == flag),
                "{refusal}"
            );
        }
        for spec in [
            "{flags: [], writes: {}}",
            "{flags: [], writes: {prefixes: ['']}}",
            "{subcommands: {a: {flags: [], writes: {}}}}",
        ] {
            assert!(matches!(list(spec), Err(E::EmptyWrites { .. })), "{spec}");
        }
        let both = "{subcommands: {a: {flags: []}}, writes: {operands: all}}";
        assert!(matches!(list(both), Err(E::BinShape { .. })));
        assert!(matches!(
            list("{flags: [], writes: {operands: first}}"),
            Err(E::Syntax(_))
        ));
    }

    #[test]
    fn falsify_ACTOUT_008_a_flag_that_goes_around_a_mark_is_refused() {
        let list = |spec: &str| {
            parse_allowlist(&format!("schema: gate-allowlist/v1\nbins:\n  m: {spec}\n"))
        };
        for (listed, hidden, marked) in [
            ("flags: ['-rt'], flags_with_value: ['-t'], writes: {target_flags: ['-t']}", "-rt", "-t"),
            ("flags: ['-ro'], flags_with_value: ['-o'], writes: {flags: ['-o']}", "-ro", "-o"),
            ("flags_with_value: ['-o', '-ro'], writes: {flags: ['-o']}", "-ro", "-o"),
            ("flags_with_value: ['-o', '-rok'], writes: {flags: ['-o', '-rok']}", "-rok", "-o"),
            ("flags_with_value: ['-o', '-or'], writes: {flags: ['-o', '-or']}", "-or", "-o"),
            ("flags: ['--targ'], flags_with_value: ['--target'], writes: {target_flags: ['--target']}", "--targ", "--target"),
            ("flags: ['--ou=a'], flags_with_value: ['--out'], writes: {flags: ['--out']}", "--ou=a", "--out"),
        ] {
            let refusal = list(&format!("{{{listed}}}")).unwrap_err();
            assert!(
                matches!(&refusal, E::HiddenWrite { flag, marked: m, .. } if flag == hidden && m == marked),
                "{listed}: {refusal}"
            );
        }
        let sub = "{subcommands: {a: {flags: ['-rt'], flags_with_value: ['-t'], writes: {flags: ['-t']}}}}";
        assert!(matches!(list(sub), Err(E::HiddenWrite { .. })));
        for listed in [
            "flags: ['-r', '--', '-oa', '--out=a', '--output-format'], flags_with_value: ['-o', '--out'], writes: {flags: ['-o', '--out']}",
            "flags_with_value: ['-o', '-ro'], writes: {flags: ['-o', '-ro']}",
            "flags_with_value: ['--out', '--ou'], writes: {flags: ['--out', '--ou']}",
            "flags: ['-noout'], flags_with_value: ['-out'], writes: {flags: ['-out']}",
            "flags: ['-ro']",
        ] {
            assert!(list(&format!("{{{listed}}}")).is_ok(), "{listed}");
        }
    }

    /// Reads every cluster of two to five of `r`, `a`, `o` and `t` the way getopt does, where
    /// `-o` and `-t` take a value: it is refused, or the file it writes is found.
    #[test]
    fn falsify_ACTOUT_009_an_accepted_cluster_hides_no_output() {
        let mut clusters = vec![String::from("-")];
        let mut start = 0;
        for _ in 0..5 {
            let end = clusters.len();
            for i in start..end {
                for letter in ['r', 'a', 'o', 't'] {
                    clusters.push(format!("{}{letter}", clusters[i]));
                }
            }
            start = end;
        }
        clusters.retain(|c| c.len() > 2 && c.contains(['o', 't']));
        let mut accepted = [0, 0];
        for cluster in &clusters {
            for (marked, entry) in [
                format!("{{flags: ['{cluster}'], flags_with_value: ['-o', '-t'], writes: {{flags: ['-o'], target_flags: ['-t']}}}}"),
                format!("{{flags_with_value: ['-o', '-t', '{cluster}'], writes: {{flags: ['-o', '{cluster}'], target_flags: ['-t']}}}}"),
            ]
            .iter()
            .enumerate()
            {
                let list = parse_allowlist(&format!("schema: gate-allowlist/v1\nbins:\n  w: {entry}\n"));
                let Ok(list) = list else { continue };
                accepted[marked] += 1;
                let step = Step {
                    id: "s".into(),
                    bin: "w".into(),
                    args: vec![Arg::Literal(cluster.clone()), Arg::Literal("next".into())],
                    timeout_s: 5,
                };
                let at = cluster.find(['o', 't']).expect("retained above");
                let glued = &cluster[at + 1..];
                let written = if glued.is_empty() { "next" } else { glued };
                let outputs = step_outputs(&step, &list);
                assert!(outputs.iter().any(|o| o == written), "{entry}: {outputs:?}");
                if marked == 1 {
                    // getopt takes `-ro=f` for `=f`; other programs take it for `f`
                    let args = vec![Arg::Literal(format!("{cluster}=f"))];
                    let outputs = step_outputs(&Step { args, ..step }, &list);
                    for written in ["f", "=f"] {
                        assert!(outputs.iter().any(|o| o == written), "{entry}: {outputs:?}");
                    }
                }
            }
        }
        assert_eq!(
            (clusters.len(), accepted),
            (1300, [240, 60]),
            "clusters, accepted unmarked and marked"
        );
    }

    #[test]
    fn falsify_ACTOUT_006_output_options_are_told_from_look_alikes() {
        assert_eq!(action(MARKED, "grep", "['-oE', x, f]"), Ok(()));
        assert_eq!(action(MARKED, "/bin/grep", "['-oE', x, f]"), Ok(()));
        assert_eq!(action(MARKED, "grep", "['-o', x, f]"), Ok(()));
        for bin in ["egrep", "fgrep", "rg"] {
            let list = format!("schema: gate-allowlist/v1\nbins:\n  {bin}: {{flags: ['-oE']}}\n");
            assert_eq!(action(&list, bin, "['-oE', x, f]"), Ok(()), "{bin}");
        }
        assert_eq!(action(MARKED, "tool", "['--output-format=json']"), Ok(()));
        assert_eq!(action(MARKED, "tool", "['--output-file=out/file']"), Ok(()));
        for (bin, args) in [
            ("tool", "['--output-file=out/other']"),
            ("grep", "['--output=out/other', x]"),
            ("tool", "['--output-document', out/other]"),
            ("tool", "['--output-directory=out/other']"),
            ("tool", "['--output-dir=out/other']"),
            ("/bin/grep", "['-o', '--output-file', out/other]"),
        ] {
            let refusal = action(MARKED, bin, args).unwrap_err();
            assert!(refusal.contains("`out/other`"), "{bin} {args}: {refusal}");
        }
    }

    #[test]
    fn a_verb_that_runs_programs_is_refused_with_its_directory_too() {
        for (bin, args) in [
            ("/usr/bin/git", "[bisect, run, curl]"),
            ("./git", "[submodule, foreach, curl]"),
            ("/usr/bin/cargo", "[run]"),
            ("/usr/bin/docker", "[exec, x, curl]"),
        ] {
            let word = args
                .trim_start_matches('[')
                .split([',', ']'])
                .next()
                .unwrap();
            let list = format!(
                "schema: gate-allowlist/v1\nbins:\n  {bin}: {{subcommands: {{{word}: {{flags: []}}}}}}\n"
            );
            let refusal = action(&list, bin, args).unwrap_err();
            assert!(
                refusal.contains("runs the program named"),
                "{bin}: {refusal}"
            );
        }
        let list = "schema: gate-allowlist/v1\nbins:\n  /usr/bin/git: {subcommands: {bisect: {flags: []}}}\n";
        assert_eq!(action(list, "/usr/bin/git", "[bisect, start]"), Ok(()));
    }

    #[test]
    fn a_program_runner_is_refused_with_its_directory_too() {
        for bin in ["/bin/sh", "./bash", "sh"] {
            let list = format!("schema: gate-allowlist/v1\nbins:\n  {bin}: {{flags: []}}\n");
            assert!(
                matches!(parse_allowlist(&list), Err(E::Runner { .. })),
                "{bin}"
            );
        }
    }
}
