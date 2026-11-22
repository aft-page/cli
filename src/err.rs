/** One error type: a message (or already-printed) plus the exit code to use. */
use std::fmt;

#[derive(Debug, Clone)]
pub struct CliError {
    pub message: String,
    pub exit: i32,
    /// The command already printed the reason (a `fail()` + hint) — main stays quiet.
    pub printed: bool,
}

impl CliError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            exit: 1,
            printed: false,
        }
    }
    pub fn printed(exit: i32) -> Self {
        Self {
            message: String::new(),
            exit,
            printed: true,
        }
    }
}

impl fmt::Display for CliError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for CliError {}

impl From<String> for CliError {
    fn from(s: String) -> Self {
        CliError::new(s)
    }
}

impl From<&str> for CliError {
    fn from(s: &str) -> Self {
        CliError::new(s)
    }
}

pub type R<T> = Result<T, CliError>;

pub fn err<T>(message: impl Into<String>) -> R<T> {
    Err(CliError::new(message))
}
