use crate::cli::args::InstallerGraphFormat;
use crate::models::{Error, Result};
use std::path::Path;

// ============================================================================
// INSTALLER TEST, LOCK, AND GRAPH COMMANDS
// Extracted from installer_commands.rs for module size compliance
// ============================================================================

/// Validates `installer.toml`, and refuses what `installer run` would refuse.
pub(super) fn validate(path: &Path) -> Result<crate::installer::ValidationResult> {
    let result = crate::installer::validate_installer(path)?;
    let file = if path.is_dir() {
        path.join("installer.toml")
    } else {
        path.to_path_buf()
    };
    super::installer_limits::check(&std::fs::read_to_string(file)?)?;
    Ok(result)
}

pub(crate) fn installer_test_command(
    path: &Path,
    matrix: Option<&str>,
    coverage: bool,
) -> Result<()> {
    let result = validate(path)?;
    crate::cli::no_effect::warn(&[("--coverage", coverage)]);

    println!("Installer test summary:");
    println!("  Steps: {}", result.steps);
    println!("  Artifacts: {}", result.artifacts);
    println!("\u{2713} Installer specification validated, no step was run");

    match matrix {
        Some(platforms) => Err(super::installer_limits::unsupported(&format!(
            "bashrs cannot test on other platforms yet, so nothing ran on `{platforms}`. \
             To test there, start a container and use `bashrs installer run` in it."
        ))),
        None => Ok(()),
    }
}

pub(crate) fn installer_lock_command(path: &Path, update: bool, verify: bool) -> Result<()> {
    use crate::installer::{self, Lockfile};

    let result = installer::validate_installer(path)?;
    if result.artifacts > 0 {
        return Err(super::installer_limits::unsupported(
            "bashrs does not download artifacts yet, so it cannot lock them",
        ));
    }
    let lockfile_path = path.join("installer.lock");

    println!("Managing lockfile for installer at {}", path.display());
    println!();

    if verify {
        return installer_lock_verify(path, &lockfile_path, &result);
    }

    if update && !lockfile_path.exists() {
        println!("  No existing lockfile found, generating new one...");
    } else if update {
        let existing = Lockfile::load(&lockfile_path)?;
        println!("Updating lockfile...");
        println!(
            "  Existing lockfile has {} artifacts",
            existing.artifacts.len()
        );
    }

    installer_lock_generate(&lockfile_path)
}

fn installer_lock_verify(
    path: &Path,
    lockfile_path: &Path,
    result: &crate::installer::ValidationResult,
) -> Result<()> {
    use crate::installer::{HermeticContext, Lockfile, LOCKFILE_VERSION};

    if !lockfile_path.exists() {
        if result.artifacts == 0 {
            println!("\u{2713} No lockfile needed (no external artifacts)");
        } else {
            return Err(Error::Validation(format!(
                "Lockfile required but not found. Run 'bashrs installer lock {}' first.",
                path.display()
            )));
        }
        return Ok(());
    }

    let lockfile = Lockfile::load(lockfile_path)?;
    lockfile.verify()?;

    println!("Lockfile verification:");
    println!("  Version: {}", LOCKFILE_VERSION);
    println!("  Generator: {}", lockfile.generator);
    println!("  Content hash: {}", lockfile.content_hash);
    println!("  Artifacts: {}", lockfile.artifacts.len());
    println!();

    if lockfile.artifacts.len() != result.artifacts {
        println!("\u{26a0} Lockfile may be outdated:");
        println!(
            "    Lockfile has {} artifacts, spec has {}",
            lockfile.artifacts.len(),
            result.artifacts
        );
        println!(
            "    Run 'bashrs installer lock {} --update' to refresh",
            path.display()
        );
    } else {
        println!("\u{2713} Lockfile is valid and up-to-date");
    }

    let context = HermeticContext::from_lockfile(lockfile)?;
    println!("  SOURCE_DATE_EPOCH: {}", context.source_date_epoch());

    Ok(())
}

fn installer_lock_generate(lockfile_path: &Path) -> Result<()> {
    use crate::installer::{Lockfile, LockfileEnvironment};

    let epoch = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let mut lockfile = Lockfile::new();
    lockfile.environment = LockfileEnvironment::deterministic(epoch);
    lockfile.finalize();
    lockfile.save(lockfile_path)?;
    println!("\u{2713} No external artifacts to lock");
    println!("  Created: {}", lockfile_path.display());
    println!("  SOURCE_DATE_EPOCH: {epoch}");
    Ok(())
}

pub(crate) fn installer_graph_command(path: &Path, format: InstallerGraphFormat) -> Result<()> {
    use crate::installer::{format_execution_plan, InstallerGraph, InstallerSpec};

    // Find installer.toml
    let installer_toml = if path.is_dir() {
        path.join("installer.toml")
    } else {
        path.to_path_buf()
    };

    // Parse spec and build graph
    let content = std::fs::read_to_string(&installer_toml).map_err(|e| {
        Error::Io(std::io::Error::new(
            e.kind(),
            format!("Failed to read installer.toml: {}", e),
        ))
    })?;
    let spec = InstallerSpec::parse(&content)?;
    let graph = InstallerGraph::from_spec(&spec)?;

    match format {
        InstallerGraphFormat::Mermaid => {
            println!("{}", graph.to_mermaid());
        }
        InstallerGraphFormat::Dot => {
            println!("{}", graph.to_dot());
        }
        InstallerGraphFormat::Json => {
            // Generate JSON with execution plan
            let plan = graph.create_plan();
            let json_output = serde_json::json!({
                "nodes": graph.nodes().iter().map(|n| {
                    serde_json::json!({
                        "id": n.id,
                        "name": n.name,
                        "estimated_duration_secs": n.estimated_duration_secs,
                        "capabilities": n.capabilities,
                        "exclusive_resource": n.exclusive_resource,
                    })
                }).collect::<Vec<_>>(),
                "execution_plan": {
                    "waves": plan.waves.iter().map(|w| {
                        serde_json::json!({
                            "wave_number": w.wave_number,
                            "step_ids": w.step_ids,
                            "is_sequential": w.is_sequential,
                            "sequential_reason": w.sequential_reason,
                            "estimated_duration_secs": w.estimated_duration_secs,
                        })
                    }).collect::<Vec<_>>(),
                    "total_duration_parallel_secs": plan.total_duration_parallel_secs,
                    "total_duration_sequential_secs": plan.total_duration_sequential_secs,
                    "speedup_percent": plan.speedup_percent,
                }
            });
            println!(
                "{}",
                serde_json::to_string_pretty(&json_output).unwrap_or_default()
            );
        }
    }

    // Print execution plan summary for non-JSON formats. #755: it goes to stderr, so the dot or
    // mermaid text on stdout is the graph alone.
    if !matches!(format, InstallerGraphFormat::Json) {
        eprintln!();
        let plan = graph.create_plan();
        eprintln!("{}", format_execution_plan(&plan, 4));
        eprintln!(
            "note: this plan shows what could run at the same time, with assumed times. \
             `installer run` runs one step after the other, in the order of the file"
        );
    }

    Ok(())
}

pub(crate) fn installer_resume_command(path: &Path) -> Result<()> {
    crate::installer::validate_installer(path)?;
    Err(super::installer_limits::unsupported(
        "bashrs cannot resume an installer yet. `bashrs installer run` starts with the first step",
    ))
}
