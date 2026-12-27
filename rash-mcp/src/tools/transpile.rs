//! `transpile`: a shell script from a subset of Rust, as `bashrs build` writes it.

use bashrs::Config;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Refusal;

pub(super) const DESCRIPTION: &str = "Turn a program in a small subset of Rust into a POSIX sh \
script. The program is one file with `fn main`; a call to an unknown function is a call to the \
command of that name. Refuses what has no exact meaning in a shell.";

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TranspileInput {
    /// The Rust source text.
    pub source: String,
}

impl super::Input for TranspileInput {
    // A long chain such as `a + a + …` is a deep tree. One of this length fits in the stack.
    const MAX_BYTES: usize = 64 * 1024;

    fn text(&self) -> &str {
        &self.source
    }
}

#[derive(Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct TranspileOutput {
    /// The POSIX sh script.
    pub script: String,
}

/// The shell script for a Rust program.
///
/// # Errors
///
/// If the text is not Rust, or uses something that has no exact meaning in a shell.
///
/// ```
/// use rash_mcp::tools::transpile::{transpile, TranspileInput};
///
/// let source = "fn main() { let greeting = \"hi\"; echo(greeting); }".to_string();
/// let output = transpile(&TranspileInput { source }).expect("a script");
/// assert!(output.script.contains("greeting='hi'") || output.script.contains("greeting=hi"));
/// ```
pub fn transpile(input: &TranspileInput) -> Result<TranspileOutput, Refusal> {
    let script = bashrs::transpile(&input.source, &Config::default());
    let script = script.map_err(|error| error.to_string())?;
    Ok(TranspileOutput { script })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_1418_transpile_refuses_with_the_reason() {
        let transpiled = |source: &str| {
            let source = source.to_string();
            transpile(&TranspileInput { source })
        };
        let refusal = transpiled("fn main() { let x = std::fs::read(\"a\"); }");
        let refusal = refusal.expect_err("no shell command has this name");
        assert!(refusal.contains("std::fs::read"), "{refusal}");
        assert!(transpiled("not rust").is_err());
    }
}
