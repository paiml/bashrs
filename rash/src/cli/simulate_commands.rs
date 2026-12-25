use crate::cli::args::SimulateFormat;
use crate::models::{Error, Result};
use std::fs;
use std::path::Path;

/// The default of `--seed`
const DEFAULT_SEED: u64 = 42;

/// Scans a script for patterns that differ from run to run. The script is not run.
pub(crate) fn simulate_command(
    input: &Path,
    seed: u64,
    verify: bool,
    mock_externals: bool,
    format: SimulateFormat,
    trace: bool,
) -> Result<()> {
    if !input.exists() {
        return Err(Error::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("Script not found: {}", input.display()),
        )));
    }

    crate::cli::no_effect::warn(&[
        ("--seed", seed != DEFAULT_SEED),
        ("--mock-externals", mock_externals),
    ]);
    let content = fs::read_to_string(input)?;
    let lines: Vec<&str> = content.lines().collect();
    let nondeterministic_count = simulate_count_nondet(&lines);
    let is_deterministic = nondeterministic_count == 0;

    match format {
        SimulateFormat::Human => simulate_human(
            input,
            seed,
            verify,
            trace,
            &lines,
            nondeterministic_count,
            is_deterministic,
        ),
        SimulateFormat::Json => simulate_json(
            input,
            seed,
            verify,
            mock_externals,
            &lines,
            nondeterministic_count,
            is_deterministic,
        ),
        SimulateFormat::Trace => simulate_trace(input, seed, &lines, is_deterministic),
    }

    Ok(())
}

pub(crate) fn simulate_count_nondet(lines: &[&str]) -> usize {
    let patterns = ["$RANDOM", "$$", "$(date", "`date", "$PPID", "mktemp"];
    let mut count = 0;
    // Quote state carries across lines: a quoted string may span several lines (#793).
    let mut quotes = QuoteState::default();
    for line in lines {
        let code = strip_shell_comment(line, &mut quotes);
        for pattern in &patterns {
            if code.contains(pattern) {
                count += 1;
            }
        }
    }
    count
}

/// Returns the part of a line that is shell code: a `#` starts a comment only at the
/// beginning of a word (line start or after whitespace) and outside single or double quotes.
/// Issue #793: patterns named only in a comment must not count as non-determinism.
/// `quotes` is the quote state at the start of the line and is updated to the state at its end.
fn strip_shell_comment<'a>(line: &'a str, quotes: &mut QuoteState) -> &'a str {
    let mut prev_space = true;
    let mut chars = line.char_indices();
    while let Some((idx, ch)) = chars.next() {
        if quotes.in_single {
            if ch == '\'' {
                quotes.in_single = false;
            }
            prev_space = false;
            continue;
        }
        match ch {
            // A backslash escapes the next character outside single quotes (`\"` is literal).
            '\\' => {
                chars.next();
                prev_space = false;
                continue;
            }
            '\'' if !quotes.in_double => quotes.in_single = true,
            '"' => quotes.in_double = !quotes.in_double,
            '#' if !quotes.in_double && prev_space => return &line[..idx],
            _ => {}
        }
        prev_space = ch.is_whitespace();
    }
    line
}

/// Quote state carried from one script line to the next.
#[derive(Default)]
struct QuoteState {
    in_single: bool,
    in_double: bool,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn simulate_human(
    input: &Path,
    seed: u64,
    verify: bool,
    trace: bool,
    lines: &[&str],
    nondeterministic_count: usize,
    is_deterministic: bool,
) {
    println!("╔══════════════════════════════════════════════════════════════╗");
    println!("║            SCAN FOR NON-DETERMINISTIC PATTERNS                ║");
    println!("╠══════════════════════════════════════════════════════════════╣");
    println!("║  Script: {:<52} ║", input.display());
    println!("║  Seed: {:<54} ║", seed);
    println!("║  Lines: {:<53} ║", lines.len());
    println!(
        "║  Non-deterministic patterns: {:<32} ║",
        nondeterministic_count
    );
    println!("╠══════════════════════════════════════════════════════════════╣");
    if verify {
        println!("║  Verification: static scan only (script not executed)       ║");
    }
    println!("╠══════════════════════════════════════════════════════════════╣");
    if is_deterministic {
        println!("║  ✓ DETERMINISTIC: no patterns found (script not executed)   ║");
    } else {
        println!(
            "║  ✗ NON-DETERMINISTIC: {} pattern(s) found              ║",
            nondeterministic_count
        );
    }
    println!("╚══════════════════════════════════════════════════════════════╝");
    if trace {
        simulate_print_trace(seed, verify);
    }
}

/// Issue #792: `simulate` never runs the script. The trace lists only what the static scan
/// did, so it makes no claim about an execution, an output hash or a comparison.
pub(crate) fn simulate_print_trace(seed: u64, verify: bool) {
    println!("\nStatic Scan Trace (seed={}):", seed);
    println!("  1. Initialize scanner");
    println!("  2. Seed recorded as {}", seed);
    println!("  3. Scan script lines for non-deterministic patterns (script not executed)");
    if verify {
        println!("  4. --verify: no second run is performed by simulate");
    }
}

pub(crate) fn simulate_json(
    input: &Path,
    seed: u64,
    verify: bool,
    mock_externals: bool,
    lines: &[&str],
    nondeterministic_count: usize,
    is_deterministic: bool,
) {
    println!("{{");
    let script = serde_json::Value::from(input.display().to_string());
    println!("  \"script\": {script},");
    println!("  \"seed\": {},", seed);
    println!("  \"lines\": {},", lines.len());
    println!(
        "  \"nondeterministic_patterns\": {},",
        nondeterministic_count
    );
    println!("  \"is_deterministic\": {},", is_deterministic);
    println!("  \"mock_externals\": {},", mock_externals);
    println!("  \"verify\": {}", verify);
    println!("}}");
}

pub(crate) fn simulate_trace(input: &Path, seed: u64, lines: &[&str], is_deterministic: bool) {
    println!("# Simulation Trace");
    println!("# Script: {}", input.display());
    println!("# Seed: {}", seed);
    println!("# Timestamp: simulated");
    println!("# Note: script not executed; lines were scanned for non-deterministic patterns");
    println!();
    for (i, line) in lines.iter().enumerate() {
        if !line.trim().is_empty() && !line.trim().starts_with('#') {
            println!("[{:04}] SCAN: {}", i + 1, line.trim());
        }
    }
    println!();
    println!(
        "# Result: {} (scan only; script not executed)",
        if is_deterministic {
            "DETERMINISTIC"
        } else {
            "NON-DETERMINISTIC"
        }
    );
}
