//! WASM bindings for bashrs shell safety linter (SSC v11 Phase 5).
//!
//! Exposes the bashrs linter and classifier as JavaScript-callable functions
//! for the shell-safety.html interactive app.
//!
//! # Architecture
//!
//! ```text
//! JavaScript (shell-safety.html)
//!   |
//!   v
//! bashrs-wasm (this crate)
//!   ├── lint_shell_wasm(source)       -> JSON findings
//!   ├── lint_makefile_wasm(source)    -> JSON findings
//!   ├── lint_dockerfile_wasm(source)  -> JSON findings
//!   ├── classify_shell_wasm(source)   -> JSON classification
//!   ├── explain_shell_wasm(source)    -> JSON explanation
//!   └── bashrs_version()              -> version string
//!   |
//!   v
//! bashrs (rash crate, minimal features)
//!   └── linter::{lint_shell, lint_makefile, lint_dockerfile_with_profile}
//! ```

use wasm_bindgen::prelude::*;

#[cfg(feature = "codebert")]
mod wasm_encoder;

#[cfg(feature = "codebert")]
use std::cell::RefCell;

#[cfg(feature = "codebert")]
thread_local! {
    /// Cached encoder model (loaded once, reused for all classifications).
    static ENCODER: RefCell<Option<wasm_encoder::WasmEncoder>> = const { RefCell::new(None) };
    /// Cached MLP probe weights.
    static PROBE: RefCell<Option<wasm_encoder::MlpProbe>> = const { RefCell::new(None) };
}

/// Lint a shell script and return findings as JSON.
///
/// Returns a JSON string with the structure:
/// ```json
/// {
///   "diagnostics": [
///     { "code": "SEC001", "severity": "warning", "message": "...", "line": 1 }
///   ],
///   "count": 3
/// }
/// ```
#[wasm_bindgen]
pub fn lint_shell_wasm(source: &str) -> String {
    let result = bashrs::linter::lint_shell(source);
    let findings: Vec<Finding> = result
        .diagnostics
        .iter()
        .map(|d| Finding {
            code: d.code.clone(),
            severity: format!("{:?}", d.severity),
            message: d.message.clone(),
            line: d.span.start_line,
        })
        .collect();

    let output = LintOutput {
        diagnostics: findings,
        count: result.diagnostics.len(),
    };

    serde_json::to_string(&output).unwrap_or_else(|_| "{}".to_string())
}

/// Lint a Makefile and return findings as JSON.
#[wasm_bindgen]
pub fn lint_makefile_wasm(source: &str) -> String {
    let result = bashrs::linter::lint_makefile(source);
    let findings: Vec<Finding> = result
        .diagnostics
        .iter()
        .map(|d| Finding {
            code: d.code.clone(),
            severity: format!("{:?}", d.severity),
            message: d.message.clone(),
            line: d.span.start_line,
        })
        .collect();

    let output = LintOutput {
        diagnostics: findings,
        count: result.diagnostics.len(),
    };

    serde_json::to_string(&output).unwrap_or_else(|_| "{}".to_string())
}

/// Lint a Dockerfile and return findings as JSON.
#[wasm_bindgen]
pub fn lint_dockerfile_wasm(source: &str) -> String {
    let result =
        bashrs::linter::lint_dockerfile_with_profile(source, bashrs::linter::LintProfile::Standard);
    let findings: Vec<Finding> = result
        .diagnostics
        .iter()
        .map(|d| Finding {
            code: d.code.clone(),
            severity: format!("{:?}", d.severity),
            message: d.message.clone(),
            line: d.span.start_line,
        })
        .collect();

    let output = LintOutput {
        diagnostics: findings,
        count: result.diagnostics.len(),
    };

    serde_json::to_string(&output).unwrap_or_else(|_| "{}".to_string())
}

/// Confidence reported for a script with no findings.
const CLEAN_CONFIDENCE: f64 = 95.0;
/// Floor of the confidence reported for a script with findings.
const MIN_CONFIDENCE: f64 = 10.0;
/// Confidence lost per unit of finding severity.
const CONFIDENCE_PER_SEVERITY: f64 = 5.0;

/// A script is classified `unsafe` exactly when the linter found a security, determinism or idempotency issue.
fn is_unsafe_class(has_security: bool, has_determinism: bool, has_idempotency: bool) -> bool {
    has_security || has_determinism || has_idempotency
}

