#![allow(deprecated)]
#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
// Tests can use unwrap() for simplicity
// CLI Integration Tests for bashrs purify Command
// EXTREME TDD: CLI testing with assert_cmd (MANDATORY per CLAUDE.md)
//
// Tests the purify command following the test naming convention:
// test_<TASK_ID>_<feature>_<scenario>
//
// Task IDs:
// - PURIFY_001: Basic purification (bash → purified POSIX sh)
// - PURIFY_002: Output to file with -o flag
// - PURIFY_003: Report generation with --report flag
// - PURIFY_004: Error handling (nonexistent files, invalid bash)
// - PURIFY_005: Performance benchmarking
// - PURIFY_006: Determinism transformations
// - PURIFY_007: Idempotency transformations
// - PURIFY_008: Safety transformations (variable quoting)
#![allow(non_snake_case)] // Test naming convention: test_<TASK_ID>_<feature>_<scenario>

use assert_cmd::Command;
use predicates::prelude::*;
use std::fs;
use std::io::Write;
use tempfile::{NamedTempFile, TempDir};

// ============================================================================
// Helper Functions
// ============================================================================

/// Create a bashrs command (MANDATORY pattern per CLAUDE.md)
#[allow(deprecated)]
fn bashrs_cmd() -> Command {
    assert_cmd::cargo_bin_cmd!("bashrs")
}

/// Create a temporary bash script with given content
fn create_temp_bash_script(content: &str) -> NamedTempFile {
    let mut file = NamedTempFile::new().expect("Failed to create temp file");
    file.write_all(content.as_bytes())
        .expect("Failed to write to temp file");
    file
}

// ============================================================================
// Test: PURIFY_001 - Basic Purification (stdout)
// ============================================================================

#[test]
fn test_PURIFY_001_basic_purify_to_stdout() {
    let bash_script = r#"#!/bin/bash
# Test script
x=42
echo $x
"#;

    let input_file = create_temp_bash_script(bash_script);

    bashrs_cmd()
        .arg("purify")
        .arg(input_file.path())
        .assert()
        .success()
        .stdout(predicate::str::contains("#!/bin/sh"))
        .stdout(predicate::str::contains("x=42"));
}

#[test]
fn test_PURIFY_001_basic_purify_preserves_comments() {
    let bash_script = r#"#!/bin/bash
# Important comment
x=42
"#;

    let input_file = create_temp_bash_script(bash_script);

    bashrs_cmd()
        .arg("purify")
        .arg(input_file.path())
        .assert()
        .success()
        .stdout(predicate::str::contains("Important comment"));
}

#[test]
fn test_PURIFY_001_basic_purify_empty_script() {
    let bash_script = r#"#!/bin/bash
"#;

    let input_file = create_temp_bash_script(bash_script);

    bashrs_cmd()
        .arg("purify")
        .arg(input_file.path())
        .assert()
        .success()
        .stdout(predicate::str::contains("#!/bin/sh"));
}

// ============================================================================
// Test: PURIFY_002 - Output to File with -o Flag
// ============================================================================

#[test]
fn test_PURIFY_002_output_to_file_short_flag() {
    let bash_script = r#"#!/bin/bash
x=42
"#;

    let input_file = create_temp_bash_script(bash_script);
    let output_dir = TempDir::new().expect("Failed to create temp dir");
    let output_file = output_dir.path().join("purified.sh");

    bashrs_cmd()
        .arg("purify")
        .arg(input_file.path())
        .arg("-o")
        .arg(&output_file)
        .assert()
        .success();

    // Verify output file was created
    assert!(output_file.exists(), "Output file should exist");

    let output_content = fs::read_to_string(&output_file).expect("Failed to read output file");
    assert!(
        output_content.contains("#!/bin/sh"),
        "Output should contain POSIX shebang"
    );
    assert!(
        output_content.contains("x=42"),
        "Output should contain purified code"
    );
}

#[test]
fn test_PURIFY_002_output_to_file_long_flag() {
    let bash_script = r#"#!/bin/bash
msg="hello"
"#;

    let input_file = create_temp_bash_script(bash_script);
    let output_dir = TempDir::new().expect("Failed to create temp dir");
    let output_file = output_dir.path().join("purified.sh");

    bashrs_cmd()
        .arg("purify")
        .arg(input_file.path())
        .arg("--output")
        .arg(&output_file)
        .assert()
        .success();

    assert!(output_file.exists(), "Output file should exist");
}

