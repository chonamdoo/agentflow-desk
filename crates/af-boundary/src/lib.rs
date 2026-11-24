//! Host write boundary (design §6, §7.1–§7.3; packaging r1 §6.2; multi r1 §2).
//!
//! - [`shell`]: POSIX shell words (static prefixes, redirections, nested
//!   scripts) — path text, not shell semantics.
//! - [`judge`]: the two pre-block rules over a normalized `HostEvent`.
//! - [`binding`]: session bindings, the ledger projection of INV-7(ii).
//! - [`snapshot`]: the leader's three axes and the tripwire comparison.
//! - [`spool`]: the per-ws command spool (redacted argv).
//! - [`repo`]: git on-disk pointers (no git process).
//! - [`comment`]: the comment checker over a tool call's changes (1b).
//!
//! The constants below are what `af boundary --dump-constants` exposes.
#![forbid(unsafe_code)]

pub mod binding;
pub mod comment;
pub mod judge;
pub mod repo;
pub mod shell;
pub mod snapshot;
pub mod spool;

/// Lifecycle verbs exempt from the pre-block rules. Must stay exactly these
/// four (AGENTS.md: no new command joins the exemption).
pub const LIFECYCLE_EXEMPT: [&str; 4] = ["continue", "run", "start", "status"];

/// Command names judged as the installed launcher.
pub const LAUNCHER_NAMES: [&str; 2] = ["af", "agent-flow"];

/// The verb carrying the own-abort privilege. It is not a lifecycle exemption.
pub const OWN_ABORT: &str = "abort";

/// The only two pre-block rules (AGENTS.md: do not add a third).
pub const PRE_BLOCK_RULES: [&str; 2] = ["destructive_command_reach", "protected_path_literal"];

/// CLI options that can name a checkout (design §6, #370): classified, and
/// judged as path literals by the hook / refused for another run inside a
/// linked worktree by the CLI. Not lifecycle exemptions.
pub const CHECKOUT_OPTIONS: [&str; 7] = [
    "--provision-root",
    "--root",
    "--run",
    "--run-dir",
    "--take-over",
    "--worktree",
    "composition validate <path>",
];

/// Branches `guard-protected-branch` keeps commits and pushes off (#169).
pub const PROTECTED_BRANCHES: [&str; 3] = ["develop", "main", "master"];

fn json_string_array(items: &[&str]) -> String {
    let quoted: Vec<String> = items.iter().map(|item| format!("\"{item}\"")).collect();
    format!("[{}]", quoted.join(", "))
}

/// `af_core::secret::FREE_STRING_FIELDS` as `[["Struct", "field"], …]`.
fn free_string_fields_json() -> String {
    let pairs: Vec<String> = af_core::secret::FREE_STRING_FIELDS
        .iter()
        .map(|(s, f)| format!("[\"{s}\", \"{f}\"]"))
        .collect();
    format!("[{}]", pairs.join(", "))
}

/// The INV-9 abort-only enumeration (design §32.x PR 15) as a JSON object.
fn abort_only_json() -> String {
    use af_core::recovery::{ABORT_ONLY_CONDITIONAL, ABORT_ONLY_REASONS, ABORT_ONLY_STATES};
    let conditional: Vec<String> = ABORT_ONLY_CONDITIONAL
        .iter()
        .map(|(reason, when)| format!("\"{reason}\": \"{when}\""))
        .collect();
    format!(
        "{{\"conditional\": {{{}}}, \"reasons\": {}, \"states\": {}}}",
        conditional.join(", "),
        json_string_array(ABORT_ONLY_REASONS),
        json_string_array(ABORT_ONLY_STATES),
    )
}

/// Every `blocked` reason (af-core's closed enum), sorted.
fn blocked_reasons_json() -> String {
    let mut reasons = af_core::decision::BLOCKED_REASONS.to_vec();
    af_core::sort::ord(&mut reasons);
    json_string_array(&reasons)
}

/// The constants as a JSON object with sorted keys and sorted arrays.
pub fn dump_constants_json() -> String {
    format!(
        "{{\"abort_only\": {}, \"blocked_reasons\": {}, \"checkout_options\": {}, \"free_string_fields\": {}, \"launcher_names\": {}, \"lifecycle_exempt\": {}, \"own_abort\": \"{}\", \"pre_block_rules\": {}, \"protected_branches\": {}, \"wait_states\": {}}}",
        abort_only_json(),
        blocked_reasons_json(),
        json_string_array(&CHECKOUT_OPTIONS),
        free_string_fields_json(),
        json_string_array(&LAUNCHER_NAMES),
        json_string_array(&LIFECYCLE_EXEMPT),
        OWN_ABORT,
        json_string_array(&PRE_BLOCK_RULES),
        json_string_array(&PROTECTED_BRANCHES),
        wait_states_json(),
    )
}

/// Every `wait.on` value (af-core's closed enum), sorted (§35 r1).
fn wait_states_json() -> String {
    let mut states = af_core::decision::WAIT_ON.to_vec();
    af_core::sort::ord(&mut states);
    json_string_array(&states)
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
