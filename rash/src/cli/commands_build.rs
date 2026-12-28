fn build_command(input: &Path, output: &Path, config: Config) -> Result<()> {
    // Read input file
    let source = fs::read_to_string(input).map_err(Error::Io)?;

    // Transpile (wrap errors with source context)
    let shell_code = transpile(&source, &config).map_err(|e| with_context(e, input, &source))?;

    warn_of_unusual_commands(&source)?;

    // Write output
    fs::write(output, shell_code).map_err(Error::Io)?;

    info!("Successfully transpiled to {}", output.display());

    // Generate proof if requested
    if config.emit_proof {
        let proof_path = output.with_extension("proof");
        generate_proof(&source, &proof_path, &config)?;
        info!("Record of the build written to {}", proof_path.display());
    }

    Ok(())
}

/// #1387: `mkdir_p(dir)` is a typo or a command of the system. Only the user knows which.
fn warn_of_unusual_commands(source: &str) -> Result<()> {
    for name in crate::unusual_commands(source)? {
        eprintln!(
            "warning: `{name}` is no function of this program and no builtin of bashrs. \
             The script runs a command with this name"
        );
    }
    Ok(())
}

fn check_command(input: &Path) -> Result<()> {
    // Read input file
    let source = fs::read_to_string(input).map_err(Error::Io)?;

    // Issue #84: Detect if this is a shell script (not Rash source)
    // This prevents confusing false positives when users run `bashrs check` on .sh files
    let is_shell_script = is_shell_script_file(input, &source);

    if is_shell_script {
        // Provide helpful guidance instead of a confusing parse error
        return Err(Error::CommandFailed {
            message: format!(
                "File '{}' appears to be a shell script, not Rash source.\n\n\
                 The 'check' command is for verifying Rash (.rs) source files that will be\n\
                 transpiled to shell scripts.\n\n\
                 For linting existing shell scripts, use:\n\
                 \x1b[1m  bashrs lint {}\x1b[0m\n\n\
                 For purifying shell scripts (adding determinism/idempotency):\n\
                 \x1b[1m  bashrs purify {}\x1b[0m",
                input.display(),
                input.display(),
                input.display()
            ),
        });
    }

    // Check Rash compatibility (wrap errors with source context)
    check(&source).map_err(|e| with_context(e, input, &source))?;
    warn_of_unusual_commands(&source)?;

    info!("✓ {} is compatible with Rash", input.display());
    Ok(())
}

/// What `bashrs init` writes to `src/main.rs`. `bashrs build` makes a shell script of it.
const EXAMPLE_INSTALLER: &str = r#"// An example installer. This makes a shell script of it:
//   bashrs build src/main.rs -o install.sh
fn main() {
    let version = env_var_or("VERSION", "0.1.0");
    let prefix = env_var_or("PREFIX", "/usr/local");
    let bin = format!("{}/bin", prefix);

    println!("Installing PROJECT {} to {}", version, bin);

    if fs_exists("PROJECT") {
        mkdir(bin);
        cp("PROJECT", bin);
        println!("Installed");
    } else {
        eprintln!("There is no PROJECT in this folder");
        exit(1);
    }
}
"#;

fn init_command(path: &Path, name: Option<&str>) -> Result<()> {
    // #796: never replace an existing project file. Checked before any write. Older versions also
    // wrote `.rash.toml`, which nothing reads (#1423): it still marks a project.
    for existing in ["Cargo.toml", "src/main.rs", ".rash.toml"] {
        if path.join(existing).exists() {
            return Err(Error::Validation(format!(
                "refusing to overwrite existing {}",
                path.join(existing).display()
            )));
        }
    }

    // Create directory if it doesn't exist
    if !path.exists() {
        fs::create_dir_all(path).map_err(Error::Io)?;
    }

    let project_name = name.unwrap_or(
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("my-installer"),
    );

    // Create Cargo.toml
    let cargo_toml = format!(
        r#"[package]
name = "{project_name}"
version = "0.1.0"
edition = "2021"

[dependencies]

[[bin]]
name = "install"
path = "src/main.rs"
"#
    );

    fs::write(path.join("Cargo.toml"), cargo_toml).map_err(Error::Io)?;

    // Create src directory
    let src_dir = path.join("src");
    fs::create_dir_all(&src_dir).map_err(Error::Io)?;

    let main_rs = EXAMPLE_INSTALLER.replace("PROJECT", project_name);
    fs::write(src_dir.join("main.rs"), main_rs).map_err(Error::Io)?;

    info!("✓ Initialized Rash project '{}'", project_name);
    info!("  Run 'cd {}' to enter the project", path.display());
    info!("  Run 'bashrs build src/main.rs -o install.sh' to build");

    Ok(())
}

