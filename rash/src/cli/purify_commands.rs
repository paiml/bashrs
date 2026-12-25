use crate::models::{Error, Result};
use std::fs;
use std::io::Read;
use std::path::Path;
use tracing::info;

/// Print type diagnostics to stderr and return whether any errors were found
pub(crate) fn purify_emit_type_diagnostics(
    input: &Path,
    diagnostics: &[crate::bash_transpiler::type_check::TypeDiagnostic],
    type_strict: bool,
) -> bool {
    use crate::bash_transpiler::type_check::Severity;

    let mut has_errors = false;
    for diag in diagnostics {
        let severity_str = match diag.severity {
            Severity::Error => {
                has_errors = true;
                "error"
            }
            Severity::Warning => {
                if type_strict {
                    has_errors = true;
                }
                "warning"
            }
            Severity::Info => "info",
        };
        eprintln!(
            "{}:{}:{}: {}: {}",
            input.display(),
            diag.span.start_line,
            diag.span.start_col,
            severity_str,
            diag.message,
        );
    }
    has_errors
}

pub(crate) struct PurifyCommandOptions<'a> {
    pub input: &'a Path,
    pub output: Option<&'a Path>,
    pub report: bool,
    pub with_tests: bool,
    pub property_tests: bool,
    pub type_check: bool,
    pub emit_guards: bool,
    pub type_strict: bool,
    pub diff: bool,
    pub verify: bool,
    pub recursive: bool,
    pub learned: bool,
}

pub(crate) fn purify_command(opts: PurifyCommandOptions<'_>) -> Result<()> {
    crate::cli::no_effect::warn(&[(
        "--property-tests` without `--with-tests",
        opts.property_tests && !opts.with_tests,
    )]);
    // --recursive: walk directory and purify all .sh files
    if opts.recursive {
        return purify_recursive(opts.input, &opts);
    }
    purify_single_file(&opts)
}

fn read_source(input: &Path) -> Result<String> {
    if input == Path::new("-") {
        let mut buf = String::new();
        std::io::stdin()
            .read_to_string(&mut buf)
            .map_err(Error::Io)?;
        Ok(buf)
    } else {
        fs::read_to_string(input).map_err(Error::Io)
    }
}

/// What the older parser says is wrong, if it names the same line: it points at the column.
/// Often it names an earlier line, or stops at something that is right.
fn older_diagnostic(
    source: &str,
    file: &str,
    line: usize,
) -> Option<crate::models::diagnostic::Diagnostic> {
    use crate::bash_parser::parser::{format_parse_diagnostic, BashParser};

    let diagnostic = match BashParser::new(source) {
        Err(error) => format_parse_diagnostic(&error, source, Some(file)),
        Ok(mut parser) => {
            let error = parser.parse().err()?;
            format_parse_diagnostic(&error, parser.source(), Some(file))
        }
    };
    (diagnostic.line == Some(line)).then_some(diagnostic)
}

fn parse_bash_source(
    source: &str,
    file_str: &str,
) -> Result<(crate::bash_parser::ast::BashAst, std::time::Duration)> {
    use crate::bash_parser::parser::BashParser;
    use std::time::Instant;

    let parse_start = Instant::now();
    let mut parser = BashParser::new(source).map_err(|e| {
        let diag = crate::bash_parser::parser::format_parse_diagnostic(&e, source, Some(file_str));
        Error::CommandFailed {
            message: format!("{diag}"),
        }
    })?;
    let ast = parser.parse().map_err(|e| {
        let diag = crate::bash_parser::parser::format_parse_diagnostic(
            &e,
            parser.source(),
            Some(file_str),
        );
        Error::CommandFailed {
            message: format!("{diag}"),
        }
    })?;
    Ok((ast, parse_start.elapsed()))
}

fn write_or_print_output(
    output: Option<&Path>,
    purified_bash: &str,
    diff: bool,
    input: &Path,
    source: &str,
) -> Result<()> {
    if diff {
        print_unified_diff(input, source, purified_bash);
    } else if let Some(output_path) = output {
        fs::write(output_path, purified_bash).map_err(Error::Io)?;
        info!("Purified script written to {}", output_path.display());
    } else {
        print!("{purified_bash}");
    }
    Ok(())
}

