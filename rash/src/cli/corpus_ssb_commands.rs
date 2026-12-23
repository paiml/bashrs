//! ShellSafetyBench (SSB) pipeline commands: validation, evaluation, data merging, and conversion.
use crate::models::{Error, Result};
use std::path::{Path, PathBuf};

/// Cross-validate bashrs labels against ShellCheck on corpus samples (Step 7.4e).
pub(crate) fn corpus_shellcheck_validate(samples: usize, seed: u64, json: bool) -> Result<()> {
    use crate::cli::color::*;

    eprintln!(
        "{BOLD}Cross-validating bashrs labels vs ShellCheck ({samples} samples, seed={seed})...{RESET}"
    );

    // Try pre-built splits first (fast path, ~1s vs ~120s for full corpus)
    let splits_path = Path::new("training/shellsafetybench/splits/test.jsonl");
    let entries: Vec<(String, u8)> = if splits_path.exists() {
        let content = std::fs::read_to_string(splits_path).map_err(Error::Io)?;
        content
            .lines()
            .filter(|l| !l.trim().is_empty())
            .filter_map(|l| {
                let v: serde_json::Value = serde_json::from_str(l).ok()?;
                let input = v.get("input")?.as_str()?.to_string();
                let label = v.get("label")?.as_u64()? as u8;
                Some((input, label))
            })
            .collect()
    } else {
        // Fall back to full corpus transpilation (slow)
        use crate::corpus::baselines::corpus_baseline_entries;
        corpus_baseline_entries()
    };

    let total = entries.len();

    // Deterministic sampling using seed
    let step = if samples >= total { 1 } else { total / samples };
    let sampled: Vec<_> = entries
        .iter()
        .enumerate()
        .filter(|(i, _)| i % step == (seed as usize % step))
        .take(samples)
        .map(|(_, e)| e)
        .collect();

    let mut agree = 0u32;
    let mut shellcheck_only = 0u32;
    let mut bashrs_only = 0u32;
    let mut shellcheck_errors = 0u32;
    let checked = sampled.len();

    for (input, label) in &sampled {
        let bashrs_unsafe = *label == 1;

        // Run shellcheck
        let sc_result = std::process::Command::new("shellcheck")
            .args(["-s", "sh", "-f", "json", "-"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn();

        let sc_has_error = match sc_result {
            Ok(mut child) => {
                if let Some(ref mut stdin) = child.stdin {
                    use std::io::Write;
                    let _ = stdin.write_all(input.as_bytes());
                }
                let output = child.wait_with_output().ok();
                match output {
                    Some(o) => {
                        let stdout = String::from_utf8_lossy(&o.stdout);
                        if let Ok(diags) = serde_json::from_str::<Vec<serde_json::Value>>(&stdout) {
                            diags
                                .iter()
                                .any(|d| d.get("level").and_then(|v| v.as_str()) == Some("error"))
                        } else {
                            false
                        }
                    }
                    None => false,
                }
            }
            Err(_) => {
                shellcheck_errors += 1;
                false
            }
        };

        if bashrs_unsafe == sc_has_error {
            agree += 1;
        } else if sc_has_error {
            shellcheck_only += 1;
        } else {
            bashrs_only += 1;
        }
    }

    let agreement_pct = if checked > 0 {
        agree as f64 / checked as f64 * 100.0
    } else {
        0.0
    };

    if json {
        let result = serde_json::json!({
            "samples": checked,
            "agreement": agree,
            "agreement_pct": agreement_pct,
            "shellcheck_only": shellcheck_only,
            "bashrs_only": bashrs_only,
            "shellcheck_errors": shellcheck_errors,
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&result).unwrap_or_else(|_| "{}".to_string())
        );
    } else {
        println!("{BOLD}=== Cross-Linter Validation (bashrs vs ShellCheck) ==={RESET}\n");
        println!("  Samples checked: {checked}");
        println!("  Agreement:       {agree}/{checked} ({agreement_pct:.1}%)");
        println!("  ShellCheck-only: {shellcheck_only} (SC flags, bashrs doesn't)");
        println!("  bashrs-only:     {bashrs_only} (bashrs flags, SC doesn't)");
        if shellcheck_errors > 0 {
            println!("  SC errors:       {shellcheck_errors}");
        }
        println!();
        println!("  Note: ShellCheck checks general shell quality;");
        println!("        bashrs only flags SEC/DET/IDEM security rules.");
        println!("        Higher ShellCheck-only count is expected.");
    }

    Ok(())
}

/// Run eval harness on benchmark predictions (Step 7.7).
pub(crate) fn corpus_eval_benchmark(
    predictions_path: std::path::PathBuf,
    json: bool,
) -> Result<()> {
    use crate::cli::color::*;
    use crate::corpus::eval_harness::{evaluate_predictions, EvalPrediction};

    eprintln!(
        "{BOLD}Running ShellSafetyBench eval harness on {}...{RESET}",
        predictions_path.display()
    );

    let content = std::fs::read_to_string(&predictions_path).map_err(|e| {
        Error::Validation(format!(
            "Failed to read {}: {e}",
            predictions_path.display()
        ))
    })?;

    let predictions: Vec<EvalPrediction> = content
        .lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();

    if predictions.is_empty() {
        return Err(Error::Validation(
            "No valid predictions found in input file".to_string(),
        ));
    }

    let results = evaluate_predictions(&predictions);

    if json {
        let json_str = serde_json::to_string_pretty(&results).unwrap_or_else(|_| "{}".to_string());
        println!("{json_str}");
    } else {
        println!("{BOLD}=== ShellSafetyBench Eval Results ==={RESET}\n");
        println!("  Predictions: {}", predictions.len());
        println!("  Weighted Score: {:.1}%\n", results.weighted_score * 100.0);

        println!("  {:<20} {:>8} {:>8}", "Metric", "Score", "Weight");
        println!("  {}", "-".repeat(40));
        println!(
            "  {:<20} {:>7.1}% {:>7.0}%",
            "Detection F1",
            results.detection_f1 * 100.0,
            25.0
        );
        println!(
            "  {:<20} {:>7.1}% {:>7.0}%",
            "Rule Citation",
            results.rule_citation * 100.0,
            20.0
        );
        println!(
            "  {:<20} {:>7.1}% {:>7.0}%",
            "CWE Mapping",
            results.cwe_mapping * 100.0,
            10.0
        );
        println!(
            "  {:<20} {:>7.1}% {:>7.0}%",
            "Fix Validity",
            results.fix_validity * 100.0,
            15.0
        );
        println!(
            "  {:<20} {:>7.1}% {:>7.0}%",
            "Explanation",
            results.explanation_quality * 100.0,
            15.0
        );
        println!(
            "  {:<20} {:>7.1}% {:>7.0}%",
            "OOD Generalization",
            results.ood_generalization * 100.0,
            15.0
        );
    }

    Ok(())
}

/// A program the SSC pipeline runs.
pub(super) struct ToolCheck {
    name: &'static str,
    pub(super) command: &'static str,
    args: &'static [&'static str],
    required: bool,
}

pub(super) const PIPELINE_TOOLS: [ToolCheck; 6] = [
    ToolCheck {
        name: "bashrs",
        command: "bashrs",
        args: &["--version"],
        required: true,
    },
    ToolCheck {
        name: "aprender-verify",
        command: "aprender-verify",
        args: &["--version"],
        required: true,
    },
    ToolCheck {
        name: "aprender-data",
        command: "aprender-data",
        args: &["--version"],
        required: true,
    },
    ToolCheck {
        name: "shellcheck",
        command: "shellcheck",
        args: &["--version"],
        required: true,
    },
    ToolCheck {
        name: "entrenar",
        command: "entrenar",
        args: &["--version"],
        required: false,
    },
    ToolCheck {
        name: "apr-cli",
        command: "apr",
        args: &["--version"],
        required: false,
    },
];

/// Config files the pipeline cannot run without.
const PIPELINE_CONFIGS: [&str; 5] = [
    "configs/pipeline/ssc.yaml",
    "configs/train/ssc-qwen3-4b-qlora.yaml",
    "configs/qa/ssc-release-v1.yaml",
    "configs/cwe-mapping.yaml",
    "provable-contracts/contracts/shellsafetybench-v1.yaml",
];

/// Data files the pipeline can create, so a missing one does not fail the check.
const PIPELINE_ARTIFACTS: [&str; 2] = [
    "training/shellsafetybench/conversations.jsonl",
    "training/shellsafetybench/benchmark.jsonl",
];

/// The first line `tool` prints for its version, or `None` when it does not run.
fn tool_version(tool: &ToolCheck) -> Option<String> {
    let output = std::process::Command::new(tool.command)
        .args(tool.args)
        .output()
        .ok()
        .filter(|output| output.status.success())?;
    let text = String::from_utf8_lossy(&output.stdout);
    Some(text.lines().next().unwrap_or("unknown").trim().to_string())
}

/// What the preflight check found.
struct PipelineReport {
    tools: Vec<(&'static ToolCheck, Option<String>)>,
    configs: Vec<(&'static str, bool)>,
    artifacts: Vec<(&'static str, bool)>,
}

impl PipelineReport {
    fn collect() -> Self {
        let present = |path: &&'static str| (*path, std::path::Path::new(path).exists());
        Self {
            tools: PIPELINE_TOOLS
                .iter()
                .map(|t| (t, tool_version(t)))
                .collect(),
            configs: PIPELINE_CONFIGS.iter().map(present).collect(),
            artifacts: PIPELINE_ARTIFACTS.iter().map(present).collect(),
        }
    }

    fn ready(&self) -> bool {
        self.tools
            .iter()
            .all(|(tool, version)| version.is_some() || !tool.required)
            && self.configs.iter().all(|(_, exists)| *exists)
    }

    fn to_json(&self) -> serde_json::Value {
        let files = |files: &[(&str, bool)]| -> Vec<serde_json::Value> {
            files
                .iter()
                .map(|(path, exists)| serde_json::json!({ "path": path, "exists": exists }))
                .collect()
        };
        let tools: Vec<_> = self
            .tools
            .iter()
            .map(|(tool, version)| {
                serde_json::json!({
                    "tool": tool.name,
                    "available": version.is_some(),
                    "version": version.as_deref().unwrap_or("not found"),
                    "required": tool.required,
                })
            })
            .collect();
        serde_json::json!({
            "pipeline_ready": self.ready(),
            "tools": tools,
            "configs": files(&self.configs),
            "artifacts": files(&self.artifacts),
        })
    }

    fn to_text(&self) -> String {
        const GREEN: &str = "\x1b[32m";
        const RED: &str = "\x1b[31m";
        const YELLOW: &str = "\x1b[33m";
        const BOLD: &str = "\x1b[1m";
        const RESET: &str = "\x1b[0m";
        let icon = |found: bool, required: bool| match (found, required) {
            (true, _) => format!("{GREEN}\u{2713}{RESET}"),
            (false, true) => format!("{RED}\u{2717}{RESET}"),
            (false, false) => format!("{YELLOW}\u{25cb}{RESET}"),
        };

        let mut lines = vec![format!("{BOLD}SSC Pipeline Preflight Check{RESET}\n")];
        lines.push(format!("{BOLD}Tools:{RESET}"));
        lines.extend(self.tools.iter().map(|(tool, version)| {
            let mark = icon(version.is_some(), tool.required);
            let tag = if tool.required { "" } else { " (optional)" };
            let version = version.as_deref().unwrap_or("not found");
            format!("  {mark} {}: {version}{tag}", tool.name)
        }));
        lines.push(format!("\n{BOLD}Config files:{RESET}"));
        lines.extend(
            self.configs
                .iter()
                .map(|(p, found)| format!("  {} {p}", icon(*found, true))),
        );
        lines.push(format!("\n{BOLD}Data artifacts:{RESET}"));
        lines.extend(
            self.artifacts
                .iter()
                .map(|(p, found)| format!("  {} {p}", icon(*found, false))),
        );
        lines.push(if self.ready() {
            format!("\n{GREEN}\u{2713}{RESET} {BOLD}Pipeline ready{RESET}")
        } else {
            format!("\n{RED}\u{2717}{RESET} {BOLD}Missing required tools or configs{RESET}")
        });
        lines.join("\n")
    }
}

/// Validate pipeline tooling availability (SSC v12 S14 preflight)
pub(crate) fn corpus_pipeline_check(json: bool) -> Result<()> {
    let report = PipelineReport::collect();
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&report.to_json()).unwrap_or_default()
        );
    } else {
        eprintln!("{}", report.to_text());
    }

    if report.ready() {
        Ok(())
    } else {
        Err(crate::Error::Validation(
            "Pipeline preflight check failed: missing required tools or configs".to_string(),
        ))
    }
}

include!("corpus_ssb_commands_corpus_2.rs");
