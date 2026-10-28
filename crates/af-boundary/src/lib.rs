//! Host write boundary constants (design §6, §7.2; packaging r1 §6.2).
//!
//! The judge itself (shell word parser, realpath bare judgement, own-abort,
//! tripwire) arrives in later stage-1 PRs. This crate already owns the
//! constants so that `af boundary --dump-constants` exposes them to the
//! black-box guards.
#![forbid(unsafe_code)]

/// Lifecycle verbs exempt from the pre-block rules. Must stay exactly these
/// four (AGENTS.md: no new command joins the exemption).
pub const LIFECYCLE_EXEMPT: [&str; 4] = ["continue", "run", "start", "status"];

/// Command names judged as the installed launcher.
pub const LAUNCHER_NAMES: [&str; 2] = ["af", "agent-flow"];

/// The verb carrying the own-abort privilege. It is not a lifecycle exemption.
pub const OWN_ABORT: &str = "abort";

/// The only two pre-block rules (AGENTS.md: do not add a third).
pub const PRE_BLOCK_RULES: [&str; 2] = ["destructive_command_reach", "protected_path_literal"];

fn json_string_array(items: &[&str]) -> String {
    let quoted: Vec<String> = items.iter().map(|item| format!("\"{item}\"")).collect();
    format!("[{}]", quoted.join(", "))
}

/// The constants as a JSON object with sorted keys and sorted arrays.
pub fn dump_constants_json() -> String {
    format!(
        "{{\"launcher_names\": {}, \"lifecycle_exempt\": {}, \"own_abort\": \"{}\", \"pre_block_rules\": {}}}",
        json_string_array(&LAUNCHER_NAMES),
        json_string_array(&LIFECYCLE_EXEMPT),
        OWN_ABORT,
        json_string_array(&PRE_BLOCK_RULES),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_sorted_plain(items: &[&str]) -> bool {
        items.windows(2).all(|pair| pair[0] < pair[1])
            && items.iter().all(|item| {
                item.bytes()
                    .all(|b| b.is_ascii_lowercase() || b == b'-' || b == b'_')
            })
    }

    #[test]
    fn constants_are_sorted_and_need_no_json_escaping() {
        assert!(is_sorted_plain(&LIFECYCLE_EXEMPT));
        assert!(is_sorted_plain(&LAUNCHER_NAMES));
        assert!(is_sorted_plain(&PRE_BLOCK_RULES));
        assert!(is_sorted_plain(&[OWN_ABORT]));
    }

    #[test]
    fn own_abort_is_not_a_lifecycle_exemption() {
        assert!(!LIFECYCLE_EXEMPT.contains(&OWN_ABORT));
    }

    #[test]
    fn dump_is_a_single_json_object() {
        let dump = dump_constants_json();
        assert!(dump.starts_with('{') && dump.ends_with('}'));
        assert!(
            dump.contains("\"lifecycle_exempt\": [\"continue\", \"run\", \"start\", \"status\"]")
        );
    }
}