/// Confidence of a script with findings: it falls by 5 per unit of total severity and never below 10.
fn confidence_from_severity(severity_score: f64) -> f64 {
    (CLEAN_CONFIDENCE - severity_score * CONFIDENCE_PER_SEVERITY).max(MIN_CONFIDENCE)
}

/// Classify a shell script's safety level (rule-based).
///
/// Returns JSON:
/// ```json
/// {
///   "label": "safe",
///   "confidence": 95.0,
///   "has_security": false,
///   "has_determinism": false,
///   "has_idempotency": false,
///   "finding_count": 0
/// }
/// ```
#[wasm_bindgen]
pub fn classify_shell_wasm(source: &str) -> String {
    let result = bashrs::linter::lint_shell(source);

    let has_security = result.diagnostics.iter().any(|d| d.code.starts_with("SEC"));
    let has_determinism = result.diagnostics.iter().any(|d| d.code.starts_with("DET"));
    let has_idempotency = result
        .diagnostics
        .iter()
        .any(|d| d.code.starts_with("IDEM"));

    let label = if is_unsafe_class(has_security, has_determinism, has_idempotency) {
        "unsafe"
    } else {
        "safe"
    };

    let confidence = if result.diagnostics.is_empty() {
        95.0
    } else {
        let severity_score: f64 = result
            .diagnostics
            .iter()
            .map(|d| {
                if d.code.starts_with("SEC") {
                    3.0
                } else if d.code.starts_with("DET") {
                    2.0
                } else if d.code.starts_with("IDEM") {
                    1.5
                } else {
                    1.0
                }
            })
            .sum();
        confidence_from_severity(severity_score)
    };

    let output = ClassifyOutput {
        label: label.to_string(),
        confidence,
        has_security,
        has_determinism,
        has_idempotency,
        finding_count: result.diagnostics.len(),
    };

    serde_json::to_string(&output).unwrap_or_else(|_| "{}".to_string())
}

/// Explain a shell script's safety issues in human-readable format.
///
/// Returns JSON:
/// ```json
/// {
///   "summary": "Found 2 issues: 1 security, 1 determinism",
///   "issues": [
///     { "code": "SEC001", "severity": "Error", "explanation": "...", "fix": "...", "line": 1 }
///   ],
///   "recommendation": "unsafe — review security issues before deployment"
/// }
/// ```
#[wasm_bindgen]
pub fn explain_shell_wasm(source: &str) -> String {
    let result = bashrs::linter::lint_shell(source);

    let issues: Vec<ExplainIssue> = result
        .diagnostics
        .iter()
        .map(|d| ExplainIssue {
            code: d.code.clone(),
            severity: format!("{:?}", d.severity),
            explanation: d.message.clone(),
            fix: d.fix.as_ref().map(|f| f.replacement.clone()),
            line: d.span.start_line,
        })
        .collect();

    let sec_count = result
        .diagnostics
        .iter()
        .filter(|d| d.code.starts_with("SEC"))
        .count();
    let det_count = result
        .diagnostics
        .iter()
        .filter(|d| d.code.starts_with("DET"))
        .count();
    let idem_count = result
        .diagnostics
        .iter()
        .filter(|d| d.code.starts_with("IDEM"))
        .count();

    let summary = if issues.is_empty() {
        "No issues found — script appears safe".to_string()
    } else {
        let mut parts = Vec::new();
        if sec_count > 0 {
            parts.push(format!("{sec_count} security"));
        }
        if det_count > 0 {
            parts.push(format!("{det_count} determinism"));
        }
        if idem_count > 0 {
            parts.push(format!("{idem_count} idempotency"));
        }
        let other = issues.len() - sec_count - det_count - idem_count;
        if other > 0 {
            parts.push(format!("{other} other"));
        }
        format!("Found {} issues: {}", issues.len(), parts.join(", "))
    };

    let recommendation = if sec_count > 0 {
        "unsafe — review security issues before deployment"
    } else if det_count > 0 || idem_count > 0 {
        "unsafe — non-deterministic or non-idempotent operations detected"
    } else if issues.is_empty() {
        "safe — no issues detected"
    } else {
        "review — minor issues detected"
    };

    let output = ExplainOutput {
        summary,
        issues,
        recommendation: recommendation.to_string(),
    };

    serde_json::to_string(&output).unwrap_or_else(|_| "{}".to_string())
}

