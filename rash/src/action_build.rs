//! Action script generator (`action-contract/v1`, generator schema 1).
//!
//! A validated action contract goes in, a work-step script comes out. Actions
//! do the work that gates may not, so the script never prints a verdict line:
//! it runs the steps in order and stops at the first failing step (see
//! [`generate`] for its exit code). The text is a pure function of the
//! contract: no clock, host or path.

use crate::action_contract::{ActionContract, ActionError};
use crate::gate_build::q;
use crate::gate_contract::Arg;
use std::fmt::Write;

/// Generator schema version written to the header (not the bashrs release).
pub const SCHEMA_VERSION: u32 = 1;

/// Generate the work-step script for an action. The contract is re-validated,
/// so a caller cannot hand the generator an unchecked one.
///
/// The script's exit code is the failing step's own code. A step stopped by
/// its timeout exits 124 instead, or 137 when it ignores the termination
/// signal and is killed.
pub fn generate(c: &ActionContract) -> Result<String, ActionError> {
    c.validate()?;
    let json = serde_json::to_vec(c).map_err(|e| ActionError::Shape(e.to_string()))?;
    let hash = blake3::hash(&json).to_hex();
    let mut o = format!(
        "#!/usr/bin/env bash\n# action-contract-blake3: {hash}\n# generator-schema: {SCHEMA_VERSION}\nset -euo pipefail\nexport LC_ALL=C\n"
    );
    for (i, s) in c.steps.iter().enumerate() {
        push_step(&mut o, i, s.bin.as_str(), &s.args, s.timeout_s);
    }
    Ok(o)
}

/// One step: an argv array, then a timed run with stdin closed (`/dev/null`),
/// so no step reads the caller's pipe. Under `set -e` a failing step ends the
/// script; a step stopped by its timeout ends it with 124 or 137 (see `generate`).
fn push_step(o: &mut String, i: usize, bin: &str, args: &[Arg], timeout_s: i64) {
    let argv: Vec<String> = std::iter::once(q(bin))
        .chain(args.iter().filter_map(|a| match a {
            Arg::Literal(l) => Some(q(l)),
            // A param is refused by validation, so none reaches here.
            Arg::Param { .. } => None,
        }))
        .collect();
    let _ = writeln!(o, "# step {i}");
    let _ = writeln!(o, "a{i}=({})", argv.join(" "));
    let _ = writeln!(o, "timeout -k 1 {timeout_s} \"${{a{i}[@]}}\" </dev/null");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action_contract::parse;

    const BASE: &str = "schema: action-contract/v1\ndoes: build the bundle\nsteps:\n  - id: build\n    bin: sh\n    args: [-c, 'exit 0']\n    timeout_s: 10\n  - id: check\n    bin: sh\n    args: [-c, 'exit 3']\n    timeout_s: 10\n  - id: never\n    bin: sh\n    args: [-c, 'exit 7']\n    timeout_s: 10\nguarded_by: [ship-gate]\n";

    fn run(script: &str) -> i32 {
        std::process::Command::new("bash")
            .arg("-c")
            .arg(script)
            .status()
            .ok()
            .and_then(|s| s.code())
            .unwrap_or(-1)
    }

    #[test]
    fn stops_at_first_failing_step_and_exits_with_its_code() {
        let script = generate(&parse(BASE).unwrap()).unwrap();
        assert_eq!(run(&script), 3, "{script}");
    }

    #[test]
    fn all_steps_passing_exits_zero() {
        let ok = BASE.replace("exit 3", "exit 0").replace("exit 7", "exit 0");
        let script = generate(&parse(&ok).unwrap()).unwrap();
        assert_eq!(run(&script), 0, "{script}");
    }

    #[test]
    fn two_builds_are_byte_equal_and_never_print_a_gate_line() {
        let c = parse(BASE).unwrap();
        let (a, b) = (generate(&c).unwrap(), generate(&c).unwrap());
        assert_eq!(a, b);
        assert!(!a.contains("GATE"), "{a}");
    }

    #[test]
    fn refuses_an_unvalidated_contract() {
        let mut c = parse(BASE).unwrap();
        c.guarded_by.clear();
        assert!(generate(&c).is_err());
    }

    /// `push_step` writes the step's argv as a shell array and a timed run
    /// with stdin closed. The binary and each literal arg are single-quoted
    /// in order.
    #[test]
    fn push_step_writes_the_argv_array_and_the_timed_run() {
        let mut o = String::new();
        let args = [Arg::Literal("-c".into()), Arg::Literal("exit 0".into())];
        push_step(&mut o, 2, "sh", &args, 10);
        assert_eq!(
            o,
            "# step 2\na2=('sh' '-c' 'exit 0')\ntimeout -k 1 10 \"${a2[@]}\" </dev/null\n"
        );
    }

    /// A `Param` arg is skipped by `push_step`. Validation refuses params
    /// before generation, so none reaches it in practice.
    #[test]
    fn push_step_skips_param_args() {
        let mut o = String::new();
        let args = [Arg::Param {
            param: "target".into(),
        }];
        push_step(&mut o, 0, "ls", &args, 5);
        assert!(o.contains("a0=('ls')\n"), "{o}");
    }

    /// Runs the script from a file in `dir`, feeding `input` on its stdin.
    fn run_with_stdin(script: &str, dir: &std::path::Path, input: &[u8]) -> i32 {
        use std::io::Write;
        let file = dir.join("step.sh");
        std::fs::write(&file, script).unwrap();
        let mut child = std::process::Command::new("bash")
            .arg(&file)
            .current_dir(dir)
            .stdin(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let _ = stdin.write_all(input);
        drop(stdin);
        child.wait().ok().and_then(|s| s.code()).unwrap_or(-1)
    }

    /// A fresh, empty scratch directory. Files left by an earlier process
    /// with the same pid are removed first, so a test never passes on them.
    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("bashrs-action-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A step that reads one line from stdin. The caller pipes `x`, so the
    /// step would succeed (exit 0) if it inherited that pipe. With stdin
    /// closed it sees end of file and the script stops with its code, 1.
    #[test]
    fn steps_get_no_stdin_even_when_the_caller_pipes_some() {
        let yaml = "schema: action-contract/v1\ndoes: read stdin\nsteps:\n  - id: reader\n    bin: sh\n    args: [-c, 'read -r x']\n    timeout_s: 10\nguarded_by: [ship-gate]\n";
        let script = generate(&parse(yaml).unwrap()).unwrap();
        let dir = scratch("stdin");
        let code = run_with_stdin(&script, &dir, b"x\n");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(code, 1, "{script}");
    }

    /// `touch` creates a file named by each argument, so the file names show
    /// what argv the program received: the quote and the spaces, verbatim.
    #[test]
    fn hostile_literal_args_reach_the_program_verbatim() {
        let yaml = "schema: action-contract/v1\ndoes: pass literal args\nsteps:\n  - id: quote\n    bin: touch\n    args: [\"it's\"]\n    timeout_s: 10\n  - id: break\n    bin: touch\n    args: [\"' touch PWNED '\"]\n    timeout_s: 10\nguarded_by: [ship-gate]\n";
        let script = generate(&parse(yaml).unwrap()).unwrap();
        let dir = scratch("hostile");
        let code = run_with_stdin(&script, &dir, b"");
        let quote = dir.join("it's").exists();
        let spaces = dir.join("' touch PWNED '").exists();
        let pwned = dir.join("PWNED").exists();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(code, 0, "{script}");
        assert!(quote, "argv lost the quote: {script}");
        assert!(spaces, "argv lost the quote or spaces: {script}");
        assert!(!pwned, "{script}");
    }
}
