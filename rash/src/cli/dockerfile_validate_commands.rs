use crate::cli::args::{LintProfileArg, ReportFormat};
use crate::models::{Error, Result};
use std::fs;
use std::path::Path;
use tracing::info;

// ---------------------------------------------------------------------------
// dockerfile_full_validate_command
// ---------------------------------------------------------------------------

/// What the checks found (#1423).
struct Findings {
    errors: usize,
    warnings: usize,
    within_size: bool,
}

impl Findings {
    /// Errors, and a size over the limit, fail the validation. With `--strict`, warnings do too.
    fn passed(&self, strict: bool) -> bool {
        self.errors == 0 && self.within_size && (!strict || self.warnings == 0)
    }
}

fn count(result: &crate::linter::LintResult, severity: crate::linter::Severity) -> usize {
    let found = result.diagnostics.iter();
    found.filter(|d| d.severity == severity).count()
}

pub(crate) fn dockerfile_full_validate_command(
    input: &Path,
    profile: Option<LintProfileArg>,
    size_check: bool,
    graded: bool,
    runtime: bool,
    strict: bool,
    format: ReportFormat,
) -> Result<()> {
    use crate::linter::docker_profiler::PlatformProfile;
    use crate::linter::rules::LintProfile;

    info!("Full validation of {}", input.display());
    crate::cli::no_effect::warn(&[
        ("--graded", graded),
        ("--runtime", runtime),
        (
            "--profile dev-container",
            matches!(profile, Some(LintProfileArg::DevContainer)),
        ),
    ]);

    let source = fs::read_to_string(input).map_err(Error::Io)?;

    let lint_profile = match profile {
        Some(LintProfileArg::Coursera) => LintProfile::Coursera,
        Some(LintProfileArg::DevContainer) => LintProfile::DevContainer,
        _ => LintProfile::Standard,
    };

    let platform_profile = match profile {
        Some(LintProfileArg::Coursera) => PlatformProfile::Coursera,
        _ => PlatformProfile::Standard,
    };

    let found = match format {
        ReportFormat::Human => dockerfile_full_validate_human(
            &source,
            lint_profile,
            platform_profile,
            size_check,
            strict,
        ),
        ReportFormat::Json => dockerfile_full_validate_json(
            input,
            &source,
            lint_profile,
            platform_profile,
            size_check,
            strict,
        ),
        ReportFormat::Markdown => dockerfile_full_validate_markdown(
            input,
            &source,
            lint_profile,
            platform_profile,
            size_check,
            strict,
        ),
    };
    if strict && !found.passed(strict) {
        return Err(Error::Validation("Full validation failed".to_string()));
    }
    Ok(())
}

fn dockerfile_full_validate_human(
    source: &str,
    lint_profile: crate::linter::rules::LintProfile,
    platform_profile: crate::linter::docker_profiler::PlatformProfile,
    size_check: bool,
    strict: bool,
) -> Findings {
    println!("Full Dockerfile Validation");
    println!("==========================\n");

    let (errors, warnings) = dockerfile_validate_lint_step(source, lint_profile);
    let found = Findings {
        errors,
        warnings,
        within_size: !size_check || dockerfile_validate_size_step(source, platform_profile),
    };
    dockerfile_validate_summary(&found, lint_profile, strict);
    found
}

fn dockerfile_validate_lint_step(
    source: &str,
    lint_profile: crate::linter::rules::LintProfile,
) -> (usize, usize) {
    use crate::linter::rules::lint_dockerfile_with_profile;

    println!("1. Linting Dockerfile...");
    let lint_result = lint_dockerfile_with_profile(source, lint_profile);
    let error_count = count(&lint_result, crate::linter::Severity::Error);
    let warning_count = count(&lint_result, crate::linter::Severity::Warning);

    if error_count == 0 && warning_count == 0 {
        println!("   \u{2713} No lint issues found\n");
        return (0, 0);
    }

    println!("   {} errors, {} warnings\n", error_count, warning_count);
    for diag in &lint_result.diagnostics {
        let icon = match diag.severity {
            crate::linter::Severity::Error => "\u{2717}",
            crate::linter::Severity::Warning => "\u{26a0}",
            _ => "\u{2139}",
        };
        println!(
            "   {} [{}] Line {}: {}",
            icon, diag.code, diag.span.start_line, diag.message
        );
    }
    println!();
    (error_count, warning_count)
}

