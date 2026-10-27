//! The one diagnostic shape: `<file>:<line>: [<path>: ]<message>` (#300).

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeclError {
    /// The file as the caller named it; empty for errors about no file.
    pub file: String,
    /// 1-based line; 0 for errors about no file.
    pub line: usize,
    /// Message, already prefixed with the key path when there is one.
    pub message: String,
}

impl DeclError {
    pub fn at(file: &str, line: usize, path: &str, message: impl fmt::Display) -> DeclError {
        let message = if path.is_empty() {
            message.to_string()
        } else {
            format!("{path}: {message}")
        };
        DeclError {
            file: file.to_owned(),
            line,
            message,
        }
    }

    /// An error that is about no particular file (e.g. a missing profile).
    pub fn bare(message: impl fmt::Display) -> DeclError {
        DeclError {
            file: String::new(),
            line: 0,
            message: message.to_string(),
        }
    }
}

impl fmt::Display for DeclError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.file.is_empty() {
            write!(f, "{}", self.message)
        } else {
            write!(f, "{}:{}: {}", self.file, self.line, self.message)
        }
    }
}

impl std::error::Error for DeclError {}
