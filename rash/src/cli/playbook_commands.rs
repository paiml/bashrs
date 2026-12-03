use crate::cli::args::PlaybookFormat;
use crate::models::{Error, Result};
use std::fs;
use std::path::Path;

pub(crate) fn playbook_command(
    input: &Path,
    run: bool,
    format: PlaybookFormat,
    verbose: bool,
    dry_run: bool,
) -> Result<()> {
    if !input.exists() {
        return Err(Error::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("Playbook not found: {}", input.display()),
        )));
    }

    let content = fs::read_to_string(input)?;
    let (version, machine_id, initial_state) = playbook_parse_yaml(&content);

    if !content.contains("version:") && !content.contains("machine:") {
        return Err(Error::Validation(
            "Invalid playbook: missing version or machine definition".to_string(),
        ));
    }

    // bashrs#790: no step is executed, so `--run` without `--dry-run` must not report a run.
    if run && !dry_run {
        return Err(Error::Validation(
            "--run is not implemented: playbooks are only validated (no step runs)".to_string(),
        ));
    }

    match format {
        PlaybookFormat::Human => playbook_human(
            input,
            &version,
            &machine_id,
            &initial_state,
            run,
            verbose,
            dry_run,
        ),
        PlaybookFormat::Json => {
            playbook_json(input, &version, &machine_id, &initial_state, run, dry_run);
        }
        PlaybookFormat::Junit => playbook_junit(&machine_id),
    }

    Ok(())
}

pub(crate) fn playbook_parse_yaml(content: &str) -> (String, String, String) {
    let mut version = "1.0".to_string();
    let mut machine_id = "unknown".to_string();
    let mut initial_state = "start".to_string();

    for line in content.lines() {
        let line = line.trim();
        if line.starts_with("version:") {
            version = line
                .trim_start_matches("version:")
                .trim()
                .trim_matches('"')
                .to_string();
        } else if line.starts_with("id:") {
            machine_id = line
                .trim_start_matches("id:")
                .trim()
                .trim_matches('"')
                .to_string();
        } else if line.starts_with("initial:") {
            initial_state = line
                .trim_start_matches("initial:")
                .trim()
                .trim_matches('"')
                .to_string();
        }
    }

    (version, machine_id, initial_state)
}

pub(crate) fn playbook_human(
    input: &Path,
    version: &str,
    machine_id: &str,
    initial_state: &str,
    run: bool,
    verbose: bool,
    dry_run: bool,
) {
    println!("╔══════════════════════════════════════════════════════════════╗");
    println!("║                    PLAYBOOK EXECUTION                         ║");
    println!("╠══════════════════════════════════════════════════════════════╣");
    println!("║  File: {:<54} ║", input.display());
    println!("║  Version: {:<51} ║", version);
    println!("║  Machine: {:<51} ║", machine_id);
    println!("║  Initial State: {:<45} ║", initial_state);
    println!("╠══════════════════════════════════════════════════════════════╣");
    if dry_run {
        println!("║  Mode: DRY RUN (no changes will be made)                    ║");
    } else if run {
        println!("║  Mode: EXECUTE                                               ║");
    } else {
        println!("║  Mode: VALIDATE ONLY                                         ║");
    }
    println!("╚══════════════════════════════════════════════════════════════╝");
    if verbose {
        println!("\nPlaybook structure validated successfully.");
        println!("State machine: {} -> ...", initial_state);
    }
    println!("\n✓ Playbook validated successfully");
}

pub(crate) fn playbook_json(
    input: &Path,
    version: &str,
    machine_id: &str,
    initial_state: &str,
    run: bool,
    dry_run: bool,
) {
    // Built with serde_json so quotes, backslashes and control characters in the
    // path, version, machine id or state are escaped (#791).
    let doc = serde_json::json!({
        "file": input.display().to_string(),
        "version": version,
        "machine_id": machine_id,
        "initial_state": initial_state,
        "mode": if run { "execute" } else { "validate" },
        "dry_run": dry_run,
        "status": "success",
    });
    match serde_json::to_string_pretty(&doc) {
        Ok(json) => println!("{json}"),
        Err(e) => eprintln!("playbook json: {e}"),
    }
}

/// Escape a value for use inside a double-quoted XML attribute (#791).
fn xml_attr_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub(crate) fn playbook_junit(machine_id: &str) {
    println!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>");
    println!(
        "<testsuite name=\"{}\" tests=\"1\" failures=\"0\">",
        xml_attr_escape(machine_id)
    );
    println!("  <testcase name=\"playbook_validation\" time=\"0.001\"/>");
    println!("</testsuite>");
}
