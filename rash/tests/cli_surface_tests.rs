#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
#![allow(non_snake_case)]
// CLI test for `bashrs surface` (#685). Uses assert_cmd (MANDATORY per CLAUDE.md).

/// Create a bashrs command (MANDATORY pattern per CLAUDE.md)
#[allow(deprecated)]
fn bashrs_cmd() -> assert_cmd::Command {
    assert_cmd::cargo_bin_cmd!("bashrs")
}

/// `surface --format json` lists `comply` with its verbs `check` and `rules`.
#[test]
fn test_SURFACE_001_json_lists_comply_and_its_verbs() {
    let out = bashrs_cmd()
        .args(["surface", "--format", "json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let v: serde_json::Value = serde_json::from_slice(&out).expect("surface output is JSON");
    let commands = v["commands"].as_array().expect("commands array");
    let comply = commands
        .iter()
        .find(|c| c["name"] == "comply")
        .expect("comply is listed");
    let verbs: Vec<&str> = comply["verbs"]
        .as_array()
        .expect("verbs array")
        .iter()
        .filter_map(|x| x.as_str())
        .collect();
    assert!(verbs.contains(&"check"), "verbs: {verbs:?}");
    assert!(verbs.contains(&"rules"), "verbs: {verbs:?}");
}

/// The default text format exits 0 and mentions `comply`.
#[test]
fn test_SURFACE_002_text_default_exits_zero() {
    bashrs_cmd()
        .arg("surface")
        .assert()
        .success()
        .stdout(predicates::str::contains("comply"));
}

/// #849: every command without verbs declares a non-empty intent in the JSON surface.
#[test]
fn test_849_surface_bare_command_declares_intent() {
    let out = bashrs_cmd()
        .args(["surface", "--format", "json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let v: serde_json::Value = serde_json::from_slice(&out).expect("surface output is JSON");
    let commands = v["commands"].as_array().expect("commands array");
    let bare: Vec<&serde_json::Value> = commands
        .iter()
        .filter(|c| c["verbs"].as_array().is_some_and(|a| a.is_empty()))
        .collect();
    assert!(!bare.is_empty(), "expected commands without verbs");
    for c in bare {
        let intent = c["intent"].as_str().unwrap_or("");
        assert!(!intent.trim().is_empty(), "no intent for {}", c["name"]);
    }
}