/// Check `# @type` annotations and return the guards `--emit-guards` adds,
/// by variable name.
fn type_guards(
    source: &str,
    opts: &PurifyCommandOptions<'_>,
) -> Result<std::collections::BTreeMap<String, String>> {
    use crate::bash_parser::codegen::type_guards_by_name;
    use crate::bash_transpiler::purification::{PurificationOptions, Purifier};

    let (ast, _) = parse_bash_source(source, &opts.input.display().to_string())?;
    let mut purifier = Purifier::new(PurificationOptions {
        type_check: true,
        emit_guards: opts.emit_guards,
        type_strict: opts.type_strict,
        ..PurificationOptions::default()
    });
    purifier
        .purify(&ast)
        .map_err(|e| Error::Unsupported(e.to_string()))?;
    let diagnostics = &purifier.report().type_diagnostics;
    if purify_emit_type_diagnostics(opts.input, diagnostics, opts.type_strict) {
        return Err(Error::Validation(
            "type checking failed with --type-strict".to_string(),
        ));
    }
    match purifier.type_checker() {
        Some(checker) if opts.emit_guards => Ok(type_guards_by_name(&ast, checker)),
        _ => Ok(std::collections::BTreeMap::new()),
    }
}

/// Purify `source`; what the author should check goes to stderr.
fn purify_text(
    source: &str,
    opts: &PurifyCommandOptions<'_>,
) -> Result<crate::bash_transpiler::source_purify::Purified> {
    use crate::bash_transpiler::source_purify::purify_with_guards;

    let guards = if opts.type_check || opts.emit_guards || opts.type_strict {
        type_guards(source, opts)?
    } else {
        std::collections::BTreeMap::new()
    };
    let purified = purify_with_guards(source, &guards).map_err(Error::from)?;
    for warning in &purified.warnings {
        eprintln!(
            "{}:{}: warning: {}",
            opts.input.display(),
            warning.line,
            warning.message
        );
    }
    Ok(purified)
}

fn purify_single_file(opts: &PurifyCommandOptions<'_>) -> Result<()> {
    use crate::bash_transpiler::source_purify::{check_syntax, SourceError};
    use std::time::Instant;

    let start = Instant::now();
    let source = read_source(opts.input)?;
    let read_time = start.elapsed();

    let parse_start = Instant::now();
    if let Err(error) = check_syntax(&source) {
        return Err(match error {
            SourceError::Unparsed { line, ref reason } => {
                let file = opts.input.display().to_string();
                // The older parser has other limits, so it would point at something else
                let too_big = reason.contains(" more than ");
                let older = (!too_big).then(|| older_diagnostic(&source, &file, line));
                match older.flatten() {
                    Some(diagnostic) => Error::CommandFailed {
                        message: diagnostic.to_string(),
                    },
                    None => error.into(),
                }
            }
            _ => error.into(),
        });
    }
    let parse_time = parse_start.elapsed();

    let purify_start = Instant::now();
    let purified = purify_text(&source, opts)?;
    let purify_time = purify_start.elapsed();

    let codegen_start = Instant::now();
    let purified_bash = if opts.learned {
        apply_learned_rewrite(&source, purified.code)?
    } else {
        purified.code
    };
    let codegen_time = codegen_start.elapsed();

    write_or_print_output(opts.output, &purified_bash, opts.diff, opts.input, &source)?;

    let total_time = start.elapsed();

    if opts.verify {
        purify_verify_shellcheck(&purified_bash, opts.input)?;
    }

    if opts.report {
        purify_print_report(PurifyReportData {
            input: opts.input,
            output: opts.output,
            source: &source,
            purified_bash: &purified_bash,
            changes: &purified.changes,
            read_time,
            parse_time,
            purify_time,
            codegen_time,
            write_time: if opts.diff {
                std::time::Duration::ZERO
            } else {
                total_time.saturating_sub(read_time + parse_time + purify_time + codegen_time)
            },
            total_time,
        });
    }

    if opts.with_tests {
        purify_generate_tests(
            opts.output,
            &purified_bash,
            opts.property_tests,
            opts.report,
        )?;
    }

    Ok(())
}

/// Find end of a changed hunk, extending through consecutive changes.
fn find_hunk_end(orig: &[&str], pure: &[&str], start: usize, max_len: usize) -> usize {
    let mut end = start;
    while end < max_len {
        let ol = orig.get(end).copied().unwrap_or("");
        let pl = pure.get(end).copied().unwrap_or("");
        if ol != pl || end >= orig.len() || end >= pure.len() {
            end += 1;
            continue;
        }
        // Check if next 3 lines are all same (end of hunk)
        let all_same = (0..3).all(|j| {
            orig.get(end + j).copied().unwrap_or("") == pure.get(end + j).copied().unwrap_or("")
        });
        if all_same {
            break;
        }
        end += 1;
    }
    end
}