fn dockerfile_validate_size_step(
    source: &str,
    platform_profile: crate::linter::docker_profiler::PlatformProfile,
) -> bool {
    use crate::linter::docker_profiler::estimate_size;

    println!("2. Checking image size...");
    let estimate = estimate_size(source);
    let size_gb = estimate.total_estimated as f64 / 1_000_000_000.0;
    let limit_gb = platform_profile.max_size_bytes() as f64 / 1_000_000_000.0;

    let passed = estimate.total_estimated < platform_profile.max_size_bytes();
    if passed {
        println!(
            "   \u{2713} Size OK: {:.2}GB (limit: {:.2}GB)\n",
            size_gb, limit_gb
        );
    } else {
        println!(
            "   \u{2717} Size exceeds limit: {:.2}GB > {:.2}GB\n",
            size_gb, limit_gb
        );
    }
    for pattern in &estimate.bloat_patterns {
        println!("   - {}: {}", pattern.code, pattern.description);
    }
    if !estimate.bloat_patterns.is_empty() {
        println!();
    }
    passed
}

fn dockerfile_validate_summary(
    found: &Findings,
    lint_profile: crate::linter::rules::LintProfile,
    strict: bool,
) {
    println!("Validation Result:");
    if !found.passed(strict) {
        println!("\u{2717} Validation failed - see issues above");
    } else if found.warnings > 0 {
        println!(
            "\u{26a0} No errors, {} warning(s): `--strict` fails on them",
            found.warnings
        );
    } else {
        println!("\u{2713} All checks passed");
        if lint_profile == crate::linter::rules::LintProfile::Coursera {
            println!("\u{2713} Ready for Coursera Labs upload");
        }
    }
}

fn dockerfile_full_validate_json(
    input: &Path,
    source: &str,
    lint_profile: crate::linter::rules::LintProfile,
    platform_profile: crate::linter::docker_profiler::PlatformProfile,
    size_check: bool,
    strict: bool,
) -> Findings {
    use crate::linter::docker_profiler::estimate_size;
    use crate::linter::rules::lint_dockerfile_with_profile;

    let lint_result = lint_dockerfile_with_profile(source, lint_profile);
    let estimate = estimate_size(source);
    let within_limit = estimate.total_estimated < platform_profile.max_size_bytes();
    // #799: same verdict as the human and markdown reports. A size failure counts only
    // when the size check was asked for.
    let found = Findings {
        errors: count(&lint_result, crate::linter::Severity::Error),
        warnings: count(&lint_result, crate::linter::Severity::Warning),
        within_size: !size_check || within_limit,
    };

    let json = serde_json::json!({
        "file": input.display().to_string(),
        "profile": format!("{:?}", lint_profile),
        "lint": {
            "errors": found.errors,
            "warnings": found.warnings,
            "diagnostics": lint_result.diagnostics.iter().map(|d| {
                serde_json::json!({
                    "code": d.code,
                    "severity": format!("{:?}", d.severity),
                    "message": d.message,
                    "line": d.span.start_line
                })
            }).collect::<Vec<_>>()
        },
        "size": {
            "estimated_bytes": estimate.total_estimated,
            "estimated_gb": estimate.total_estimated as f64 / 1_000_000_000.0,
            "limit_bytes": platform_profile.max_size_bytes(),
            "within_limit": within_limit,
            "bloat_patterns": estimate.bloat_patterns.len()
        },
        "passed": found.passed(strict)
    });
    println!(
        "{}",
        serde_json::to_string_pretty(&json).unwrap_or_default()
    );
    found
}

fn dockerfile_full_validate_markdown(
    input: &Path,
    source: &str,
    lint_profile: crate::linter::rules::LintProfile,
    platform_profile: crate::linter::docker_profiler::PlatformProfile,
    size_check: bool,
    strict: bool,
) -> Findings {
    use crate::linter::docker_profiler::estimate_size;
    use crate::linter::rules::lint_dockerfile_with_profile;

    println!("# Full Dockerfile Validation\n");
    println!("**File**: {}\n", input.display());

    let lint_result = lint_dockerfile_with_profile(source, lint_profile);
    let mut found = Findings {
        errors: count(&lint_result, crate::linter::Severity::Error),
        warnings: count(&lint_result, crate::linter::Severity::Warning),
        within_size: true,
    };

    println!("## Lint Results\n");
    println!("- **Errors**: {}", found.errors);
    println!("- **Warnings**: {}\n", found.warnings);

    if size_check {
        let estimate = estimate_size(source);
        found.within_size = estimate.total_estimated < platform_profile.max_size_bytes();
        println!("## Size Analysis\n");
        println!(
            "- **Estimated size**: {:.2}GB\n",
            estimate.total_estimated as f64 / 1_000_000_000.0
        );
    }

    println!("## Result\n");
    if found.passed(strict) {
        println!("\u{2713} **PASSED**");
    } else {
        println!("\u{2717} **FAILED**");
    }
    found
}
