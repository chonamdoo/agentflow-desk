//! The kit-provided lint gate kinds (design §32.x `feat/kit-lint-gates`):
//! the closed names shared by the profile schema and the verify engine.

use alloc::format;
use alloc::string::String;

pub const KINDS: [&str; 3] = ["diff-check", "size-limits", "secret-scan"];
pub const GATE_ID_PREFIX: &str = "lint.";
pub const DIFF_CHECK_RULES: [&str; 5] = [
    "trailing_whitespace",
    "space_before_tab",
    "conflict_marker",
    "missing_final_newline",
    "crlf",
];
pub const SIZE_LIMIT_KEYS: [&str; 4] = [
    "max_added_lines_per_file",
    "max_added_lines_total",
    "max_file_lines",
    "max_line_length",
];
pub const LIMIT_MAX: u64 = u32::MAX as u64;
pub const FINDINGS_SHOWN_MAX: usize = 200;

pub fn gate_id(kind: &str) -> String {
    format!("{GATE_ID_PREFIX}{kind}")
}

pub fn kind_of_gate_id(id: &str) -> Option<&'static str> {
    let kind = id.strip_prefix(GATE_ID_PREFIX)?;
    KINDS.into_iter().find(|k| *k == kind)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gate_ids_round_trip_for_every_kind_and_only_those() {
        for kind in KINDS {
            assert_eq!(kind_of_gate_id(&gate_id(kind)), Some(kind));
        }
        assert_eq!(kind_of_gate_id("lint.other"), None);
        assert_eq!(kind_of_gate_id("diff-check"), None);
    }
}
