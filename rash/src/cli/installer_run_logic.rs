use crate::installer::{artifacts, settings};
use crate::models::{Error, Result};
use std::path::Path;

// ============================================================================
// INSTALLER RUN + RESUME COMMANDS
// Extracted from installer_commands.rs for module size compliance
// ============================================================================

#[allow(clippy::fn_params_excessive_bools, clippy::too_many_arguments)]
pub(crate) fn installer_run_command(
    path: &Path,
    checkpoint_dir: Option<&Path>,
    dry_run: bool,
    diff: bool,
    trace: bool,
    trace_file: Option<&Path>,
) -> Result<()> {
    use crate::installer::{
        self, CheckpointStore, ExecutionMode, ExecutorConfig, InstallerProgress, ProgressRenderer,
        StepExecutor, TerminalRenderer,
    };

    let trace = trace || trace_file.is_some();

    // #756: accept a path to installer.toml as well as the project directory
    let (path, installer_toml) = if path.is_file() {
        let folder = path.parent().filter(|folder| *folder != Path::new(""));
        (folder.unwrap_or_else(|| Path::new(".")), path.to_path_buf())
    } else {
        (path, path.join("installer.toml"))
    };

    // Phase 1: Validate and parse installer spec
    let result = installer::validate_installer(&installer_toml)?;
    let spec_content = std::fs::read_to_string(&installer_toml).map_err(|e| {
        Error::Io(std::io::Error::new(
            e.kind(),
            format!("Failed to read installer.toml: {}", e),
        ))
    })?;
    let spec = super::installer_limits::check(&spec_content)?;

    // Phase 2: Handle early-exit modes (diff preview, dry-run)
    if diff {
        installer_print_diff_preview(&result);
        return Ok(());
    }
    if dry_run {
        installer_print_dry_run(&result);
        return Ok(());
    }

    // The run stops here, before it changes anything, if this is the wrong system (#1419).
    settings::Host::current().check(&spec)?;
    let from_outside = |name: &str| std::env::var(name).ok();
    let environment = settings::variables(&spec.installer.environment, &from_outside)?;
    for step in &spec.step {
        let known = |name: &str| {
            environment
                .get(name)
                .cloned()
                .or_else(|| from_outside(name))
        };
        settings::variables(&step.environment, &known)?;
    }

    // Phase 3: Set up checkpoint store
    let checkpoint_path =
        checkpoint_dir.map_or_else(|| path.join(".checkpoint"), |p| p.to_path_buf());

    if !checkpoint_path.exists() {
        std::fs::create_dir_all(&checkpoint_path).map_err(|e| {
            Error::Io(std::io::Error::new(
                e.kind(),
                format!("Failed to create checkpoint directory: {}", e),
            ))
        })?;
    }

    let mut store = CheckpointStore::new(&checkpoint_path)?;
    let installer_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("installer");

    let version = &spec.installer.version;
    store.start_run(installer_name, version)?;

    // Phase 4: Set up progress tracking
    let execution_mode = ExecutionMode::Normal;
    let mut progress = InstallerProgress::new(installer_name, version)
        .with_mode(execution_mode)
        .with_trace(trace);

    for step in &spec.step {
        progress.add_step(&step.id, &step.name);
        store.add_step(&step.id)?;
    }

    // Phase 5: Set up tracing context
    let mut tracing_ctx = installer_setup_tracing(trace, trace_file, path, &spec);

    // Phase 6: Render initial progress header
    let renderer = TerminalRenderer::new();
    println!("{}", renderer.render_header(&progress));
    println!("  Installer: {}", path.display());
    println!("  Checkpoint: {}", checkpoint_path.display());
    println!("  Run ID: {}", store.current_run_id().unwrap_or("unknown"));
    println!("  Mode: {}", execution_mode.label());
    println!();

    // Phase 7: Create executor
    let executor_config = ExecutorConfig {
        dry_run,
        use_sudo: false,
        environment: environment.into_iter().collect(),
        working_dir: Some(path.display().to_string()),
        timeout_secs: 0,
    };
    let executor = StepExecutor::with_config(executor_config);

    // Phase 8: Execute steps
    let failed = installer_execute_steps(
        &spec,
        &executor,
        &checkpoint_path.join("artifacts"),
        &mut progress,
        &mut store,
        &mut tracing_ctx,
        &renderer,
    )?;

    // Phase 9: Finalize
    installer_finalize_run(&progress, &mut tracing_ctx, &renderer, trace_file, failed)
}