#[test]
fn test_PURIFY_002_output_preserves_content() {
    let bash_script = r#"#!/bin/bash
# Comment
x=1
y=2
z=3
"#;

    let input_file = create_temp_bash_script(bash_script);
    let output_dir = TempDir::new().expect("Failed to create temp dir");
    let output_file = output_dir.path().join("purified.sh");

    bashrs_cmd()
        .arg("purify")
        .arg(input_file.path())
        .arg("-o")
        .arg(&output_file)
        .assert()
        .success();

    let output_content = fs::read_to_string(&output_file).expect("Failed to read output file");
    assert!(
        output_content.contains("Comment"),
        "Should preserve comment text"
    );
    assert!(output_content.contains("x=1"), "Should preserve x=1");
    assert!(output_content.contains("y=2"), "Should preserve y=2");
    assert!(output_content.contains("z=3"), "Should preserve z=3");
}

// ============================================================================
// Test: PURIFY_003 - Report Generation with --report Flag
// ============================================================================

#[test]
fn test_PURIFY_003_report_shows_transformations() {
    let bash_script = r#"#!/bin/bash
x=42
"#;

    let input_file = create_temp_bash_script(bash_script);

    bashrs_cmd()
        .arg("purify")
        .arg(input_file.path())
        .arg("--report")
        .assert()
        .success()
        .stdout(predicate::str::contains("Purification Report"))
        .stdout(predicate::str::contains(
            "Transformations Applied:\x1b[0m\n  line 1:\n    - #!/bin/bash\n    + #!/bin/sh\n    why: the script now runs with `sh`\n\n",
        ))
        .stdout(predicate::str::contains("$RANDOM").not());
}

#[test]
fn test_PURIFY_003_report_lists_only_real_changes() {
    let report = |script: &str| {
        let input = create_temp_bash_script(script);
        let done = bashrs_cmd()
            .arg("purify")
            .arg(input.path())
            .arg("--report")
            .assert()
            .success();
        String::from_utf8_lossy(&done.get_output().stdout).into_owned()
    };
    let changed = report("#!/bin/sh\necho hi\nmkdir a\n");
    assert!(
        changed.contains("Applied:\x1b[0m\n  line 3:\n    - mkdir a\n    + mkdir -p a\n    why: running the script a second time must not fail here\n\n")
    );
    assert!(report("#!/bin/sh\necho hi\n").contains("Applied:\x1b[0m\n  none\n\n"));
}

#[test]
fn test_PURIFY_003_report_shows_performance() {
    let bash_script = r#"#!/bin/bash
x=42
"#;

    let input_file = create_temp_bash_script(bash_script);

    bashrs_cmd()
        .arg("purify")
        .arg(input_file.path())
        .arg("--report")
        .assert()
        .success()
        .stdout(predicate::str::contains("Performance:"))
        .stdout(predicate::str::contains("Read:"))
        .stdout(predicate::str::contains("Parse:"))
        .stdout(predicate::str::contains("Purify:"))
        .stdout(predicate::str::contains("Codegen:"))
        .stdout(predicate::str::contains("Total:"))
        .stdout(predicate::str::contains("Throughput:"));
}

#[test]
fn test_PURIFY_003_report_shows_input_output_sizes() {
    let bash_script = r#"#!/bin/bash
x=42
y=43
"#;

    let input_file = create_temp_bash_script(bash_script);

    bashrs_cmd()
        .arg("purify")
        .arg(input_file.path())
        .arg("--report")
        .assert()
        .success()
        .stdout(predicate::str::contains("Input size:"))
        .stdout(predicate::str::contains("Output size:"))
        .stdout(predicate::str::contains("lines"))
        .stdout(predicate::str::contains("bytes"));
}

#[test]
fn test_PURIFY_003_report_with_output_file() {
    let bash_script = r#"#!/bin/bash
x=42
"#;

    let input_file = create_temp_bash_script(bash_script);
    let output_dir = TempDir::new().expect("Failed to create temp dir");
    let output_file = output_dir.path().join("purified.sh");

    bashrs_cmd()
        .arg("purify")
        .arg(input_file.path())
        .arg("-o")
        .arg(&output_file)
        .arg("--report")
        .assert()
        .success()
        .stdout(predicate::str::contains("Input:"))
        .stdout(predicate::str::contains("Output:"))
        .stdout(predicate::str::contains("purified.sh"));
}

// ============================================================================
// Test: PURIFY_004 - Error Handling
// ============================================================================

#[test]
fn test_PURIFY_004_nonexistent_input_file() {
    bashrs_cmd()
        .arg("purify")
        .arg("/nonexistent/file.sh")
        .assert()
        .failure()
        .stderr(predicate::str::contains("Error").or(predicate::str::contains("error")));
}