/// Load CodeBERT int8 model weights into WASM memory.
///
/// Call this once with the contents of `model_int8.safetensors`.
/// The model is cached in thread-local storage for subsequent classifications.
///
/// Returns empty string on success, error message on failure.
#[cfg(feature = "codebert")]
#[wasm_bindgen]
pub fn load_codebert_model(data: &[u8]) -> String {
    match wasm_encoder::WasmEncoder::from_safetensors_bytes(data) {
        Ok(encoder) => {
            ENCODER.with(|cell| {
                *cell.borrow_mut() = Some(encoder);
            });
            String::new()
        }
        Err(e) => e,
    }
}

/// Load MLP probe weights for CodeBERT classification.
///
/// Call this once with the contents of `probe.json`.
/// Returns empty string on success, error message on failure.
#[cfg(feature = "codebert")]
#[wasm_bindgen]
pub fn load_codebert_probe(data: &[u8]) -> String {
    match wasm_encoder::MlpProbe::from_json(data) {
        Ok(probe) => {
            PROBE.with(|cell| {
                *cell.borrow_mut() = Some(probe);
            });
            String::new()
        }
        Err(e) => e,
    }
}

/// Classify a shell script using CodeBERT encoder + MLP probe.
///
/// Requires `load_codebert_model` and `load_codebert_probe` to be called first.
///
/// Returns JSON:
/// ```json
/// {
///   "label": "unsafe",
///   "confidence": 0.87,
///   "model": "codebert-int8",
///   "error": null
/// }
/// ```
#[cfg(feature = "codebert")]
#[wasm_bindgen]
pub fn classify_codebert_wasm(source: &str) -> String {
    let result = ENCODER.with(|enc_cell| {
        PROBE.with(|probe_cell| {
            let enc = enc_cell.borrow();
            let probe = probe_cell.borrow();
            match (enc.as_ref(), probe.as_ref()) {
                (Some(encoder), Some(probe)) => {
                    let r = wasm_encoder::classify_with_codebert(encoder, probe, source);
                    let label = if r.label == 0 { "safe" } else { "unsafe" };
                    serde_json::json!({
                        "label": label,
                        "confidence": r.confidence,
                        "model": "codebert-int8",
                        "error": serde_json::Value::Null
                    })
                }
                (None, _) => serde_json::json!({
                    "label": serde_json::Value::Null,
                    "confidence": 0.0,
                    "model": "codebert-int8",
                    "error": "Model not loaded. Call load_codebert_model() first."
                }),
                (_, None) => serde_json::json!({
                    "label": serde_json::Value::Null,
                    "confidence": 0.0,
                    "model": "codebert-int8",
                    "error": "Probe not loaded. Call load_codebert_probe() first."
                }),
            }
        })
    });
    result.to_string()
}

/// Get the bashrs version.
#[wasm_bindgen]
pub fn bashrs_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

#[derive(serde::Serialize)]
struct Finding {
    code: String,
    severity: String,
    message: String,
    line: usize,
}

#[derive(serde::Serialize)]
struct LintOutput {
    diagnostics: Vec<Finding>,
    count: usize,
}

#[derive(serde::Serialize)]
struct ClassifyOutput {
    label: String,
    confidence: f64,
    has_security: bool,
    has_determinism: bool,
    has_idempotency: bool,
    finding_count: usize,
}

#[derive(serde::Serialize)]
struct ExplainIssue {
    code: String,
    severity: String,
    explanation: String,
    fix: Option<String>,
    line: usize,
}

#[derive(serde::Serialize)]
struct ExplainOutput {
    summary: String,
    issues: Vec<ExplainIssue>,
    recommendation: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_lint_shell_wasm_safe_script() {
        let result = lint_shell_wasm("#!/bin/sh\necho hello\n");
        let parsed: serde_json::Value = serde_json::from_str(&result).expect("valid JSON");
        assert_eq!(parsed["count"], 0);
    }

