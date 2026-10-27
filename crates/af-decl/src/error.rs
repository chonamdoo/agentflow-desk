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

/// Escape control and invisible format characters so a diagnostic stays one
/// printable line whatever a key or value contains (`\n`, ESC, BOM…).
pub fn one_line(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control()
                || matches!(c, '\u{feff}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}') =>
            {
                out.push_str(&format!("\\u{{{:04x}}}", u32::from(c)));
            }
            c => out.push(c),
        }
    }
    out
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
            message: one_line(&message),
        }
    }

    /// An error about a whole file (no line: e.g. a dangling symlink).
    pub fn file(file: &str, message: impl fmt::Display) -> DeclError {
        DeclError {
            file: file.to_owned(),
            line: 0,
            message: one_line(&message.to_string()),
        }
    }

    /// An error that is about no particular file (e.g. a missing profile).
    pub fn bare(message: impl fmt::Display) -> DeclError {
        DeclError {
            file: String::new(),
            line: 0,
            message: one_line(&message.to_string()),
        }
    }
}

impl fmt::Display for DeclError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let file = one_line(&self.file);
        if self.file.is_empty() {
            write!(f, "{}", self.message)
        } else if self.line == 0 {
            write!(f, "{file}: {}", self.message)
        } else {
            write!(f, "{file}:{}: {}", self.line, self.message)
        }
    }
}

impl std::error::Error for DeclError {}
