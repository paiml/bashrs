//! Action script generator (`action-contract/v1`, generator schema 1).
//!
//! A validated action contract goes in, a work-step script comes out. Actions
//! do the work that gates may not, so the script never prints a verdict line:
//! it runs the steps in order and its exit code is the failing step's code.
//! The text is a pure function of the contract: no clock, host or path.

use crate::action_contract::{ActionContract, ActionError};
use crate::gate_build::q;
use crate::gate_contract::Arg;
use std::fmt::Write;

/// Generator schema version written to the header (not the bashrs release).
pub const SCHEMA_VERSION: u32 = 1;

/// Generate the work-step script for an action. The contract is re-validated,
/// so a caller cannot hand the generator an unchecked one.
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

/// One step: an argv array, then a timed run with no stdin. Under `set -e` a
/// failing step ends the script with its own exit code.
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
}
