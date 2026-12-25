use crate::models::{Error, Result};
use std::fs;
use std::path::{Path, PathBuf};

pub(crate) fn format_command(
    inputs: &[PathBuf],
    check: bool,
    dry_run: bool,
    output: Option<&Path>,
) -> Result<()> {
    // Refuse before reading any input: every input would write the same output
    // path, so the last file overwrites the others (paiml/bashrs#777).
    if output.is_some() && inputs.len() > 1 {
        return Err(Error::Validation(
            "-o/--output supports a single input file; format each file separately".to_string(),
        ));
    }

    let mut all_formatted = true;

    for input_path in inputs {
        format_check_input_file(input_path)?;
        let (config, config_path) = format_load_config(input_path)?;
        let config_dir = config_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        if format_should_ignore(&config, input_path, config_dir) {
            eprintln!(
                "note: {} is left as it is: `ignore_patterns` in {}",
                input_path.display(),
                config_path.display()
            );
            continue;
        }
        let source = fs::read_to_string(input_path).map_err(|e| {
            Error::Internal(format!("Failed to read {}: {}", input_path.display(), e))
        })?;
        let formatted = crate::bash_quality::Formatter::with_config(config)
            .format_source(&source)
            .map_err(|e| Error::CommandFailed {
                message: format!("Failed to format {}: {}", input_path.display(), e),
            })?;

        if check {
            if !format_check_file(input_path, &source, &formatted) {
                all_formatted = false;
            }
        } else if dry_run {
            format_dry_run_file(input_path, &source, &formatted);
        } else {
            format_apply_file(input_path, &source, &formatted, output)?;
        }
    }

    if check && !all_formatted {
        return Err(Error::CommandFailed {
            message: "Files are not properly formatted. Run without --check to fix.".to_string(),
        });
    }

    Ok(())
}

fn format_check_input_file(input_path: &Path) -> Result<()> {
    let meta = fs::metadata(input_path)
        .map_err(|e| Error::Internal(format!("Failed to read {}: {}", input_path.display(), e)))?;
    if meta.is_dir() {
        return Err(Error::Internal(format!(
            "Failed to read {}: Is a directory",
            input_path.display()
        )));
    }
    Ok(())
}

fn format_should_ignore(
    config: &crate::bash_quality::FormatterConfig,
    input_path: &Path,
    config_dir: &Path,
) -> bool {
    if config.ignore_patterns.is_empty() {
        return false;
    }
    let Ok(canon_in) = fs::canonicalize(input_path) else {
        return input_path
            .file_name()
            .is_some_and(|n| config.should_ignore_basename(&n.to_string_lossy()));
    };
    if let Some(rel) = fs::canonicalize(config_dir)
        .ok()
        .and_then(|dir| canon_in.strip_prefix(dir).ok())
    {
        return config.should_ignore(&rel.to_string_lossy());
    }
    canon_in
        .file_name()
        .is_some_and(|n| config.should_ignore_basename(&n.to_string_lossy()))
}

/// Issue #778: a config file that exists but does not load is an error that names the file.
/// A missing file still means the default settings.
fn format_load_config(
    input_path: &Path,
) -> Result<(crate::bash_quality::FormatterConfig, PathBuf)> {
    use crate::bash_quality::FormatterConfig;

    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(parent) = input_path.parent() {
        candidates.push(parent.join(".bashrs-fmt.toml"));
    }
    candidates.push(PathBuf::from(".bashrs-fmt.toml"));

    for path in candidates {
        if path.exists() {
            let config = FormatterConfig::from_file(&path).map_err(|e| {
                Error::Internal(format!("Invalid config {}: {}", path.display(), e))
            })?;
            if let Some(reason) = config.invalid_ignore_pattern() {
                return Err(Error::Internal(format!(
                    "Invalid config {}: {reason}",
                    path.display()
                )));
            }
            format_note_unused_settings(&path);
            return Ok((config, path));
        }
    }
    Ok((
        FormatterConfig::default(),
        PathBuf::from(".bashrs-fmt.toml"),
    ))
}

/// `format` changes the layout only (#1358), so say which settings do nothing.
fn format_note_unused_settings(path: &Path) {
    let text = fs::read_to_string(path).unwrap_or_default();
    for name in crate::bash_quality::FormatterConfig::unused_settings(&text) {
        eprintln!(
            "note: {}: `{name}` has no effect: `bashrs format` only changes layout. \
             `bashrs purify` quotes variables.",
            path.display()
        );
    }
}

pub(crate) fn format_check_file(input_path: &Path, source: &str, formatted: &str) -> bool {
    // Issue #776: compare bytes, so a difference in blank lines is not hidden by trim().
    if source == formatted {
        println!("✓ {} is properly formatted", input_path.display());
        true
    } else {
        println!("✗ {} is not properly formatted", input_path.display());
        false
    }
}

pub(crate) fn format_dry_run_file(input_path: &Path, source: &str, formatted: &str) {
    println!("Would format: {}", input_path.display());
    if source != formatted {
        println!("  Changes detected");
    } else {
        println!("  No changes needed");
    }
}

pub(crate) fn format_apply_file(
    input_path: &Path,
    _source: &str,
    formatted: &str,
    output: Option<&Path>,
) -> Result<()> {
    if let Some(out_path) = output {
        fs::write(out_path, formatted).map_err(|e| {
            Error::Internal(format!("Failed to write {}: {}", out_path.display(), e))
        })?;
        println!(
            "✓ Formatted {} -> {}",
            input_path.display(),
            out_path.display()
        );
    } else {
        fs::write(input_path, formatted).map_err(|e| {
            Error::Internal(format!("Failed to write {}: {}", input_path.display(), e))
        })?;
        println!("✓ Formatted {}", input_path.display());
    }
    Ok(())
}
