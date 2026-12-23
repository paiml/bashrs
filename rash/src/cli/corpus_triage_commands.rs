//! `bashrs corpus export-triage`: the label data of the lint-triage model
//! (GH-1221, GH-1224; contract `contracts/lint-triage-v1.yaml`).
//!
//! The rules, the row, the hash and the split live in
//! `bashrs_oracle::triage_labels` and `triage_sources`. This module gathers the
//! scripts, runs the linter and `shellcheck`, and writes the file.

use crate::cli::args_corpus_analysis_pipeline::{ExportTriageArgs, TrainTriageArgs};
use crate::linter::{lint_shell, Severity};
use crate::models::{Error, Result};
use bashrs_oracle::triage::FileKind;
use bashrs_oracle::triage_labels::ShellcheckFinding;
use bashrs_oracle::triage_labels::{
    build_rows, clean_corpus_label, finalize, mutation_label, parse_shellcheck_json,
    render_summary, sample_indices, shellcheck_label, to_jsonl, Finding, MutationClass, Source,
    TriageRow,
};
use bashrs_oracle::triage_sources::{
    fix_history_row, load_wild_scripts, parse_fix_history, parse_mutations_jsonl,
    parse_wild_manifest, FixHistoryRow, FixOutcome, WildScript, DEFAULT_FIX_HISTORY,
};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

fn invalid(message: impl Into<String>) -> Error {
    Error::Validation(message.into())
}

fn severity_name(severity: &Severity) -> &'static str {
    match severity {
        Severity::Info => "info",
        Severity::Note => "note",
        Severity::Perf => "perf",
        Severity::Risk => "risk",
        Severity::Warning => "warning",
        Severity::Error => "error",
    }
}

/// Lint a script and map the diagnostics to the oracle's neutral type.
fn findings_of(script: &str) -> Vec<Finding> {
    lint_shell(script)
        .diagnostics
        .iter()
        .map(|d| Finding {
            code: d.code.clone(),
            severity: severity_name(&d.severity).to_string(),
            start_line: d.span.start_line,
            start_col: d.span.start_col,
            end_line: d.span.end_line,
            end_col: d.span.end_col,
        })
        .collect()
}

/// `shellcheck` as called for the differential: no rc files, no inherited options.
fn shellcheck_command() -> Command {
    let mut cmd = Command::new("shellcheck");
    cmd.args(["--norc", "-s", "sh", "-f", "json", "-"])
        .env_remove("SHELLCHECK_OPTS")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    cmd
}

/// Run `shellcheck` on a script. `Ok(None)` when it did not run cleanly (exit
/// other than 0 or 1, or unparseable output); `Err` when it cannot be started.
fn run_shellcheck(script: &str) -> Result<Option<Vec<ShellcheckFinding>>> {
    let mut child = shellcheck_command().spawn().map_err(|e| {
        invalid(format!(
            "cannot run `shellcheck` (needed by --shellcheck and the wild rows): {e}"
        ))
    })?;
    if let Some(mut stdin) = child.stdin.take() {
        // A broken pipe means shellcheck already stopped; its exit code says why.
        let _ = stdin.write_all(script.as_bytes());
    }
    let output = child.wait_with_output()?;
    if !matches!(output.status.code(), Some(0 | 1)) {
        return Ok(None);
    }
    Ok(parse_shellcheck_json(&String::from_utf8_lossy(&output.stdout)).ok())
}

/// Fail before any slow work when `--shellcheck` cannot work: the binary must
/// start and must accept the flags used.
fn require_shellcheck() -> Result<()> {
    match run_shellcheck("echo ok\n")? {
        Some(_) => Ok(()),
        None => Err(invalid(
            "`shellcheck --norc -s sh -f json -` failed on a trivial script; refusing to label without it",
        )),
    }
}

/// A script and the rows it can give.
struct Subject {
    source: Source,
    text: String,
    class: Option<MutationClass>,
}

#[derive(Default)]
struct Collected {
    rows: Vec<TriageRow>,
    contradicted: usize,
    shellcheck_unrun: usize,
}

impl Collected {
    fn add_script(&mut self, subject: &Subject, shellcheck: bool) -> Result<()> {
        let findings = findings_of(&subject.text);
        let kind = FileKind::Shell;
        let own = |f: &Finding| match (subject.source, subject.class) {
            (Source::Corpus, _) => clean_corpus_label(f),
            (Source::Mutation, Some(class)) => mutation_label(class, f),
            _ => None,
        };
        if subject.source != Source::Wild {
            self.rows.extend(build_rows(
                &subject.text,
                kind,
                subject.source,
                &findings,
                &own,
            ));
        }
        if shellcheck {
            let sc = run_shellcheck(&subject.text)?;
            if sc.is_none() {
                self.shellcheck_unrun += 1;
            }
            let source = if subject.source == Source::Wild {
                Source::Wild
            } else {
                Source::ShellcheckDiff
            };
            let label = |f: &Finding| shellcheck_label(f, sc.as_deref());
            self.rows
                .extend(build_rows(&subject.text, kind, source, &findings, &label));
        }
        Ok(())
    }