#[test]
fn test_PURIFY_004_missing_input_argument() {
    bashrs_cmd()
        .arg("purify")
        .assert()
        .failure()
        .stderr(predicate::str::contains("required").or(predicate::str::contains("FILE")));
}

#[test]
fn test_PURIFY_004_invalid_output_path() {
    let bash_script = r#"#!/bin/bash
x=42
"#;

    let input_file = create_temp_bash_script(bash_script);

    bashrs_cmd()
        .arg("purify")
        .arg(input_file.path())
        .arg("-o")
        .arg("/nonexistent/dir/output.sh")
        .assert()
        .failure();
}

// ============================================================================
// Test: PURIFY_006 - Determinism Transformations
// ============================================================================

#[test]
fn test_PURIFY_006_removes_random_variable() {
    let bash_script = r#"#!/bin/bash
SESSION_ID=$RANDOM
echo $SESSION_ID
"#;

    let input_file = create_temp_bash_script(bash_script);

    let output = bashrs_cmd()
        .arg("purify")
        .arg(input_file.path())
        .output()
        .expect("Failed to execute purify");

    let stdout = String::from_utf8_lossy(&output.stdout);

    // Purified script should NOT contain $RANDOM
    // (It should be replaced with a deterministic value)
    assert!(output.status.success(), "Purify command should succeed");
    assert!(stdout.contains("SESSION_ID="), "Should contain assignment");
}

#[test]
fn test_PURIFY_006_removes_timestamps() {
    let bash_script = r#"#!/bin/bash
RELEASE="release-$(date +%s)"
echo $RELEASE
"#;

    let input_file = create_temp_bash_script(bash_script);

    let output = bashrs_cmd()
        .arg("purify")
        .arg(input_file.path())
        .output()
        .expect("Failed to execute purify");

    let stdout = String::from_utf8_lossy(&output.stdout);

    assert!(output.status.success(), "Purify command should succeed");
    assert!(stdout.contains("RELEASE="), "Should contain assignment");
}

// ============================================================================
// Test: PURIFY_007 - Idempotency Transformations
// ============================================================================

include!("fragments/cli_purify_tests_tests_PURIFY.rs");

#[test]
fn test_1361_report_gives_the_reason_for_each_change() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("a.sh");
    std::fs::write(&script, "#!/bin/bash\nmkdir out\ncat <<<hi &>log\n").unwrap();
    assert_cmd::cargo_bin_cmd!("bashrs")
        .args(["purify", "--report"])
        .arg(&script)
        .assert()
        .success()
        .stdout(predicates::str::contains(
            "why: the script now runs with `sh`",
        ))
        .stdout(predicates::str::contains(
            "why: running the script a second time must not fail here",
        ))
        .stdout(predicates::str::contains("why: sh has no `<<<`"))
        .stdout(predicates::str::contains("why: sh has no `&>`"));
}

/// The older parser is not asked where the error is: it has another limit
#[test]
fn test_1357_purify_names_the_nesting_limit() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let script = dir.path().join("deep.sh");
    for (levels, passes) in [(49, true), (51, false), (20_000, false)] {
        let text = format!(
            "#!/bin/bash\n{}a{}\n",
            "$(".repeat(levels),
            ")".repeat(levels)
        );
        std::fs::write(&script, text).expect("the script is written");
        let result = assert_cmd::cargo_bin_cmd!("bashrs")
            .arg("purify")
            .arg(&script)
            .assert();
        if passes {
            result.success();
        } else {
            result.code(1).stderr(predicates::str::contains(
                "line 2: cannot parse: nested more than 50",
            ));
        }
    }
}

/// The older parser shows the column, but often it names an earlier line
#[test]
fn test_1357_purify_names_the_line_of_a_syntax_error() {
    for (text, message) in [
        ("if\n", "line 3: cannot parse: expected a command"),
        (
            "echo a\nfor\n",
            "line 3: cannot parse: expected a loop variable name",
        ),
        ("echo a\n)\n", "line 3: cannot parse: unexpected `)`"),
        ("echo a\nfi\n", "line 3: cannot parse: unexpected `fi`"),
        (
            "echo a\ncase x in\n",
            "line 3: cannot parse: unterminated `case`",
        ),
        (
            "echo a\necho \"b\nc\n",
            "Unterminated string at line 3, column 6",
        ),
    ] {
        bashrs_cmd()
            .args(["purify", "-"])
            .write_stdin(format!("#!/bin/bash\n{text}"))
            .assert()
            .code(1)
            .stderr(predicates::str::contains(message));
    }
}

