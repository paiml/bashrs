//! Shape tests for the glibc floor in `.github/workflows/binary-release.yml`
//! (#527). They read the workflow text; they cannot prove the tools exist on
//! the runners or the real symbols of a built binary (only a release run can).

const WF: &str = include_str!("../.github/workflows/binary-release.yml");

/// Text of the step whose `- name:` line starts with `prefix`.
fn step(prefix: &str) -> &'static str {
    let marker = format!("      - name: {prefix}");
    let start = WF
        .find(&marker)
        .unwrap_or_else(|| panic!("no step named `{prefix}...`"));
    let rest = &WF[start + 1..];
    let len = rest.find("\n      - name: ").map_or(rest.len(), |i| i + 1);
    &WF[start..start + 1 + len]
}

fn line_with<'a>(text: &'a str, needle: &str) -> &'a str {
    text.lines()
        .find(|l| l.contains(needle))
        .unwrap_or_else(|| panic!("no line containing `{needle}`"))
}

#[test]
fn gnu_build_uses_zigbuild_with_2_31_suffix() {
    let l = line_with(step("Build bashrs (gnu"), "cargo zigbuild");
    assert!(l.contains(".2.31"), "gnu build line lacks .2.31: {l}");
    assert!(l.contains("-p bashrs --bin bashrs"), "wrong package: {l}");
}

#[test]
fn gnu_build_is_locked() {
    let l = line_with(step("Build bashrs (gnu"), "cargo zigbuild");
    assert!(l.contains("--locked"), "gnu build line lacks --locked: {l}");
}

#[test]
fn floor_step_reads_symbols_and_is_gnu_gated() {
    let s = step("Glibc floor");
    assert!(
        line_with(s, "if:").contains("-gnu"),
        "floor step not gnu-gated"
    );
    assert!(
        s.contains("objdump -T -p"),
        "floor step must read version needs with objdump -T -p"
    );
    assert!(
        s.contains("GLIBC_"),
        "floor step does not read GLIBC_ symbols"
    );
    assert!(
        s.contains("sort -V"),
        "floor compare must be numeric (sort -V)"
    );
    assert!(
        s.contains("GLIBC_ABI_"),
        "floor step must refuse GLIBC_ABI_ needs"
    );
}

#[test]
fn floor_literal_is_exactly_2_31() {
    let floors: Vec<&str> = step("Glibc floor")
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with("FLOOR="))
        .collect();
    assert_eq!(floors, ["FLOOR=2.31"]);
}

#[test]
fn floor_step_fails_closed_and_runs_binary() {
    let s = step("Glibc floor");
    assert!(s.contains("exit 1"), "floor step has no `exit 1`");
    assert!(s.contains("--version"), "floor step does not run --version");
}

#[test]
fn workflow_has_no_soft_failure() {
    assert!(
        !WF.contains("continue-on-error"),
        "continue-on-error present"
    );
    assert!(!WF.contains("|| true"), "`|| true` present");
}

#[test]
fn tool_step_names_each_required_tool_and_is_gnu_gated() {
    let s = step("Require build tools");
    assert!(
        line_with(s, "if:").contains("-gnu"),
        "tool step not gnu-gated"
    );
    for tool in ["zig", "cargo-zigbuild", "objdump"] {
        assert!(s.contains(tool), "tool step does not check {tool}");
    }
    assert!(s.contains("exit 1"), "tool step has no `exit 1`");
}

const RELEASE_WF: &str = include_str!("../.github/workflows/release.yml");

/// FS-1540 E: a tagged release is a FULL, published release marked Latest, and
/// no workflow publishes a nightly, a draft or a prerelease (R298a).
///
/// Fail-closed by construction: this does not parse shell. Every logical line
/// (full-line comments dropped, `\` continuations joined, whitespace collapsed,
/// NOTHING else rewritten) that could create or edit a release must EQUAL one
/// of `ALLOWED`; anything else fails, whatever it spells (`${TAG}`, `-R x`,
/// `/usr/bin/gh`, `--latest=f`, a quoted `#`, `--title=nightly`...). `CASES`
/// proves the matcher rejects each such spelling.
const ALLOWED: [&str; 2] = [
    "gh release edit \"$TAG\" --draft=false --prerelease=false --latest",
    "gh release create \"$TAG\" --title \"$TAG\" --generate-notes --latest",
];

fn workflow_code() -> Vec<(String, String)> {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/.github/workflows");
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).expect("read .github/workflows") {
        let p = e.expect("dir entry").path();
        if p.extension().is_some_and(|x| x == "yml" || x == "yaml") {
            let text = std::fs::read_to_string(&p).expect("read workflow");
            out.push((p.display().to_string(), text));
        }
    }
    assert!(out.len() >= 8, "scanned only {} workflows", out.len());
    out
}

fn logical_lines(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for raw in text.lines().filter(|l| !l.trim_start().starts_with('#')) {
        let t = raw.trim_end();
        match t.strip_suffix('\\') {
            Some(head) => {
                cur.push_str(head);
                cur.push(' ');
            }
            None => {
                cur.push_str(t);
                out.push(cur.split_whitespace().collect::<Vec<_>>().join(" "));
                cur.clear();
            }
        }
    }
    out
}