    fn add_fix_history(&mut self, seed: &[FixHistoryRow]) {
        for row in seed {
            let findings = findings_of(&row.script);
            match fix_history_row(row, &findings) {
                FixOutcome::Row(r) => self.rows.push(*r),
                FixOutcome::Contradicted => self.contradicted += 1,
            }
        }
    }
}

/// Bash-format corpus entries, transpiled, `limit` of them spread evenly.
///
/// `limit` counts entries of the Bash format (the other two formats are not
/// read); an entry that fails to transpile is skipped, so fewer scripts can
/// result. Selection happens before transpiling.
fn corpus_subjects(limit: Option<usize>) -> Vec<Subject> {
    use crate::corpus::dataset::strip_shell_preamble;
    use crate::corpus::registry::{CorpusFormat, CorpusRegistry};

    let registry = CorpusRegistry::load_full();
    let bash: Vec<_> = registry
        .entries
        .iter()
        .filter(|e| matches!(e.format, CorpusFormat::Bash))
        .collect();
    let chosen = sample_indices(bash.len(), limit.unwrap_or(bash.len()));
    let config = crate::Config::default();
    chosen
        .into_iter()
        .filter_map(|i| bash.get(i))
        .filter_map(|e| crate::transpile(&e.input, &config).ok())
        .map(|shell| Subject {
            source: Source::Corpus,
            text: strip_shell_preamble(&shell),
            class: None,
        })
        .collect()
}

#[cfg(feature = "rand")]
fn generated_subjects(seed: u64, count: usize) -> Result<Vec<Subject>> {
    use crate::corpus::adversarial_generator::{generate_adversarial, AdversarialConfig};
    let result = generate_adversarial(&AdversarialConfig {
        seed,
        count_per_class: count,
        extra_needs_quoting: count,
        verify: false,
    });
    Ok(result
        .rows
        .into_iter()
        .filter_map(|row| {
            MutationClass::from_index(u64::from(row.label)).map(|class| Subject {
                source: Source::Mutation,
                text: row.input,
                class: Some(class),
            })
        })
        .collect())
}

#[cfg(not(feature = "rand"))]
fn generated_subjects(_seed: u64, count: usize) -> Result<Vec<Subject>> {
    if count == 0 {
        return Ok(Vec::new());
    }
    Err(invalid(
        "--mutation-count needs a build with the `rand` feature; pass --mutation-count 0",
    ))
}

fn read_text(path: &Path, what: &str) -> Result<String> {
    std::fs::read_to_string(path)
        .map_err(|e| invalid(format!("cannot read {what} {}: {e}", path.display())))
}

fn mutation_subjects(args: &ExportTriageArgs) -> Result<Vec<Subject>> {
    let mut subjects = generated_subjects(args.seed, args.mutation_count)?;
    if let Some(path) = &args.mutations {
        let parsed =
            parse_mutations_jsonl(&read_text(path, "mutations file")?).map_err(|e| invalid(e.0))?;
        subjects.extend(parsed.into_iter().map(|m| Subject {
            source: Source::Mutation,
            text: m.script,
            class: Some(m.class),
        }));
    }
    Ok(subjects)
}

/// The scripts that `manifest` lists, read from `dir`. Each must have the checksum listed.
pub(crate) fn wild_scripts(manifest: &Path, dir: &Path) -> Result<Vec<WildScript>> {
    let entries =
        parse_wild_manifest(&read_text(manifest, "wild manifest")?).map_err(|e| invalid(e.0))?;
    load_wild_scripts(&entries, dir).map_err(|e| invalid(e.0))
}

fn wild_subjects(args: &ExportTriageArgs) -> Result<Vec<Subject>> {
    let (Some(manifest), Some(dir)) = (&args.wild_manifest, &args.wild_dir) else {
        return Ok(Vec::new());
    };
    Ok(wild_scripts(manifest, dir)?
        .into_iter()
        .map(|s| Subject {
            source: Source::Wild,
            text: s.text,
            class: None,
        })
        .collect())
}

fn check_flags(args: &ExportTriageArgs) -> Result<()> {
    if args.wild_manifest.is_some() != args.wild_dir.is_some() {
        return Err(invalid("--wild-manifest and --wild-dir go together"));
    }
    if args.wild_manifest.is_some() && !args.shellcheck {
        return Err(invalid(
            "wild scripts are labelled only by the shellcheck differential; add --shellcheck",
        ));
    }
    Ok(())
}

fn load_fix_history(args: &ExportTriageArgs) -> Result<Vec<FixHistoryRow>> {
    let text = match &args.fix_history {
        Some(path) => read_text(path, "fix-history file")?,
        None => DEFAULT_FIX_HISTORY.to_string(),
    };
    parse_fix_history(&text).map_err(|e| invalid(e.0))
}