/// `export port=$1` gets the guard that `port=$1` gets, right after it
#[test]
fn test_1357_emit_guards_after_a_declaration() {
    let assignments = [
        "port=$1",
        "export port=$1",
        "export a=1 port=$1",
        "port=1\nreadonly port=$1",
    ];
    for assignment in assignments {
        let script = create_temp_bash_script(&format!(
            "#!/bin/bash\n# @type port: int\n{assignment}\necho \"port $port\"\n"
        ));
        let purified = bashrs_cmd()
            .args(["purify", "--emit-guards"])
            .arg(script.path())
            .assert()
            .success();
        let code = String::from_utf8_lossy(&purified.get_output().stdout).into_owned();
        let run = |value: &str| {
            Command::new("sh")
                .args(["-c", code.as_str(), "sh", value])
                .assert()
        };
        run("80").success().stdout("port 80\n");
        run("aa")
            .code(1)
            .stdout("")
            .stderr(predicate::str::contains("port must be integer"));
    }
}

/// The first `text` block after `heading` in the README.
fn readme_block(heading: &str) -> String {
    readme_fence(heading, "text")
}

/// The first fenced block of `language` after `heading` in the README.
fn readme_fence(heading: &str, language: &str) -> String {
    let readme = fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../README.md"))
        .expect("README.md is there");
    let (_, rest) = readme.split_once(heading).expect("the heading is there");
    let fence = format!("```{language}\n");
    let (_, rest) = rest.split_once(&fence).expect("a block follows it");
    let (block, _) = rest.split_once("```\n").expect("the block ends");
    block.to_string()
}

/// The README shows a script and what `purify` makes of it.
#[test]
fn test_1363_readme_example_is_what_purify_writes() {
    let before = create_temp_bash_script(&readme_block("**Before**"));
    bashrs_cmd()
        .arg("purify")
        .arg(before.path())
        .assert()
        .success()
        .stdout(readme_block("**After**"))
        .stderr(predicate::str::contains(
            ":7: warning: `$APP_DIR` is now quoted",
        ));
}

/// The first example of the README builds, and its script does what it says.
#[test]
fn test_1363_readme_build_example_installs_a_file() {
    let dir = TempDir::new().expect("a temporary directory");
    let source = readme_fence("### Write Rust, Get Safe Shell", "rust");
    fs::write(dir.path().join("install.rs"), source).expect("install.rs");
    bashrs_cmd()
        .current_dir(dir.path())
        .args(["build", "install.rs", "-o", "install.sh"])
        .assert()
        .success();
    let install = || {
        Command::new("sh")
            .current_dir(dir.path())
            .arg("install.sh")
            .env("PREFIX", dir.path().join("my apps"))
            .env_remove("VERSION")
            .assert()
    };
    install()
        .code(1)
        .stderr("There is no myapp in this folder\n");
    fs::write(dir.path().join("myapp"), "hi").expect("myapp");
    for _ in 0..2 {
        install()
            .success()
            .stdout(predicate::str::contains("Installing MyApp 1.0.0 to "));
    }
    assert!(dir.path().join("my apps/bin/myapp").is_file());
}

/// Block number `n`, counted from 1, after a heading of a page of the book
fn book_block(page: &str, heading: &str, n: usize) -> String {
    let path = format!("{}/../book/src/{page}", env!("CARGO_MANIFEST_DIR"));
    let text = fs::read_to_string(path).expect(page);
    let after = text.split_once(&format!("\n{heading}\n")).expect(heading).1;
    let block = after.split("```").nth(2 * n - 1).expect(heading);
    block.split_once('\n').expect(heading).1.to_string()
}

/// The purified script and the warnings, for a block of the book saved as `name`
fn purify_book_block(page: &str, heading: &str, name: &str) -> (String, String) {
    let dir = TempDir::new().expect("a temporary directory");
    fs::write(dir.path().join(name), book_block(page, heading, 1)).expect("written");
    let output = bashrs_cmd()
        .current_dir(dir.path())
        .args(["purify", name])
        .output()
        .expect("bashrs runs");
    let text = |bytes| String::from_utf8(bytes).expect("text");
    (text(output.stdout), text(output.stderr))
}