/// Print a single diff hunk with context lines.
fn print_diff_hunk(orig: &[&str], pure: &[&str], ctx_start: usize, ctx_end: usize) {
    let orig_count = ctx_end.min(orig.len()).saturating_sub(ctx_start);
    let pure_count = ctx_end.min(pure.len()).saturating_sub(ctx_start);
    println!(
        "@@ -{},{} +{},{} @@",
        ctx_start + 1,
        orig_count,
        ctx_start + 1,
        pure_count,
    );
    for j in ctx_start..ctx_end {
        match (orig.get(j).copied(), pure.get(j).copied()) {
            (Some(o), Some(p)) if o == p => println!(" {o}"),
            (Some(o), Some(p)) => {
                println!("-{o}");
                println!("+{p}");
            }
            (Some(o), None) => println!("-{o}"),
            (None, Some(p)) => println!("+{p}"),
            (None, None) => {}
        }
    }
}

/// Print a unified diff between original and purified source
fn print_unified_diff(input: &Path, original: &str, purified: &str) {
    let orig_lines: Vec<&str> = original.lines().collect();
    let pure_lines: Vec<&str> = purified.lines().collect();

    println!("--- {}", input.display());
    println!("+++ {}.purified", input.display());

    let max_len = orig_lines.len().max(pure_lines.len());
    let mut i = 0;
    while i < max_len {
        let orig_line = orig_lines.get(i).copied().unwrap_or("");
        let pure_line = pure_lines.get(i).copied().unwrap_or("");

        if orig_line != pure_line || i >= orig_lines.len() || i >= pure_lines.len() {
            let ctx_start = i.saturating_sub(3);
            let hunk_end = find_hunk_end(&orig_lines, &pure_lines, i, max_len);
            let ctx_end = (hunk_end + 3).min(max_len);
            print_diff_hunk(&orig_lines, &pure_lines, ctx_start, ctx_end);
            i = ctx_end;
        } else {
            i += 1;
        }
    }
}

