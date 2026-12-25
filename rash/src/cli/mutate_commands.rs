use crate::cli::args::MutateFormat;
use crate::models::{Error, Result};
use std::fs;
use std::path::Path;

/// Mutation testing for shell scripts (Popper Falsification)
pub(crate) fn mutate_command(
    input: &Path,
    config: Option<&Path>,
    format: MutateFormat,
    count: usize,
    show_survivors: bool,
    output: Option<&Path>,
) -> Result<()> {
    // #789: no mutant files are written, so refuse rather than claim they were.
    if output.is_some() {
        return Err(Error::Validation(
            "--output is not implemented: no mutant files are written".to_string(),
        ));
    }
    if !input.exists() {
        return Err(Error::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("Script not found: {}", input.display()),
        )));
    }

    if let Some(config) = config {
        fs::metadata(config).map_err(|e| {
            Error::Validation(format!("cannot read --config {}: {e}", config.display()))
        })?;
    }
    let is_human = matches!(format, MutateFormat::Human);
    crate::cli::no_effect::warn(&[
        ("--config", config.is_some()),
        ("--show-survivors", show_survivors && !is_human),
    ]);

    let content = fs::read_to_string(input)?;
    let (mutants_generated, mutant_locations) = mutate_find_mutations(&content, count);

    // #788: no mutant is run, so no kill count, rate or pass verdict is computed or printed.
    match format {
        MutateFormat::Human => mutate_human(
            input,
            config,
            mutants_generated,
            show_survivors,
            &mutant_locations,
        ),
        MutateFormat::Json => mutate_json(input, mutants_generated),
        MutateFormat::Csv => mutate_csv(input, mutants_generated),
    }

    Ok(())
}

pub(crate) fn mutate_find_mutations(
    content: &str,
    count: usize,
) -> (usize, Vec<(usize, String, String)>) {
    let mutations = [
        ("==", "!=", "Negate equality"),
        ("!=", "==", "Flip inequality"),
        ("-eq", "-ne", "Negate numeric equality"),
        ("-ne", "-eq", "Flip numeric inequality"),
        ("-lt", "-ge", "Negate less than"),
        ("-gt", "-le", "Negate greater than"),
        ("&&", "||", "Swap AND/OR"),
        ("||", "&&", "Swap OR/AND"),
        ("true", "false", "Flip boolean"),
        ("exit 0", "exit 1", "Flip exit code"),
    ];

    let mut generated = 0;
    let mut locations = Vec::new();
    for (line_num, line) in content.lines().enumerate() {
        for (from, _to, desc) in &mutations {
            if line.contains(from) && generated < count {
                locations.push((line_num + 1, desc.to_string(), from.to_string()));
                generated += 1;
            }
        }
    }
    (generated, locations)
}

/// #788: the human report lists the matched sites as candidates. Nothing is run, so none of
/// the counts is measured and no pass or fail verdict is printed.
pub(crate) fn mutate_human(
    input: &Path,
    config: Option<&Path>,
    mutants_generated: usize,
    show_survivors: bool,
    mutant_locations: &[(usize, String, String)],
) {
    println!("╔══════════════════════════════════════════════════════════════╗");
    println!("║                    MUTATION TESTING                          ║");
    println!("╠══════════════════════════════════════════════════════════════╣");
    println!("║  Script: {:<52} ║", input.display());
    if let Some(cfg) = config {
        println!("║  Config: {:<52} ║", cfg.display());
    }
    println!("║  Mutation sites matched: {:<36} ║", mutants_generated);
    println!("║  Mutants Killed: {:<44} ║", "not measured");
    println!("║  Mutants Survived: {:<42} ║", "not measured");
    println!("║  Kill Rate: {:<49} ║", "not measured");
    println!("╠══════════════════════════════════════════════════════════════╣");
    println!("║  No mutant is run: no kill count, rate or verdict is reported ║");
    println!("╚══════════════════════════════════════════════════════════════╝");

    if show_survivors && mutants_generated > 0 {
        println!("\nCandidate mutation sites (not run):");
        for (i, (line, desc, op)) in mutant_locations.iter().enumerate() {
            println!("  {}. Line {}: {} ({})", i + 1, line, desc, op);
        }
    }
}

pub(crate) fn mutate_json(input: &Path, mutants_generated: usize) {
    // #788: the measured fields are null because no mutant is run.
    let value = serde_json::json!({
        "script": input.display().to_string(),
        "mutants_generated": mutants_generated,
        "mutants_killed": null,
        "mutants_survived": null,
        "kill_rate": null,
        "passed": null,
    });
    println!(
        "{}",
        serde_json::to_string_pretty(&value).expect("mutate JSON value always serializes")
    );
}

pub(crate) fn mutate_csv(input: &Path, mutants_generated: usize) {
    println!("script,mutants,killed,survived,kill_rate,passed");
    println!(
        "{},{},not_measured,not_measured,not_measured,not_measured",
        input.display(),
        mutants_generated
    );
}
