//! Guard test enforcing DEVOPS-001 rev 3 `[profile.ci]` in workspace `Cargo.toml`.
//!
//! Run: `cargo test -p bashrs-specs --test profile_ci`

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

fn strip_toml_comment(line: &str) -> &str {
    let mut in_dq = false;
    let mut in_sq = false;
    for (idx, ch) in line.char_indices() {
        match ch {
            '"' if !in_sq => in_dq = !in_dq,
            '\'' if !in_dq => in_sq = !in_sq,
            '#' if !in_dq && !in_sq => return &line[..idx],
            _ => {}
        }
    }
    line
}

fn unquote(val: &str) -> &str {
    let bytes = val.as_bytes();
    if bytes.len() >= 2
        && ((bytes[0] == b'"' && bytes[bytes.len() - 1] == b'"')
            || (bytes[0] == b'\'' && bytes[bytes.len() - 1] == b'\''))
    {
        return &val[1..val.len() - 1];
    }
    val
}

fn parse_profile_ci(toml_src: &str) -> Option<BTreeMap<String, String>> {
    let mut in_ci = false;
    let mut seen_ci = false;
    let mut kv = BTreeMap::new();

    for raw in toml_src.lines() {
        let line = strip_toml_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') {
            in_ci = line == "[profile.ci]";
            if in_ci {
                seen_ci = true;
            }
            continue;
        }
        if in_ci {
            if let Some((k, v)) = line.split_once('=') {
                kv.insert(k.trim().to_string(), unquote(v.trim()).to_string());
            }
        }
    }

    seen_ci.then_some(kv)
}

fn validate_profile_ci(toml_src: &str) -> Result<(), Vec<String>> {
    let Some(kv) = parse_profile_ci(toml_src) else {
        return Err(vec!["missing [profile.ci] section".to_string()]);
    };

    let required = [
        ("inherits", "test"),
        ("debug", "line-tables-only"),
        ("split-debuginfo", "unpacked"),
        ("incremental", "false"),
    ];

    let mut errors = Vec::new();
    for (key, expected) in required {
        match kv.get(key).map(String::as_str) {
            Some(actual) if actual == expected => {}
            Some(actual) => errors.push(format!(
                "[profile.ci] {key} must be {expected:?}, got {actual:?}"
            )),
            None => errors.push(format!("[profile.ci] missing required key {key:?}")),
        }
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

#[test]
fn test_devops_001_workspace_profile_ci_matches_contract() {
    let manifest_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let toml_src =
        fs::read_to_string(&manifest_path).expect("workspace Cargo.toml must be readable");
    if let Err(errors) = validate_profile_ci(&toml_src) {
        panic!(
            "DEVOPS-001 rev 3 [profile.ci] violation in {}:\n{}",
            manifest_path.display(),
            errors.join("\n")
        );
    }
}

#[test]
fn test_devops_001_profile_ci_rejects_full_dwarf_and_missing_keys() {
    let full_dwarf = r#"
[profile.ci]
inherits = "test"
debug = "full"
split-debuginfo = "unpacked"
incremental = false
"#;
    let err = validate_profile_ci(full_dwarf).expect_err("full DWARF must be rejected");
    assert!(
        err.iter().any(|m| m.contains("debug")),
        "expected debug error, got {err:?}"
    );

    let inc_true = r#"
[profile.ci]
inherits = "test"
debug = "line-tables-only"
split-debuginfo = "unpacked"
incremental = true
"#;
    let err = validate_profile_ci(inc_true).expect_err("incremental=true must be rejected");
    assert!(
        err.iter().any(|m| m.contains("incremental")),
        "expected incremental error, got {err:?}"
    );

    let missing = "[package]\nname = \"x\"\n";
    let err = validate_profile_ci(missing).expect_err("missing section must be rejected");
    assert!(
        err.iter().any(|m| m.contains("missing [profile.ci]")),
        "expected missing section error, got {err:?}"
    );
}
