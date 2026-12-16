use crate::action_build::generate;
use crate::action_contract::{parse, ActionError};
use crate::models::{Error, Result};
use std::path::Path;

use super::gate_cmds::write_executable_atomically;

/// `bashrs action build <contract> -o <script>` (#1069): parse and validate the
/// action contract, generate the work-step script, and write it atomically with
/// mode 0755. Nothing is written, and nothing is left behind, when the contract
/// is unreadable or refused.
pub(crate) fn handle_action_build(contract: &Path, output: &Path) -> Result<()> {
    let refuse = |e: ActionError| Error::CommandFailed {
        message: format!("error: {}: {e}", contract.display()),
    };
    let text = std::fs::read_to_string(contract).map_err(|e| Error::CommandFailed {
        message: format!("error: {}: {e}", contract.display()),
    })?;
    let parsed = parse(&text).map_err(refuse)?;
    let script = generate(&parsed).map_err(refuse)?;
    write_executable_atomically(output, script.as_bytes())?;
    Ok(())
}