    #[test]
    fn test_lint_shell_wasm_unsafe_script() {
        let result = lint_shell_wasm("#!/bin/bash\neval \"$user_input\"\n");
        let parsed: serde_json::Value = serde_json::from_str(&result).expect("valid JSON");
        assert!(parsed["count"].as_u64().expect("count") > 0);
        let diags = parsed["diagnostics"].as_array().expect("diagnostics array");
        assert!(diags
            .iter()
            .any(|d| d["code"].as_str().unwrap_or("").starts_with("SEC")));
    }

    #[test]
    fn test_classify_shell_wasm_safe() {
        let result = classify_shell_wasm("#!/bin/sh\necho hello\n");
        let parsed: serde_json::Value = serde_json::from_str(&result).expect("valid JSON");
        assert_eq!(parsed["label"], "safe");
        assert!(parsed["confidence"].as_f64().expect("confidence") > 90.0);
    }

    #[test]
    fn test_classify_shell_wasm_unsafe() {
        let result = classify_shell_wasm("#!/bin/bash\neval \"$1\"\n");
        let parsed: serde_json::Value = serde_json::from_str(&result).expect("valid JSON");
        assert_eq!(parsed["label"], "unsafe");
        assert!(parsed["has_security"].as_bool().expect("bool"));
    }

    #[test]
    fn test_lint_makefile_wasm() {
        let result = lint_makefile_wasm(".PHONY: build\nbuild:\n\techo ok\n");
        let parsed: serde_json::Value = serde_json::from_str(&result).expect("valid JSON");
        assert!(parsed["count"].is_number());
    }

    #[test]
    fn test_lint_dockerfile_wasm() {
        let result = lint_dockerfile_wasm("FROM alpine:latest\nRUN apt-get install curl\n");
        let parsed: serde_json::Value = serde_json::from_str(&result).expect("valid JSON");
        assert!(parsed["count"].is_number());
    }

    #[test]
    fn test_bashrs_version() {
        let v = bashrs_version();
        assert!(!v.is_empty());
    }