fn verify_command(
    rust_source: &Path,
    shell_script: &Path,
) -> Result<()> {
    // Read both files
    let rust_code = fs::read_to_string(rust_source).map_err(Error::Io)?;
    let shell_code = fs::read_to_string(shell_script).map_err(Error::Io)?;

    // Transpile Rust to shell
    let config = Config {
        strict_mode: true,
        validation_level: Some(crate::validation::ValidationLevel::Strict),
        ..Config::default()
    };

    let generated_shell = transpile(&rust_code, &config)?;

    // Compare generated vs actual
    if normalize_shell_script(&generated_shell) == normalize_shell_script(&shell_code) {
        info!("✓ Shell script matches Rust source");
        Ok(())
    } else {
        warn!("Shell script does not match Rust source");
        Err(Error::Verification("Script mismatch".to_string()))
    }
}

/// Writes which source, made with which settings, gave the script. Nothing is proven, so the list of
/// proven properties is empty (#809, #1423).
fn generate_proof(source: &str, proof_path: &Path, config: &Config) -> Result<()> {
    let record = serde_json::json!({
        "version": "1.0",
        "source_hash": blake3::hash(source.as_bytes()).to_string(),
        "verification_level": format!("{:?}", config.verify),
        "target": format!("{:?}", config.target),
        "timestamp": crate::clock::utc_rfc3339(),
        "properties": [],
    });
    fs::write(proof_path, format!("{record:#}\n")).map_err(Error::Io)
}

fn inspect_command(
    input: &str,
    format: InspectionFormat,
    output: Option<&Path>,
) -> Result<()> {
    use crate::formal::{AbstractState, ProofInspector, TinyAst};

    // Parse input - for now, we'll support JSON AST or a few predefined examples
    let ast = if input.starts_with('{') {
        // JSON input
        serde_json::from_str::<TinyAst>(input)
            .map_err(|e| Error::Internal(format!("Invalid AST JSON: {e}")))?
    } else {
        // Predefined examples or simple DSL
        match input {
            "echo-example" => TinyAst::ExecuteCommand {
                command_name: "echo".to_string(),
                args: vec!["Hello, World!".to_string()],
            },
            "bootstrap-example" => TinyAst::Sequence {
                commands: vec![
                    TinyAst::SetEnvironmentVariable {
                        name: "INSTALL_DIR".to_string(),
                        value: "/opt/rash".to_string(),
                    },
                    TinyAst::ExecuteCommand {
                        command_name: "mkdir".to_string(),
                        args: vec!["-p".to_string(), "/opt/rash/bin".to_string()],
                    },
                    TinyAst::ChangeDirectory {
                        path: "/opt/rash".to_string(),
                    },
                    TinyAst::ExecuteCommand {
                        command_name: "echo".to_string(),
                        args: vec!["Installation ready".to_string()],
                    },
                ],
            },
            _ => {
                return Err(Error::Internal(format!("Unknown example: {input}. Try 'echo-example' or 'bootstrap-example', or provide JSON AST")));
            }
        }
    };

    // Validate the AST
    if !ast.is_valid() {
        return Err(Error::Validation("Invalid AST".to_string()));
    }

    // Generate inspection report
    let mut initial_state = AbstractState::new();
    // Add common directories for testing
    initial_state.filesystem.insert(
        std::path::PathBuf::from("/opt"),
        crate::formal::FileSystemEntry::Directory,
    );

    let report = ProofInspector::inspect(&ast, initial_state);

    // Format output
    let output_content = match format {
        InspectionFormat::Markdown => ProofInspector::generate_report(&report),
        InspectionFormat::Json => serde_json::to_string_pretty(&report)
            .map_err(|e| Error::Internal(format!("JSON serialization failed: {e}")))?,
        InspectionFormat::Html => {
            // Convert markdown to HTML (simplified)
            let markdown = ProofInspector::generate_report(&report);
            format!(
                r"<!DOCTYPE html>
<html>
<head>
    <title>Formal Verification Report</title>
    <style>
        body {{ font-family: Arial, sans-serif; margin: 2em; }}
        pre {{ background: #f5f5f5; padding: 1em; border-radius: 4px; }}
        .success {{ color: green; }}
        .failure {{ color: red; }}
        .warning {{ color: orange; }}
    </style>
</head>
<body>
<pre>{}</pre>
</body>
</html>",
                markdown
                    .replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;")
            )
        }
    };

    // Write output
    match output {
        Some(path) => {
            fs::write(path, &output_content).map_err(Error::Io)?;
            info!("Inspection report written to {}", path.display());
        }
        None => {
            println!("{output_content}");
        }
    }

    Ok(())
}

fn handle_compile(
    rust_source: &Path,
    output: &Path,
    config: &Config,
) -> Result<()> {
    use crate::compiler::create_self_extracting_script;

    info!(
        "Compiling {} to {}",
        rust_source.display(),
        output.display()
    );

    // Read and transpile the source
    let source = fs::read_to_string(rust_source).map_err(Error::Io)?;
    let shell_code = transpile(&source, config)?;

    let output_str = output
        .to_str()
        .ok_or_else(|| Error::Validation("Output path contains invalid UTF-8".to_string()))?;
    create_self_extracting_script(&shell_code, output_str)?;
    info!("Created self-extracting script at {}", output.display());

    Ok(())
}

fn handle_repl_command() -> Result<()> {
    use crate::repl::{run_repl, ReplConfig};

    run_repl(ReplConfig::default()).map_err(|e| Error::Internal(format!("REPL error: {e}")))
}