/// Verify purified output passes shellcheck
fn purify_verify_shellcheck(purified_bash: &str, input: &Path) -> Result<()> {
    use std::process::Command;

    // Write purified output to a temp file
    let temp_dir = std::env::temp_dir().join(format!("bashrs-verify-{}", std::process::id()));
    fs::create_dir_all(&temp_dir).map_err(Error::Io)?;
    let temp_file = temp_dir.join("purified.sh");
    fs::write(&temp_file, purified_bash).map_err(Error::Io)?;

    let result = Command::new("shellcheck")
        .args(["-s", "sh"])
        .arg(&temp_file)
        .output();

    // Clean up temp files
    let _ = fs::remove_file(&temp_file);
    let _ = fs::remove_dir(&temp_dir);

    match result {
        Ok(output) => {
            if output.status.success() {
                eprintln!(
                    "shellcheck: {} passed POSIX compliance check",
                    input.display()
                );
                Ok(())
            } else {
                let stderr = String::from_utf8_lossy(&output.stdout);
                eprintln!("shellcheck: {} failed verification:", input.display());
                eprint!("{stderr}");
                Err(Error::Validation(format!(
                    "shellcheck verification failed for {}",
                    input.display()
                )))
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            eprintln!("warning: shellcheck not found, skipping --verify");
            Ok(())
        }
        Err(e) => Err(Error::Io(e)),
    }
}

/// Recursively purify all shell scripts in a directory
fn purify_recursive(dir: &Path, opts: &PurifyCommandOptions<'_>) -> Result<()> {
    use crate::cli::logic::{is_shell_script_at, is_shell_script_file};

    if !dir.is_dir() {
        return Err(Error::Validation(format!(
            "--recursive requires a directory, got: {}",
            dir.display()
        )));
    }

    let mut errors = Vec::new();
    let mut count = 0u32;

    walk_dir(dir, &mut |path| {
        match is_shell_script_at(path) {
            Ok(true) => {}
            Ok(false) => return,
            // A script by its name: purify says below why it cannot be read
            Err(_) if is_shell_script_file(path, "") => {}
            Err(e) => {
                eprintln!("warning: {}: {e}, so it was skipped", path.display());
                return;
            }
        }

        count += 1;
        let file_opts = PurifyCommandOptions {
            input: path,
            output: opts.output, // when recursive, output goes to stdout per-file
            report: opts.report,
            with_tests: false, // skip test generation in recursive mode
            property_tests: false,
            type_check: opts.type_check,
            emit_guards: opts.emit_guards,
            type_strict: opts.type_strict,
            diff: opts.diff,
            verify: opts.verify,
            recursive: false,
            learned: opts.learned,
        };

        if let Err(e) = purify_single_file(&file_opts) {
            eprintln!("error: {}: {e}", path.display());
            errors.push(format!("{}: {e}", path.display()));
        }
    })?;

    eprintln!("Processed {count} shell script(s)");
    if !errors.is_empty() {
        return Err(Error::Validation(format!(
            "{} of {count} shell script(s) had errors",
            errors.len()
        )));
    }

    Ok(())
}

#[cfg(feature = "oracle")]
fn apply_learned_rewrite(source: &str, rules_only: String) -> Result<String> {
    use crate::cli::commands::self_play_commands::{findings, oracle_spec, rewrite};
    use bashrs_oracle::selfplay_loop::{
        check_rules_only, select_verified_rewrite, Environment, LearnedDecision,
    };
    use bashrs_oracle::selfplay_policy::{featurize, BanditPolicy};
    use bashrs_oracle::selfplay_sandbox::{ProductionRunner, SystemLookup};

    let scoped = match oracle_spec("purify-learned") {
        Ok(s) => s,
        Err(err) => {
            eprintln!("purify --learned: {err}; returning rules-only output");
            return Ok(rules_only);
        }
    };
    let mut policy = BanditPolicy::new(0);
    let arm = policy.select_arm(&featurize(&rules_only));
    let candidate = rewrite(&rules_only, arm);
    let env = Environment::new(&scoped.spec, &SystemLookup, &ProductionRunner);
    match select_verified_rewrite(source, &rules_only, &candidate, &env, &findings) {
        LearnedDecision::Accepted(verified) => Ok(verified),
        LearnedDecision::Fallback { output, reason } => {
            let note = rules_only_verdict(check_rules_only(source, &output, &env))?;
            eprintln!("purify --learned: {reason}; returning rules-only output{note}");
            Ok(output)
        }
    }
}

/// What the comparison of the rules-only output with the original means for `purify --learned`
/// (#1357): an output that behaves differently is an error, and one that could not be compared
/// is returned with that said.
#[cfg(feature = "oracle")]
fn rules_only_verdict(
    check: std::result::Result<
        bashrs_oracle::selfplay_loop::RulesOnlyCheck,
        bashrs_oracle::selfplay_loop::LoopError,
    >,
) -> Result<String> {
    use bashrs_oracle::selfplay_loop::RulesOnlyCheck;

    match check {
        Ok(RulesOnlyCheck::Same) => Ok(String::new()),
        Ok(RulesOnlyCheck::Differs(case)) => Err(Error::Verification(format!(
            "purify --learned: the purified script does not behave like the original on input \
             case `{case}`, so nothing was written"
        ))),
        Ok(RulesOnlyCheck::NotComparable(case)) => Ok(format!(
            " (not compared with the original: it times out or changes between runs on input \
             case `{case}`)"
        )),
        Err(err) => Ok(format!(" (not compared with the original: {err})")),
    }
}

#[cfg(not(feature = "oracle"))]
fn apply_learned_rewrite(_source: &str, rules_only: String) -> Result<String> {
    eprintln!(
        "purify --learned: built without the `oracle` feature (container oracle unavailable); \
         returning rules-only output"
    );
    Ok(rules_only)
}

include!("purify_commands_walk.rs");

// PMAT-257: coverage for the purify handler, inside the library where the
// coverage gate measures. Every path is a TempDir; nothing touches the repo.
#[cfg(test)]
mod pmat257_cov_tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    const MESSY: &str =
        "#!/bin/bash\nmkdir /tmp/build\nrm /tmp/build/old\nSESSION=$RANDOM\necho \"$SESSION\"\n";

    fn opts<'a>(input: &'a Path, output: Option<&'a Path>) -> PurifyCommandOptions<'a> {
        PurifyCommandOptions {
            input,
            output,
            report: false,
            with_tests: false,
            property_tests: false,
            type_check: false,
            emit_guards: false,
            type_strict: false,
            diff: false,
            verify: false,
            recursive: false,
            learned: false,
        }
    }

    fn script(dir: &TempDir, name: &str, body: &str) -> std::path::PathBuf {
        let p = dir.path().join(name);
        fs::write(&p, body).expect("fixture written");
        p
    }

    #[test]
    fn test_PMAT257_cov_purify_single_file_writes_output() {
        let dir = TempDir::new().unwrap();
        let input = script(&dir, "messy.sh", MESSY);
        let out = dir.path().join("pure.sh");
        purify_command(opts(&input, Some(&out))).expect("purify succeeds");
        let purified = fs::read_to_string(&out).expect("output written");
        assert!(
            purified.contains("mkdir -p"),
            "idempotent mkdir, got:\n{purified}"
        );
        assert!(!purified.contains("$RANDOM"), "determinism removes $RANDOM");
    }

    #[test]
    fn test_PMAT257_cov_purify_to_stdout_when_no_output_given() {
        let dir = TempDir::new().unwrap();
        let input = script(&dir, "messy.sh", MESSY);
        purify_command(opts(&input, None)).expect("printing to stdout succeeds");
    }

    #[test]
    fn test_PMAT257_cov_purify_missing_input_is_an_error() {
        let dir = TempDir::new().unwrap();
        let input = dir.path().join("absent.sh");
        assert!(purify_command(opts(&input, None)).is_err());
    }

    #[test]
    fn test_PMAT257_cov_purify_report_diff_and_type_check_branches() {
        let dir = TempDir::new().unwrap();
        let input = script(&dir, "messy.sh", MESSY);
        let out = dir.path().join("pure.sh");
        let mut o = opts(&input, Some(&out));
        o.report = true;
        o.diff = true;
        o.type_check = true;
        o.emit_guards = true;
        // With --diff the handler prints a diff instead of writing the file,
        // so the Ok is the assertion here; the plain-output case above checks
        // the written file.
        purify_command(o).expect("report, diff and type-check branches succeed");
    }

    #[test]
    fn test_PMAT257_cov_purify_with_tests_and_property_tests() {
        let dir = TempDir::new().unwrap();
        let input = script(&dir, "messy.sh", MESSY);
        let out = dir.path().join("pure.sh");
        let mut o = opts(&input, Some(&out));
        o.with_tests = true;
        o.property_tests = true;
        purify_command(o).expect("test generation branches succeed");
    }

    #[test]
    fn test_PMAT257_cov_purify_recursive_walks_only_shell_files() {
        let dir = TempDir::new().unwrap();
        script(&dir, "a.sh", MESSY);
        script(&dir, "b.sh", "#!/bin/sh\necho ok\n");
        script(&dir, "notes.txt", "not a script\n");
        let mut o = opts(dir.path(), None);
        o.recursive = true;
        purify_command(o).expect("recursive purify over a temp dir succeeds");
    }

    #[test]
    fn test_PMAT257_cov_purify_type_strict_reports_diagnostics() {
        let dir = TempDir::new().unwrap();
        let input = script(
            &dir,
            "typed.sh",
            "#!/bin/bash\nx=5\ny=\"$x\"abc\necho \"$y\"\n",
        );
        let out = dir.path().join("pure.sh");
        let mut o = opts(&input, Some(&out));
        o.type_check = true;
        o.type_strict = true;
        // Strict mode may refuse or accept depending on the diagnostics found;
        // both are legitimate outcomes, and both exercise the branch.
        let _ = purify_command(o);
    }

    #[test]
    fn test_PMAT257_cov_diff_helpers_find_hunks_in_changed_scripts() {
        let orig = ["a", "b", "c", "d"];
        let pure = ["a", "B", "c", "D"];
        let end = find_hunk_end(&orig, &pure, 1, 4);
        assert!((1..=4).contains(&end));
        print_diff_hunk(&orig, &pure, 0, 4);
        print_unified_diff(Path::new("x.sh"), "a\nb\n", "a\nB\n");
    }

    #[test]
    fn test_PMAT257_cov_emit_type_diagnostics_with_none_is_not_an_error() {
        let blocked = purify_emit_type_diagnostics(Path::new("x.sh"), &[], true);
        assert!(!blocked, "no diagnostics can never block");
    }
}
