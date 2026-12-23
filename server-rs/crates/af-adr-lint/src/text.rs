use std::collections::BTreeSet;

pub(crate) const DESK_SERVER_SRC_PREFIXES: [&str; 3] = [
    "server-rs/crates/af-desk-server/src/",
    "server-rs/crates/af-lsp-manager/src/",
    "server-rs/crates/af-desk-base/src/",
];

pub(crate) fn desk_server_src_relative(path: &str) -> Option<&str> {
    DESK_SERVER_SRC_PREFIXES
        .iter()
        .find_map(|prefix| path.strip_prefix(prefix))
}

pub fn is_word_start(bytes: &[u8], pos: usize) -> bool {
    pos == 0 || !(bytes[pos - 1].is_ascii_alphanumeric() || bytes[pos - 1] == b'_')
}

pub fn is_word_end(bytes: &[u8], pos: usize) -> bool {
    pos >= bytes.len() || !(bytes[pos].is_ascii_alphanumeric() || bytes[pos] == b'_')
}

pub fn first_added_in_span(
    start_line: usize,
    end_line: usize,
    added_lines: &BTreeSet<usize>,
) -> Option<usize> {
    added_lines.range(start_line..=end_line).next().copied()
}

pub fn split_top_level(input: &str, delim: u8) -> Vec<&str> {
    let bytes = input.as_bytes();
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut quote: Option<u8> = None;
    let mut paren_depth = 0usize;
    let mut brace_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut i = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if q == b'"' && b == b'\\' {
                i += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' | b'\'' => quote = Some(b),
            b'(' => paren_depth += 1,
            b')' => paren_depth = paren_depth.saturating_sub(1),
            b'{' => brace_depth += 1,
            b'}' => brace_depth = brace_depth.saturating_sub(1),
            b'[' => bracket_depth += 1,
            b']' => bracket_depth = bracket_depth.saturating_sub(1),
            c if c == delim && paren_depth == 0 && brace_depth == 0 && bracket_depth == 0 => {
                parts.push(&input[start..i]);
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    parts.push(&input[start..]);
    parts
}
