#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_arch_lint::adapter::CheckPayload;
use af_arch_lint::routing_boundary::{ROUTING_BOUNDARY_RULE_ID, run_routing_boundary_check};

static SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_tree(label: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-arch-routing-boundary-{label}-{}-{n}-{ns}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn write_file(root: &Path, rel: &str, body: &str) {
    let full = root.join(rel);
    if let Some(parent) = full.parent() {
        fs::create_dir_all(parent).expect("create parent");
    }
    fs::write(full, body).expect("write fixture");
}

fn repo_root() -> PathBuf {
    fs::canonicalize(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .expect("canonical repo root")
}

#[test]
fn positive_runtime_routing_calls_and_agy_descriptor_pass() {
    let dir = temp_tree("pos");
    write_file(
        &dir,
        "server-rs/crates/af-desk-server/src/providers/agy.rs",
        r#"pub fn desc() -> Capabilities {
    Capabilities {
        bot_routing: BotRouting::DeskMcpTools,
        auto_fallback: false,
    }
}"#,
    );
    write_file(
        &dir,
        "server-rs/crates/af-desk-server/src/room_runner.rs",
        r#"pub fn dispatch(raw: &str, routing: BotRouting) {
    let _ = parse_room_response(raw, routing);
}

#[cfg(test)]
mod tests {
    #[test]
    fn allows_response_tags_in_cfg_test() {
        let _ = parse_room_response("ok", BotRouting::ResponseTags);
    }
}"#,
    );
    write_file(
        &dir,
        "server-rs/crates/af-desk-server/src/bot_chat_runner.rs",
        r#"pub fn plan(out: &str, slots: &[Slot], routing: BotRouting) {
    let _ = parse_subagent_plan(out, slots, routing);
}

#[cfg(test)]
mod tests {
    #[test]
    fn allows_subagent_tags_in_cfg_test() {
        let _ = parse_subagent_plan("ok", &[], BotRouting::ResponseTags);
    }
}"#,
    );

    let payload = run_routing_boundary_check(&dir, ROUTING_BOUNDARY_RULE_ID).expect("run check");
    assert!(
        payload.violations.is_empty(),
        "expected 0 violations, got {:?}",
        payload.violations
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn negative_hardcoded_response_tags_unguarded_calls_and_bad_agy_descriptor_fail() {
    let dir = temp_tree("neg");
    write_file(
        &dir,
        "server-rs/crates/af-desk-server/src/providers/agy.rs",
        r#"pub fn desc() -> Capabilities {
    Capabilities {
        bot_routing: BotRouting::ResponseTags,
        auto_fallback: false,
    }
}"#,
    );
    write_file(
        &dir,
        "server-rs/crates/af-desk-server/src/room_runner.rs",
        r#"pub fn bad_hardcoded(raw: &str) {
    let _ = parse_room_response(raw, BotRouting::ResponseTags);
}

pub fn bad_unguarded(raw: &str) {
    let _ = parse_room_response(raw);
}"#,
    );
    write_file(
        &dir,
        "server-rs/crates/af-desk-server/src/bot_chat_runner.rs",
        r#"pub fn bad_hardcoded_plan(out: &str, slots: &[Slot]) {
    let _ = parse_subagent_plan(out, slots, BotRouting::ResponseTags);
}

pub fn bad_unguarded_plan(out: &str, slots: &[Slot]) {
    let _ = parse_subagent_plan(out, slots);
}"#,
    );

    let payload = run_routing_boundary_check(&dir, ROUTING_BOUNDARY_RULE_ID).expect("run check");
    assert_eq!(payload.violations.len(), 5, "got {:?}", payload.violations);
    assert!(
        payload
            .violations
            .iter()
            .any(|v| v.path.ends_with("providers/agy.rs")
                && v.message.contains("BotRouting::DeskMcpTools"))
    );
    assert!(
        payload
            .violations
            .iter()
            .any(|v| v.path.ends_with("room_runner.rs")
                && v.line == 2
                && v.message.contains("BotRouting::ResponseTags"))
    );
    assert!(
        payload
            .violations
            .iter()
            .any(|v| v.path.ends_with("room_runner.rs")
                && v.line == 6
                && v.message.contains("runtime-derived routing argument"))
    );
    assert!(
        payload
            .violations
            .iter()
            .any(|v| v.path.ends_with("bot_chat_runner.rs")
                && v.line == 2
                && v.message.contains("BotRouting::ResponseTags"))
    );
    assert!(
        payload
            .violations
            .iter()
            .any(|v| v.path.ends_with("bot_chat_runner.rs")
                && v.line == 6
                && v.message.contains("runtime-derived routing argument"))
    );

    let bin = env!("CARGO_BIN_EXE_af-arch-lint");
    let out = Command::new(bin)
        .args(["routing-check", "--strict"])
        .arg(&dir)
        .output()
        .expect("run af-arch-lint routing-check");
    assert_eq!(out.status.code(), Some(1));
    let cli_payload: CheckPayload =
        serde_json::from_slice(&out.stdout).expect("parse cli json payload");
    assert_eq!(cli_payload.violations.len(), 5);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn current_repo_agy_descriptor_and_room_runner_satisfy_routing_boundary() {
    let root = repo_root();
    let payload =
        run_routing_boundary_check(&root, ROUTING_BOUNDARY_RULE_ID).expect("check repo root");
    let non_locked_violations: Vec<_> = payload
        .violations
        .iter()
        .filter(|v| !v.path.ends_with("bot_chat_runner.rs"))
        .collect();
    assert!(
        non_locked_violations.is_empty(),
        "unexpected routing-boundary violations outside locked bot_chat_runner.rs: {non_locked_violations:?}"
    );
}
