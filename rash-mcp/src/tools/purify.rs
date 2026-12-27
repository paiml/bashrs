//! `purify`: what `bashrs purify` makes of a script.

use bashrs::bash_transpiler::source_purify::purify_source;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Refusal;

pub(super) const DESCRIPTION: &str = "Turn a bash script into POSIX sh that gives the same result \
on each run and can run twice. Returns the new script, every line that changed with the reason, \
and what the author should check. Refuses a script that sh cannot express, and names the line.";

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PurifyInput {
    /// The text of the bash script.
    pub source: String,
}

impl super::Input for PurifyInput {
    fn text(&self) -> &str {
        &self.source
    }
}

/// Whole lines that were rewritten.
#[derive(Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Change {
    /// The first of the lines in the original script, from 1.
    pub line: usize,
    pub before: String,
    pub after: String,
    pub reasons: Vec<String>,
}

#[derive(Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Warning {
    /// The line in the original script, from 1.
    pub line: usize,
    pub message: String,
}

#[derive(Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct PurifyOutput {
    /// The POSIX sh script.
    pub script: String,
    pub changes: Vec<Change>,
    pub warnings: Vec<Warning>,
}

/// The purified script.
///
/// # Errors
///
/// If the script does not parse, or does something that sh cannot do.
///
/// ```
/// use rash_mcp::tools::purify::{purify, PurifyInput};
///
/// let source = "#!/bin/bash\nmkdir /tmp/work\n".to_string();
/// let purified = purify(&PurifyInput { source }).expect("sh can do this");
/// assert_eq!(purified.script, "#!/bin/sh\nmkdir -p /tmp/work\n");
/// ```
pub fn purify(input: &PurifyInput) -> Result<PurifyOutput, Refusal> {
    let purified = purify_source(&input.source).map_err(|error| error.to_string())?;
    let changes = purified.changes.into_iter().map(|change| Change {
        line: change.line,
        before: change.before,
        after: change.after,
        reasons: change.reasons.iter().map(ToString::to_string).collect(),
    });
    let warnings = purified.warnings.into_iter().map(|warning| Warning {
        line: warning.line,
        message: warning.message,
    });
    Ok(PurifyOutput {
        script: purified.code,
        changes: changes.collect(),
        warnings: warnings.collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn purified(source: &str) -> Result<PurifyOutput, Refusal> {
        let source = source.to_string();
        purify(&PurifyInput { source })
    }

    #[test]
    fn test_1418_purify_tells_what_it_changed_and_why() {
        let output = purified("#!/bin/bash\necho hi\nrm $1\n").expect("purified");
        assert_eq!(output.changes.len(), 2);
        let change = &output.changes[1];
        assert_eq!((change.line, change.before.as_str()), (3, "rm $1"));
        assert_eq!(change.after, "rm -f \"$1\"");
        assert!(!change.reasons.is_empty());
        let warned = purified("x=$RANDOM\n").map(|p| p.warnings);
        assert!(!matches!(warned, Ok(w) if w.is_empty()));
    }

    #[test]
    fn test_1418_purify_names_the_line_it_refuses() {
        let refusal = purified("echo hi\nif true; then\n").expect_err("no `fi`");
        assert!(refusal.starts_with("line "), "{refusal}");
        let refusal = purified("echo hi\ncoproc cat\n").expect_err("no coproc in sh");
        assert!(refusal.contains("line 2"), "{refusal}");
    }
}