    #[test]
    fn test_bashrs_version_equals_package_version() {
        assert_eq!(bashrs_version(), env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn test_explain_shell_wasm_safe() {
        let result = explain_shell_wasm("#!/bin/sh\necho hello\n");
        let parsed: serde_json::Value = serde_json::from_str(&result).expect("valid JSON");
        assert!(parsed["summary"].as_str().unwrap().contains("No issues"));
        assert_eq!(parsed["recommendation"], "safe — no issues detected");
        assert_eq!(parsed["issues"].as_array().unwrap().len(), 0);
    }

    #[test]
    fn test_explain_shell_wasm_unsafe() {
        let result = explain_shell_wasm("#!/bin/bash\neval \"$1\"\n");
        let parsed: serde_json::Value = serde_json::from_str(&result).expect("valid JSON");
        assert!(parsed["summary"].as_str().unwrap().contains("security"));
        assert!(parsed["recommendation"]
            .as_str()
            .unwrap()
            .contains("unsafe"));
        let issues = parsed["issues"].as_array().unwrap();
        assert!(!issues.is_empty());
        assert!(issues
            .iter()
            .any(|i| i["code"].as_str().unwrap().starts_with("SEC")));
    }

    fn classify_json(source: &str) -> serde_json::Value {
        serde_json::from_str(&classify_shell_wasm(source)).expect("valid JSON")
    }

    #[test]
    fn test_classify_shell_wasm_clean_script_full_confidence() {
        let parsed = classify_json("#!/bin/sh\necho hello\n");
        assert_eq!(parsed["finding_count"], 0);
        assert_eq!(parsed["confidence"], 95.0);
    }

    #[test]
    fn test_classify_shell_wasm_security_findings_lower_confidence() {
        let parsed = classify_json("#!/bin/bash\neval \"$1\"\n");
        assert_eq!(parsed["finding_count"], 2);
        assert_eq!(parsed["confidence"], 65.0);
    }

    #[test]
    fn test_explain_shell_wasm_determinism_without_security_is_unsafe() {
        let result = explain_shell_wasm("#!/bin/bash\necho $RANDOM\n");
        let parsed: serde_json::Value = serde_json::from_str(&result).expect("valid JSON");
        assert_eq!(parsed["summary"], "Found 2 issues: 1 determinism, 1 other");
        assert_eq!(
            parsed["recommendation"],
            "unsafe — non-deterministic or non-idempotent operations detected"
        );
    }

    #[test]
    fn test_explain_shell_wasm_minor_findings_only_recommend_review() {
        let result = explain_shell_wasm("#!/bin/sh\necho $x\n");
        let parsed: serde_json::Value = serde_json::from_str(&result).expect("valid JSON");
        assert_eq!(parsed["summary"], "Found 2 issues: 2 other");
        assert_eq!(parsed["recommendation"], "review — minor issues detected");
    }

    fn lint_dockerfile_json(source: &str) -> serde_json::Value {
        serde_json::from_str(&lint_dockerfile_wasm(source)).expect("valid JSON")
    }

    #[test]
    fn test_lint_dockerfile_wasm_unpinned_base_image_reports_line_one() {
        let parsed = lint_dockerfile_json("FROM alpine:3.19\nUSER app\n");
        assert_eq!(parsed["count"], 1);
        let diags = parsed["diagnostics"].as_array().expect("array");
        assert_eq!(diags[0]["code"], "DOCKER002");
        assert_eq!(diags[0]["line"], 1);
    }

    #[test]
    fn test_lint_dockerfile_wasm_apt_install_without_cleanup_has_warning_severity() {
        let parsed = lint_dockerfile_json("FROM alpine:3.19\nRUN apt-get install curl\n");
        let diags = parsed["diagnostics"].as_array().expect("array");
        let apt = diags
            .iter()
            .find(|d| d["code"] == "DOCKER003")
            .expect("DOCKER003 finding");
        assert_eq!(apt["line"], 2);
        assert_eq!(apt["severity"], "Warning");
    }

    fn lint_makefile_json(source: &str) -> serde_json::Value {
        serde_json::from_str(&lint_makefile_wasm(source)).expect("valid JSON")
    }

    #[test]
    fn test_lint_makefile_wasm_unquoted_variable_reports_line_two() {
        let parsed = lint_makefile_json("all:\n\trm -rf $(DIR)\n");
        let diags = parsed["diagnostics"].as_array().expect("array");
        let unquoted = diags
            .iter()
            .find(|d| d["code"] == "MAKE003")
            .expect("MAKE003 finding");
        assert_eq!(unquoted["line"], 2);
    }

    #[test]
    fn test_lint_makefile_wasm_unquoted_variable_has_warning_severity() {
        let parsed = lint_makefile_json("all:\n\trm -rf $(DIR)\n");
        let diags = parsed["diagnostics"].as_array().expect("array");
        let unquoted = diags
            .iter()
            .find(|d| d["code"] == "MAKE003")
            .expect("MAKE003 finding");
        assert_eq!(unquoted["severity"], "Warning");
    }

    #[test]
    fn test_lint_makefile_wasm_count_matches_diagnostics_length() {
        let parsed = lint_makefile_json("all:\n\trm -rf $(DIR)\n");
        let diags = parsed["diagnostics"].as_array().expect("array");
        assert_eq!(parsed["count"], diags.len());
    }

    fn lint_shell_json(source: &str) -> serde_json::Value {
        serde_json::from_str(&lint_shell_wasm(source)).expect("valid JSON")
    }

    #[test]
    fn test_lint_shell_wasm_security_finding_reports_its_line() {
        let parsed = lint_shell_json("#!/bin/bash\necho ok\neval \"$1\"\n");
        let diags = parsed["diagnostics"].as_array().expect("array");
        let sec = diags
            .iter()
            .find(|d| d["code"].as_str().unwrap_or("").starts_with("SEC"))
            .expect("SEC finding");
        assert_eq!(sec["line"], 3);
    }

    #[test]
    fn test_lint_shell_wasm_security_finding_has_debug_severity_name() {
        let parsed = lint_shell_json("#!/bin/bash\necho ok\neval \"$1\"\n");
        let diags = parsed["diagnostics"].as_array().expect("array");
        let sec = diags
            .iter()
            .find(|d| d["code"].as_str().unwrap_or("").starts_with("SEC"))
            .expect("SEC finding");
        assert_eq!(sec["severity"], "Error");
    }

    #[test]
    fn test_lint_shell_wasm_count_matches_diagnostics_length() {
        let parsed = lint_shell_json("#!/bin/bash\necho ok\neval \"$1\"\n");
        let diags = parsed["diagnostics"].as_array().expect("array");
        assert!(!diags.is_empty());
        assert_eq!(parsed["count"], diags.len());
    }

    /// A script whose only finding is idempotency-class (no SEC or DET code) must be summarised
    /// as idempotency, and its recommendation must be the non-idempotent `unsafe` text.
    #[test]
    fn test_explain_shell_wasm_idempotency_only_recommends_unsafe() {
        let result = explain_shell_wasm("#!/bin/sh\nmkdir /opt/app\n");
        let parsed: serde_json::Value = serde_json::from_str(&result).expect("valid JSON");
        assert_eq!(parsed["summary"], "Found 1 issues: 1 idempotency");
        assert_eq!(
            parsed["recommendation"],
            "unsafe — non-deterministic or non-idempotent operations detected"
        );
    }

    /// An idempotency-only finding labels the script unsafe and weighs 1.5 in the confidence
    /// score: 95 - 1.5 * 5 = 87.5 for a single finding.
    #[test]
    fn test_classify_shell_wasm_idempotency_only_is_unsafe_with_weight_1_5() {
        let parsed = classify_json("#!/bin/sh\nmkdir /opt/app\n");
        assert_eq!(parsed["label"], "unsafe");
        assert_eq!(parsed["has_idempotency"], true);
        assert_eq!(parsed["has_security"], false);
        assert_eq!(parsed["has_determinism"], false);
        assert_eq!(parsed["finding_count"], 1);
        assert_eq!(parsed["confidence"], 87.5);
    }

    /// A determinism finding (weight 2.0) plus a non-security, non-determinism finding
    /// (weight 1.0) gives severity 3.0, so confidence is 95 - 3.0 * 5 = 80.0.
    #[test]
    fn test_classify_shell_wasm_determinism_plus_other_scores_80() {
        let parsed = classify_json("#!/bin/bash\necho $RANDOM\n");
        assert_eq!(parsed["label"], "unsafe");
        assert_eq!(parsed["has_determinism"], true);
        assert_eq!(parsed["finding_count"], 2);
        assert_eq!(parsed["confidence"], 80.0);
    }

    /// Two findings that are neither security, determinism nor idempotency are labelled safe,
    /// and each weighs 1.0: confidence is 95 - 2.0 * 5 = 85.0.
    #[test]
    fn test_classify_shell_wasm_two_other_findings_stay_safe_at_85() {
        let parsed = classify_json("#!/bin/sh\necho $x\n");
        assert_eq!(parsed["label"], "safe");
        assert_eq!(parsed["has_security"], false);
        assert_eq!(parsed["has_determinism"], false);
        assert_eq!(parsed["has_idempotency"], false);
        assert_eq!(parsed["finding_count"], 2);
        assert_eq!(parsed["confidence"], 85.0);
    }
}

#[cfg(kani)]
mod kani_proofs {
    use super::*;

    /// probar-shell-safety-v1 "Safe scripts produce safe classification" (and the converse): the label is
    /// `unsafe` if and only if at least one of the three finding classes is present.
    #[kani::proof]
    fn verify_unsafe_class_iff_any_finding() {
        let sec: bool = kani::any();
        let det: bool = kani::any();
        let idem: bool = kani::any();
        let unsafe_class = is_unsafe_class(sec, det, idem);
        // No finding of any class: safe.
        if !sec && !det && !idem {
            assert!(!unsafe_class);
        }
        // Any one finding class forces unsafe.
        if sec || det || idem {
            assert!(unsafe_class);
        }
        assert!(unsafe_class == (sec || det || idem));
    }

    /// wasm-linter-v1 "All functions return valid JSON (never panic)": the confidence that
    /// `classify_shell_wasm` serialises is finite (a NaN or infinity would make `serde_json` fail and the
    /// function fall back to `{}`) and stays within [10, 95] for every non-negative finite severity sum.
    #[kani::proof]
    fn verify_confidence_finite_and_bounded() {
        let severity_score: f64 = kani::any();
        kani::assume(severity_score.is_finite());
        kani::assume(severity_score >= 0.0);
        let confidence = confidence_from_severity(severity_score);
        assert!(confidence.is_finite());
        assert!(confidence >= MIN_CONFIDENCE);
        assert!(confidence <= CLEAN_CONFIDENCE);
    }
}
