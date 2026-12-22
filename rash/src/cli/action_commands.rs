use crate::action_build::generate;
use crate::action_contract::{parse, ActionError};
use crate::gate_allowlist::{check_action, parse_allowlist};
use crate::models::{Error, Result};
use std::path::Path;

use super::gate_cmds::{write_executable_atomically, ALLOWLIST};

/// `bashrs action build <contract> -o <script>` (#1069): parse and validate the
/// action contract, check every step against the same allowlist that `gate build`
/// uses (#1129), check that every file a step writes is declared, generate the
/// work-step script, and write it atomically with mode 0755. Nothing is written, and nothing is left behind, when the contract,
/// the allowlist or a step is refused.
pub(crate) fn handle_action_build(contract: &Path, output: &Path) -> Result<()> {
    handle_action_build_with(contract, output, Path::new(ALLOWLIST))
}

fn handle_action_build_with(contract: &Path, output: &Path, allow_path: &Path) -> Result<()> {
    let refuse = |e: ActionError| Error::CommandFailed {
        message: format!("error: {}: {e}", contract.display()),
    };
    let text = std::fs::read_to_string(contract).map_err(|e| Error::CommandFailed {
        message: format!("error: {}: {e}", contract.display()),
    })?;
    let parsed = parse(&text).map_err(refuse)?;
    let allow_err = |e: &dyn std::fmt::Display| Error::CommandFailed {
        message: format!("error: {}: {e}", allow_path.display()),
    };
    let list = std::fs::read_to_string(allow_path)
        .map_err(|e| allow_err(&e))
        .and_then(|t| parse_allowlist(&t).map_err(|e| allow_err(&e)))?;
    check_action(&parsed.steps, &parsed.side_effects.paths, &list).map_err(|e| {
        Error::CommandFailed {
            message: format!("error: {}: {e}", contract.display()),
        }
    })?;

    let script = generate(&parsed).map_err(refuse)?;
    write_executable_atomically(output, script.as_bytes())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A three-step contract whose step at `refused` names `rm` (off the
    /// allowlist); the other steps name `m`, which is listed.
    fn three_steps_refusing_at(refused: usize) -> String {
        let steps: String = (0..3)
            .map(|i| {
                if i == refused {
                    format!("  - {{id: s{i}, bin: rm, args: [-rf, x], timeout_s: 10}}\n")
                } else {
                    format!("  - {{id: s{i}, bin: m, args: [-x], timeout_s: 10}}\n")
                }
            })
            .collect();
        format!(
            "schema: action-contract/v1\ndoes: build the bundle\nsteps:\n{steps}guarded_by: [ship-gate]\n"
        )
    }

    /// A step naming a binary off the allowlist must stop the build, whichever
    /// step it is: the check lives in `handle_action_build_with`, so removing it
    /// makes this write a file. The refused step is first, middle and last, so a
    /// check that looks at only one step fails here.
    #[test]
    fn action_unlisted_step_is_refused_before_any_file_is_written() {
        let d = tempfile::TempDir::new().unwrap();
        let allow = d.path().join("allowlist.yaml");
        std::fs::write(
            &allow,
            "schema: gate-allowlist/v1\nbins:\n  m: {flags: [\"-x\"]}\n",
        )
        .unwrap();
        for refused in 0..3 {
            let c = d.path().join(format!("bundle-{refused}.yaml"));
            std::fs::write(&c, three_steps_refusing_at(refused)).unwrap();
            let out = d.path().join(format!("bundle-{refused}.sh"));
            let err = handle_action_build_with(&c, &out, &allow).unwrap_err();
            let msg = err.to_string();
            assert!(msg.contains("`rm`"), "position {refused}: {msg}");
            assert!(
                msg.contains(&format!("`s{refused}`")),
                "position {refused}: {msg}"
            );
            assert!(!out.exists(), "position {refused}");
        }
    }
}