/// `bashrs corpus export-triage`.
pub(crate) fn corpus_export_triage(args: ExportTriageArgs) -> Result<()> {
    check_flags(&args)?;
    if args.shellcheck {
        require_shellcheck()?;
    }
    let seed = load_fix_history(&args)?;
    let mut subjects = wild_subjects(&args)?;
    subjects.extend(mutation_subjects(&args)?);
    subjects.extend(corpus_subjects(args.limit));

    let mut collected = Collected::default();
    collected.add_fix_history(&seed);
    for subject in &subjects {
        collected.add_script(subject, args.shellcheck)?;
    }
    let rows = finalize(collected.rows).map_err(|e| invalid(e.0))?;
    let jsonl = to_jsonl(&rows).map_err(|e| invalid(e.0))?;
    std::fs::write(&args.output, jsonl)
        .map_err(|e| invalid(format!("cannot write {}: {e}", args.output.display())))?;
    eprint!("{}", render_summary(&rows, collected.contradicted));
    eprintln!(
        "scripts where shellcheck did not run cleanly: {}",
        collected.shellcheck_unrun
    );
    Ok(())
}

/// Time budget of the predictions-per-second measurement of one scorer.
const SPEED_BUDGET: std::time::Duration = std::time::Duration::from_millis(200);

fn write_file(path: &Path, bytes: &[u8]) -> Result<()> {
    std::fs::write(path, bytes)
        .map_err(|e| invalid(format!("cannot write {}: {e}", path.display())))
}

/// `path` with its directory resolved, so two spellings of one file compare equal. A file
/// that does not exist yet is resolved through its directory.
fn resolved(path: &Path) -> std::path::PathBuf {
    if let Ok(full) = path.canonicalize() {
        return full;
    }
    let dir = match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    };
    match (dir.canonicalize(), path.file_name()) {
        (Ok(dir), Some(name)) => dir.join(name),
        _ => path.to_path_buf(),
    }
}

/// Refuse a path that is a symbolic link to a file that does not exist: `resolved` cannot
/// follow it, so a write through it could land on a file another flag names.
fn refuse_dangling_link(flag: &str, path: &Path) -> Result<()> {
    if path.canonicalize().is_ok() {
        return Ok(());
    }
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => Err(invalid(format!(
            "{flag} {} is a symbolic link to a file that does not exist; name the file itself",
            path.display()
        ))),
        _ => Ok(()),
    }
}

/// Refuse a run in which two of the input and output paths name one file: an output would
/// overwrite the input or another output. Hard links to one file are not detected.
fn distinct_paths(args: &TrainTriageArgs) -> Result<()> {
    let mut named = vec![
        ("--input", &args.input),
        ("--out", &args.out),
        ("--report", &args.report),
    ];
    if let Some(perf) = &args.perf {
        named.push(("--perf", perf));
    }
    for (flag, path) in &named {
        refuse_dangling_link(flag, path)?;
    }
    for (i, (flag_a, path_a)) in named.iter().enumerate() {
        for (flag_b, path_b) in &named[i + 1..] {
            if resolved(path_a) == resolved(path_b) {
                return Err(invalid(format!(
                    "{flag_a} and {flag_b} name the same file ({})",
                    path_a.display()
                )));
            }
        }
    }
    Ok(())
}

fn remove_stale_model(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(invalid(format!("cannot remove {}: {e}", path.display()))),
    }
}

fn render_speed(speeds: &[bashrs_oracle::triage_train::Speed]) -> String {
    let mut text = String::from("predictions per second on the test rows (machine-dependent):\n");
    for s in speeds {
        text.push_str(&format!("  {}: {:.0}\n", s.name, s.predictions_per_second));
    }
    text
}

/// `bashrs corpus train-triage`.
pub(crate) fn corpus_train_triage(args: TrainTriageArgs) -> Result<()> {
    distinct_paths(&args)?;
    let text = std::fs::read_to_string(&args.input)
        .map_err(|e| invalid(format!("cannot read {}: {e}", args.input.display())))?;
    use bashrs_oracle::triage_train::{render_summary, run, Outcome, NO_TREE_MODEL};
    let trained = match run(&text, args.seed).map_err(|e| invalid(e.0))? {
        Outcome::Trained(trained) => trained,
        Outcome::NoModel(report) => {
            // KILL-1 is still written: the report says "triggered" and why
            // each model failed. No model file is written and the run fails.
            let json = report.to_json().map_err(|e| invalid(e.0))?;
            write_file(&args.report, json.as_bytes())?;
            // A model file left by an earlier run would sit beside a report that says no
            // model exists, so it is removed.
            // A failed removal is added to the reason; it does not replace it.
            let stale = match remove_stale_model(&args.out) {
                Ok(()) => String::new(),
                Err(e) => format!("; the old model file is still there: {e}"),
            };
            eprint!("{}", render_summary(&report));
            return Err(invalid(format!(
                "{NO_TREE_MODEL} ({}){stale}",
                args.report.display()
            )));
        }
    };
    let report = trained.report_json().map_err(|e| invalid(e.0))?;
    write_file(&args.report, report.as_bytes())?;
    write_file(&args.out, &trained.model_bytes)?;
    let speed = render_speed(&trained.measure_speed(SPEED_BUDGET));
    eprint!("{}", render_summary(&trained.report));
    eprint!("{speed}");
    if let Some(path) = &args.perf {
        write_file(path, speed.as_bytes())?;
    }
    Ok(())
}