/// Prints how much a run would do.
fn installer_print_diff_preview(result: &crate::installer::ValidationResult) {
    println!("=== Dry-Run Diff Preview ===");
    println!();
    println!("Steps to execute: {}", result.steps);
}

/// Prints the result of the validation.
fn installer_print_dry_run(result: &crate::installer::ValidationResult) {
    println!("Dry-run mode: validating only");
    println!("  Steps: {}", result.steps);
    println!("  Artifacts: {}", result.artifacts);
    println!("\u{2713} Installer validated successfully");
}

/// Set up OpenTelemetry tracing context if tracing is enabled.
fn installer_setup_tracing(
    trace: bool,
    trace_file: Option<&Path>,
    path: &Path,
    spec: &crate::installer::InstallerSpec,
) -> Option<crate::installer::TracingContext> {
    use crate::installer::{AttributeValue, TracingContext};

    if !trace {
        return None;
    }

    let installer_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("installer");

    let mut ctx = TracingContext::new(installer_name, &spec.installer.version);
    ctx.start_root("installer_run");
    ctx.set_attribute(
        "installer.path",
        AttributeValue::string(path.display().to_string()),
    );
    let steps = spec.step.len() as i64;
    ctx.set_attribute("installer.steps", AttributeValue::int(steps));
    println!("Tracing enabled");
    println!("  Trace ID: {}", ctx.trace_id());
    if let Some(f) = trace_file {
        println!("  Trace file: {}", f.display());
    }
    println!();
    Some(ctx)
}

/// Execute all installer steps, updating progress and tracing along the way.
/// Returns the ID of the step that failed.
fn installer_execute_steps(
    spec: &crate::installer::InstallerSpec,
    executor: &crate::installer::StepExecutor,
    artifact_dir: &Path,
    progress: &mut crate::installer::InstallerProgress,
    store: &mut crate::installer::CheckpointStore,
    tracing_ctx: &mut Option<crate::installer::TracingContext>,
    renderer: &crate::installer::TerminalRenderer,
) -> Result<Option<String>> {
    let total_steps = spec.step.len();
    // The steps that failed with `on_failure.action = "continue"`
    let mut passed_over: Vec<&str> = Vec::new();

    for step in &spec.step {
        if let Some(ref mut ctx) = tracing_ctx {
            ctx.start_step_span(&step.id, &step.name);
        }

        progress.start_step(&step.id, "Executing...");
        store.start_step(&step.id)?;
        let missing = step
            .depends_on
            .iter()
            .find(|id| passed_over.contains(&id.as_str()));
        let run = match missing {
            Some(id) => failed_before(&format!("it needs step `{id}`, which failed")),
            None => match artifacts::fetch(spec, step, artifact_dir) {
                Ok(files) => executor.run_step(step, &files),
                Err(e) => failed_before(&e.to_string()),
            },
        };
        if run.attempts > 1 {
            println!("  Step '{}' ran {} times", step.id, run.attempts);
        }
        let undone = run.undone;
        let error = match run.result {
            Ok(result) if result.success => {
                installer_handle_step_success(step, &result, progress, tracing_ctx);
                None
            }
            Ok(result) => {
                installer_handle_step_failure(step, &result, tracing_ctx);
                Some(failure_reason(&result))
            }
            Err(e) => {
                println!("  \u{274c} Step '{}' error: {}", step.id, e);
                if let Some(ref mut ctx) = tracing_ctx {
                    ctx.end_span_error(&e.to_string());
                }
                Some(e.to_string())
            }
        };
        if let Some(error) = &error {
            progress.fail_step(&step.id, error);
            store.fail_step(&step.id, error)?;
        } else {
            store.complete_step(&step.id, None)?;
        }
        installer_render_step_progress(progress, renderer, &step.id, total_steps);
        if error.is_none() {
            continue;
        }
        undone.iter().for_each(|line| println!("     {line}"));
        let on_failure = step.on_failure.as_ref();
        if let Some(message) = on_failure.and_then(|on_failure| on_failure.message.as_ref()) {
            println!("     {message}");
        }
        if on_failure.is_none_or(|on_failure| on_failure.action != "continue") {
            return Ok(Some(step.id.clone()));
        }
        println!("     The run goes on: `on_failure.action` is `continue`");
        passed_over.push(&step.id);
    }
    store.complete_run()?;
    Ok(None)
}

