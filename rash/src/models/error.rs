use thiserror::Error;

pub type Result<T> = std::result::Result<T, Error>;
pub type RashResult<T> = Result<T>;
pub type RashError = Error;

#[derive(Error, Debug)]
pub enum Error {
    #[error("Parse error: {0}")]
    Parse(#[from] syn::Error),

    #[error("AST validation error: {0}")]
    Validation(String),

    #[error("IR generation error: {0}")]
    IrGeneration(String),

    #[error("Verification error: {0}")]
    Verification(String),

    #[error("Code emission error: {0}")]
    Emission(String),

    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("Format error: {0}")]
    Format(#[from] std::fmt::Error),

    #[error("Internal error: {0}")]
    Internal(String),

    #[error("ShellCheck validation error: {0}")]
    ShellCheckValidation(#[from] Box<crate::validation::ValidationError>),

    #[error("Validation error: {0}")]
    #[allow(clippy::enum_variant_names)]
    ValidationError(String),

    #[error("Unsupported feature: {0}")]
    Unsupported(String),

    /// Issue #84: Command failed with helpful message
    #[error("{message}")]
    CommandFailed { message: String },

    /// Rich error with file path and source code context for diagnostics
    #[error("{inner}")]
    WithContext {
        #[source]
        inner: Box<Error>,
        file: Option<String>,
        source_code: Option<String>,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_stage_errors_display_their_prefix() {
        assert_eq!(
            Error::Validation("m".into()).to_string(),
            "AST validation error: m"
        );
        assert_eq!(
            Error::ValidationError("r".into()).to_string(),
            "Validation error: r"
        );
        assert_eq!(
            Error::IrGeneration("n".into()).to_string(),
            "IR generation error: n"
        );
        assert_eq!(
            Error::Verification("u".into()).to_string(),
            "Verification error: u"
        );
        assert_eq!(
            Error::Emission("e".into()).to_string(),
            "Code emission error: e"
        );
        assert_eq!(
            Error::Unsupported("f".into()).to_string(),
            "Unsupported feature: f"
        );
        assert_eq!(Error::Internal("c".into()).to_string(), "Internal error: c");
    }

    #[test]
    fn test_command_failed_display_is_message_only() {
        let err = Error::CommandFailed {
            message: "exited 2".into(),
        };
        assert_eq!(err.to_string(), "exited 2");
    }

    #[test]
    fn test_with_context_display_shows_inner_text_only() {
        let err = Error::WithContext {
            inner: Box::new(Error::Internal("x".into())),
            file: Some("a.rs".into()),
            source_code: None,
        };
        assert_eq!(err.to_string(), "Internal error: x");
    }
}
