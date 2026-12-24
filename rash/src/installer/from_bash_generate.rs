/// Lines of the script that deserve a look
fn generate_warnings(script: &str) -> Vec<String> {
    let mut warnings = Vec::new();
    for line in commands(script) {
        if line.starts_with("sudo ") {
            warnings.push(format!("Sudo command may need manual review: {line}"));
        }
        let mut words = line.split(|c: char| c.is_whitespace() || ";&|(".contains(c));
        if words.any(|word| word == "read" || word == "select") {
            warnings.push(format!("`installer run` gives the script no input: {line}"));
        }
        if line.contains("eval") {
            warnings.push(format!("eval usage detected - potential security risk: {line}"));
        }
        if line.contains("$RANDOM") || line.contains("$$") {
            warnings.push(format!("Non-deterministic pattern detected: {line}"));
        }
    }
    warnings
}

/// Convert a bash script file to installer project
pub fn convert_file_to_project(input: &Path, output_dir: &Path) -> Result<ConversionResult> {
    // Read the bash script
    let script = std::fs::read_to_string(input).map_err(|e| {
        Error::Io(std::io::Error::new(
            e.kind(),
            format!("Failed to read {}: {}", input.display(), e),
        ))
    })?;

    // Get project name from output directory
    let name = output_dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("converted-installer");

    // Convert the script
    let result = convert_bash_to_installer(&script, name)?;

    let mut files = vec![("installer.toml", result.installer_toml.as_str())];
    let templates = result.templates.iter();
    files.extend(templates.map(|file| (file.name.as_str(), file.content.as_str())));

    // #1417: as in `init` (#762), refuse before anything is created or written
    for (name, content) in &files {
        let path = output_dir.join(name);
        let old = std::fs::read_to_string(&path).ok();
        if path.symlink_metadata().is_ok() && old.as_deref() != Some(*content) {
            return Err(Error::Validation(format!(
                "{} already exists: refusing to overwrite it, use --output to name another folder",
                path.display()
            )));
        }
    }

    // Create output directory structure
    std::fs::create_dir_all(output_dir).map_err(|e| {
        Error::Io(std::io::Error::new(
            e.kind(),
            format!("Failed to create output directory: {}", e),
        ))
    })?;

    std::fs::create_dir_all(output_dir.join("templates")).map_err(|e| {
        Error::Io(std::io::Error::new(
            e.kind(),
            format!("Failed to create templates directory: {}", e),
        ))
    })?;

    std::fs::create_dir_all(output_dir.join("tests")).map_err(|e| {
        Error::Io(std::io::Error::new(
            e.kind(),
            format!("Failed to create tests directory: {}", e),
        ))
    })?;

    for (name, content) in files {
        std::fs::write(output_dir.join(name), content).map_err(|e| {
            Error::Io(std::io::Error::new(
                e.kind(),
                format!("Failed to write {name}: {e}"),
            ))
        })?;
    }

    Ok(result)
}

#[cfg(test)]
#[path = "from_bash_tests_installer_11.rs"]
mod tests_extracted;