/// A step that did not start.
fn failed_before(reason: &str) -> crate::installer::StepRun {
    crate::installer::StepRun {
        result: Err(Error::CommandFailed {
            message: reason.to_string(),
        }),
        attempts: 0,
        undone: Vec::new(),
    }
}

/// The condition that does not hold, the last line of what the step said, or its exit status.
fn failure_reason(result: &crate::installer::StepExecutionResult) -> String {
    let mut conditions = result.postcondition_results.iter();
    if let Some(condition) = conditions.find(|condition| !condition.passed) {
        return condition.details.clone();
    }
    let mut lines = result.stderr.lines().map(str::trim);
    match (lines.rfind(|line| !line.is_empty()), result.exit_code) {
        (Some(line), _) => line.to_string(),
        (None, Some(code)) => format!("exit status {code}"),
        (None, None) => "stopped by a signal".to_string(),
    }
}

/// Handle a successful step execution: update progress and tracing.
fn installer_handle_step_success(
    step: &crate::installer::Step,
    result: &crate::installer::StepExecutionResult,
    progress: &mut crate::installer::InstallerProgress,
    tracing_ctx: &mut Option<crate::installer::TracingContext>,
) {
    progress.update_step(&step.id, 100, "Completed");
    progress.complete_step(&step.id);

    if let Some(ref mut ctx) = tracing_ctx {
        ctx.end_span_ok();
    }

    if !result.stdout.trim().is_empty() {
        println!(
            "  Output: {}",
            result.stdout.trim().lines().next().unwrap_or("")
        );
    }
}

/// Handle a failed step execution: update tracing, and print diagnostics.
fn installer_handle_step_failure(
    step: &crate::installer::Step,
    result: &crate::installer::StepExecutionResult,
    tracing_ctx: &mut Option<crate::installer::TracingContext>,
) {
    if let Some(ref mut ctx) = tracing_ctx {
        ctx.end_span_error(&result.stderr);
    }

    println!("  \u{274c} Step '{}' failed:", step.id);
    if !result.stderr.is_empty() {
        for line in result.stderr.lines().take(3) {
            println!("     {}", line);
        }
    }

    for postcond in &result.postcondition_results {
        if !postcond.passed {
            println!("     Postcondition failed: {}", postcond.details);
        }
    }
}

/// Render step progress if the step info is available.
fn installer_render_step_progress(
    progress: &crate::installer::InstallerProgress,
    renderer: &crate::installer::TerminalRenderer,
    step_id: &str,
    total_steps: usize,
) {
    use crate::installer::ProgressRenderer;

    if let Some(step_info) = progress.get_step(step_id) {
        println!("{}", renderer.render_step(step_info, total_steps));
    }
}

/// Finalize the installer run: end tracing spans, render footer, export traces, report status.
fn installer_finalize_run(
    progress: &crate::installer::InstallerProgress,
    tracing_ctx: &mut Option<crate::installer::TracingContext>,
    renderer: &crate::installer::TerminalRenderer,
    trace_file: Option<&Path>,
    failed: Option<String>,
) -> Result<()> {
    use crate::installer::{generate_summary, ProgressRenderer, StepInfo, StepState};

    if let Some(ref mut ctx) = tracing_ctx {
        match &failed {
            Some(step) => ctx.end_root_error(&format!("step `{step}` failed")),
            None => ctx.end_root_ok(),
        }
    }

    println!("{}", renderer.render_footer(progress));

    let summary = generate_summary(progress);
    println!("\n{}", summary.format());

    if let Some(ref ctx) = tracing_ctx {
        let trace_summary = ctx.summary();
        println!("\n{}", trace_summary.format());

        if let Some(file_path) = trace_file {
            let trace_json = ctx.export();
            std::fs::write(file_path, &trace_json).map_err(|e| {
                Error::Io(std::io::Error::new(
                    e.kind(),
                    format!("Failed to write trace file: {}", e),
                ))
            })?;
            println!("Traces exported to: {}", file_path.display());
        }
    }

    if let Some(step) = failed {
        let message = format!("installation failed at step `{step}`");
        return Err(Error::CommandFailed { message });
    }
    let is_failed = |step: &&StepInfo| matches!(step.state, StepState::Failed { .. });
    let passed_over = progress.steps().iter().filter(is_failed);
    let passed_over: Vec<_> = passed_over.map(|step| format!("`{}`", step.id)).collect();
    if passed_over.is_empty() {
        println!("\n\u{2705} Installation completed successfully!");
    } else {
        let steps = passed_over.join(", ");
        println!("\nInstallation completed, except for {steps}");
    }
    Ok(())
}