/// Could this line create, edit or publish a release? Deliberately broad: it
/// is only ever used to demand an exact `ALLOWED` match.
fn touches_release(line: &str) -> bool {
    let l = line.to_lowercase();
    let word = |w: &str| {
        l.split(|c: char| !c.is_alphanumeric() && c != '-' && c != '_')
            .any(|t| t == w)
    };
    let cli =
        l.contains("gh") && word("release") && (word("create") || word("edit") || word("delete"));
    let api = l.contains("gh api")
        && l.contains("release")
        && [
            "-x",
            "--method",
            "-f ",
            "-ff",
            "--field",
            "--raw-field",
            "--input",
        ]
        .iter()
        .any(|f| l.contains(f));
    let action = l.contains("uses:")
        && [
            "action-gh-release",
            "create-release",
            "upload-release",
            "release-action",
            "gh-release",
        ]
        .iter()
        .any(|a| l.contains(a));
    cli || api || action
}

/// `None` = fine; `Some(why)` = violation.
fn line_violation(line: &str) -> Option<&'static str> {
    if touches_release(line) && !ALLOWED.contains(&line) {
        return Some("release command is not one of the two allowed lines");
    }
    let squashed: String = line.to_lowercase().split_whitespace().collect();
    for bad in [
        "prerelease:true",
        "prerelease=true",
        "draft:true",
        "draft=true",
        "make_latest:false",
        "make_latest=false",
        "tag_name:nightly",
        "release_name:nightly",
    ] {
        if squashed.contains(bad) {
            return Some("prerelease/draft/non-latest/nightly setting");
        }
    }
    None
}

/// (logical line, is it a violation). Every row is a spelling that once passed
/// a weaker matcher, or a valid line that must keep passing.
const CASES: [(&str, bool); 26] = [
    ("prerelease: true", true),
    ("make_latest: false", true),
    (
        "gh release create \"$TAG\" --title \"$TAG\" --generate-notes --latest",
        false,
    ),
    (
        "gh release edit \"$TAG\" --draft=false --prerelease=false --latest",
        false,
    ),
    ("gh release view \"$TAG\" >/dev/null 2>&1", false),
    ("echo \"Created GitHub Release $TAG\"", false),
    (
        "gh release create \"$TAG\" --title \"$TAG\" --generate-notes",
        true,
    ),
    ("gh release create \"$TAG\" --latest --draft", true),
    ("gh release create \"$TAG\" --latest --draft;", true),
    ("gh release create \"$TAG\" --latest -dp", true),
    (
        "gh release create \"$TAG\" --latest --prerelease=true",
        true,
    ),
    ("gh release create \"${TAG}\" --latest --draft", true),
    (
        "gh release create \"${{ github.ref_name }}\" --latest --draft",
        true,
    ),
    (
        "x=$(gh release create \"$TAG\" --latest --prerelease)",
        true,
    ),
    (
        "gh release create \"$TAG\" --notes \"Fix #1\" --draft",
        true,
    ),
    ("gh release create \"$TAG\" --latest=f", true),
    ("gh release create \"$TAG\" --latest=false", true),
    ("gh release create \"$TAG\" --title=nightly --latest", true),
    ("gh release create v1-nightly --latest", true),
    ("/usr/bin/gh release create \"$TAG\" --draft", true),
    ("gh -R o/r release create \"$TAG\" --draft", true),
    ("gh release -R o/r create \"$TAG\" --prerelease", true),
    ("gh api repos/o/r/releases -f draft=true", true),
    ("gh api -X POST repos/o/r/releases", true),
    ("- uses: softprops/action-gh-release@v2", true),
    ("gh release create \"$TAG\" --latest # --prerelease", true),
];

#[test]
fn invariant_table() {
    for (line, bad) in CASES {
        assert_eq!(line_violation(line).is_some(), bad, "{line}");
    }
    // continuation + comment handling on raw text.
    let raw = "  # gh release create v1 --draft\ngh release \\\n  edit \"$TAG\" \\\n  --draft=false --prerelease=false --latest\n";
    let lines = logical_lines(raw);
    assert!(
        lines.iter().all(|l| line_violation(l).is_none()),
        "{lines:?}"
    );
    assert!(
        lines.iter().any(|l| l.contains("gh release edit")),
        "{lines:?}"
    );
}

#[test]
fn release_create_is_full_and_marked_latest() {
    let lines = logical_lines(RELEASE_WF);
    for want in ALLOWED {
        assert!(
            lines.iter().any(
                |l| l.trim_start_matches(|c| c == ' ' || c == '-').trim() == want
                    || l.trim() == want
            ),
            "release.yml no longer has the exact line: {want}"
        );
    }
}

#[test]
fn no_workflow_makes_a_prerelease_a_draft_or_a_nightly_release() {
    for (name, text) in workflow_code() {
        for l in logical_lines(&text) {
            let l = l.trim();
            assert_eq!(line_violation(l), None, "{name}: {l}");
        }
    }
}