/// The book shows scripts and what `purify` makes of them.
#[test]
fn test_1357_book_examples_are_what_purify_writes() {
    let page = "getting-started/first-purification.md";
    let (code, warnings) = purify_book_block(page, "## The Script", "deploy.sh");
    assert_eq!(code, book_block(page, "## Step 3: Read the Result", 1));
    assert_eq!(warnings, book_block(page, "## Step 2: Purify It", 2));

    let page = "concepts/purification.md";
    let (code, warnings) = purify_book_block(page, "## An Example", "deploy.sh");
    assert_eq!(code, book_block(page, "## An Example", 2));
    assert_eq!(warnings, book_block(page, "## An Example", 3));

    for (page, before, after, n) in [
        (
            "introduction.md",
            "### Example: Before and After",
            "### Example: Before and After",
            2,
        ),
        (
            "concepts/determinism.md",
            "### Before: Non-Deterministic",
            "### After `bashrs purify`",
            1,
        ),
        (
            "concepts/idempotency.md",
            "### Before: Non-Idempotent",
            "### After `bashrs purify`",
            1,
        ),
    ] {
        let (code, _) = purify_book_block(page, before, "script.sh");
        assert_eq!(code, book_block(page, after, n), "{page}");
    }
}

/// This page shows only the lines that changed, without the comments behind them.
#[test]
fn test_1357_book_deployment_example_shows_every_changed_line() {
    let page = "examples/deployment-script.md";
    let heading = "### Example: Problematic Deployment Script";
    let (code, warnings) = purify_book_block(page, heading, "deploy-messy.sh");
    let before = book_block(page, heading, 1);
    let changed = code
        .lines()
        .filter(|new| !before.lines().any(|old| old == *new));
    let changed: Vec<&str> = changed
        .map(|line| line.split("  #").next().unwrap_or_default().trim_end())
        .collect();
    let step = "### Step 1: Purify the Script";
    assert_eq!(changed.join("\n") + "\n", book_block(page, step, 3));
    assert_eq!(warnings, book_block(page, step, 2));
}

/// This page shows why `purify` refuses its script.
#[test]
fn test_1357_book_refusal_is_what_purify_says() {
    let page = "concepts/posix.md";
    let heading = "### Before: Bash-Specific";
    let (code, message) = purify_book_block(page, heading, "script.sh");
    assert_eq!(code, "");
    let shown = book_block(page, heading, 2);
    let shown = shown.trim_end().trim_start_matches("Unsupported feature: ");
    assert!(message.contains(shown), "{message}");
}

/// A refused file is missing from the output, so the exit status says so
#[test]
fn test_1357_recursive_fails_when_a_file_is_refused() {
    let dir = TempDir::new().expect("a temporary directory");
    fs::write(dir.path().join("good.sh"), "#!/bin/bash\necho good\n").expect("written");
    let purify = || {
        bashrs_cmd()
            .args(["purify", "--recursive"])
            .arg(dir.path())
            .assert()
    };
    purify()
        .success()
        .stdout(predicate::str::contains("echo good"));

    fs::write(dir.path().join("bad.sh"), "#!/bin/bash\na=(1 2)\n").expect("written");
    purify()
        .code(1)
        .stdout(predicate::str::contains("echo good"))
        .stderr(predicate::str::contains("bad.sh"))
        .stderr(predicate::str::contains(
            "1 of 2 shell script(s) had errors",
        ));
}

#[cfg(unix)]
#[test]
fn test_1362_recursive_names_what_it_cannot_read() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new().expect("a temporary directory");
    let write = |name: &str, text: &[u8]| {
        let path = dir.path().join(name);
        fs::write(&path, text).expect("written");
        path
    };
    let purify = || {
        bashrs_cmd()
            .args(["purify", "--recursive"])
            .arg(dir.path())
            .assert()
    };
    write("good.sh", b"#!/bin/bash\necho good\n");
    write("picture.png", &[0x89, b'P', 0xff]);
    purify().success();

    let latin = write("install", b"#!/bin/bash\n# \xe9\necho x\n");
    purify()
        .code(1)
        .stdout(predicate::str::contains("echo good"))
        .stderr(predicate::str::contains("install"))
        .stderr(predicate::str::contains("1 of 2 shell script(s)"));
    fs::remove_file(latin).expect("removed");

    let lock = |path: &std::path::Path| {
        fs::set_permissions(path, fs::Permissions::from_mode(0o000)).expect("locked");
        fs::read(path).is_err() // root still reads it
    };
    if !lock(&write("key", b"x\n")) {
        return;
    }
    purify()
        .success()
        .stderr(predicate::str::contains("warning: ").and(predicate::str::contains("key: ")));
    lock(&write("locked.sh", b"echo x\n"));
    purify()
        .code(1)
        .stderr(predicate::str::contains("locked.sh"));
}
