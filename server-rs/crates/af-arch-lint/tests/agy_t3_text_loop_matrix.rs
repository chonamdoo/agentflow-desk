#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_arch_lint::adapter::{AdapterInvocation, CheckAdapterViolation, run_check_adapter};

static MATRIX_SEQ: AtomicU64 = AtomicU64::new(1);

fn workspace_repo_root() -> PathBuf {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    fs::canonicalize(manifest_dir.join("../../..")).expect("canonical repo root")
}

fn temp_tree(label: &str) -> PathBuf {
    let n = MATRIX_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-arch-agy-t3-{label}-{}-{n}-{nanos}",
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
    fs::write(&full, body).expect("write file");
}

fn run_t3_adapter(
    repo_root: &Path,
    target_dir: &Path,
    rule_id: &str,
    mode: &str,
) -> Vec<CheckAdapterViolation> {
    let cmd = vec![
        ".agent-flow/checks/agy-no-text-driven-loop.sh".to_string(),
        "--mode".to_string(),
        mode.to_string(),
    ];
    let payload = run_check_adapter(&AdapterInvocation {
        repo_root,
        target_dir,
        rule_id,
        command: &cmd,
        timeout_sec: 30,
    })
    .expect("run t3 adapter");
    payload.violations
}

#[test]
fn t3_callsite_each_bypass_vector_is_individually_detected_with_exact_line() {
    let repo_root = workspace_repo_root();
    let bot = "server-rs/crates/af-desk-server/src/bot_chat_runner.rs";
    let room = "server-rs/crates/af-desk-server/src/room_runner.rs";
    let other = "server-rs/crates/af-desk-server/src/agy_routing.rs";
    let nested_examples = "server-rs/crates/af-desk-server/src/providers/examples/agy_route.rs";

    let cases: &[(&str, &str, usize, &str)] = &[
        (
            "unguarded-subagent",
            bot,
            2,
            "fn parse_subagent_plan(t: &str) {}\npub fn f(t: &str) { parse_subagent_plan(t); }\n",
        ),
        (
            "unguarded-room",
            room,
            2,
            "fn parse_room_response(t: &str) {}\npub fn f(t: &str) { parse_room_response(t); }\n",
        ),
        (
            "flipped-guard-subagent",
            bot,
            4,
            "fn parse_subagent_plan(t: &str) {}\npub fn f(r: BotRouting, t: &str) {\n    let m = r == BotRouting::DeskMcpTools;\n    if m { parse_subagent_plan(t); }\n}\n",
        ),
        (
            "weakened-or-guard",
            bot,
            5,
            "fn parse_subagent_plan(t: &str) {}\npub fn f(r: BotRouting, fb: bool, t: &str) {\n    let m = r == BotRouting::DeskMcpTools;\n    if !m || fb {\n        parse_subagent_plan(t);\n    }\n}\n",
        ),
        (
            "single-line-if-else",
            bot,
            4,
            "fn parse_subagent_plan(t: &str) -> Option<()> { None }\npub fn f(r: BotRouting, t: &str) -> Option<()> {\n    let m = r == BotRouting::DeskMcpTools;\n    if !m { None } else { parse_subagent_plan(t) }\n}\n",
        ),
        (
            "inline-if-then-open-else",
            bot,
            5,
            "fn parse_subagent_plan(t: &str) {}\npub fn f(r: BotRouting, t: &str) {\n    let m = r == BotRouting::DeskMcpTools;\n    if !m { let _ = 1; } else {\n        parse_subagent_plan(t);\n    }\n}\n",
        ),
        (
            "negated-ne-let",
            bot,
            5,
            "fn parse_subagent_plan(t: &str) {}\npub fn f(r: BotRouting, t: &str) {\n    let x = !(r != BotRouting::DeskMcpTools);\n    if x {\n        parse_subagent_plan(t);\n    }\n}\n",
        ),
        (
            "bool-eq-false-cond",
            bot,
            4,
            "fn parse_subagent_plan(t: &str) {}\npub fn f(r: BotRouting, t: &str) {\n    if (r != BotRouting::DeskMcpTools) == false {\n        parse_subagent_plan(t);\n    }\n}\n",
        ),
        (
            "constant-literal-provenance-response-tags",
            bot,
            5,
            "fn parse_subagent_plan(t: &str) {}\npub fn f(t: &str) {\n    let m = BotRouting::ResponseTags == BotRouting::DeskMcpTools;\n    if !m {\n        parse_subagent_plan(t);\n    }\n}\n",
        ),
        (
            "constant-literal-provenance-claude",
            bot,
            5,
            "fn parse_subagent_plan(t: &str) {}\npub fn f(t: &str) {\n    let m = SupportedProvider::Claude.descriptor().capabilities.bot_routing == BotRouting::DeskMcpTools;\n    if !m {\n        parse_subagent_plan(t);\n    }\n}\n",
        ),
        (
            "mut-flag-bitand-false",
            bot,
            6,
            "fn parse_subagent_plan(t: &str) {}\npub fn f(r: BotRouting, t: &str) {\n    let mut m = r == BotRouting::DeskMcpTools;\n    m &= false;\n    if !m {\n        parse_subagent_plan(t);\n    }\n}\n",
        ),
        (
            "tuple-shadow-flag",
            bot,
            6,
            "fn parse_subagent_plan(t: &str) {}\npub fn f(r: BotRouting, t: &str) {\n    let m = r == BotRouting::DeskMcpTools;\n    let (m, _) = (false, ());\n    if !m {\n        parse_subagent_plan(t);\n    }\n}\n",
        ),
        (
            "inline-two-arms-same-line",
            bot,
            4,
            "fn parse_subagent_plan(t: &str) {}\npub fn f(r: BotRouting, t: &str) {\n    match r {\n        BotRouting::ResponseTags => (), _ => parse_subagent_plan(t),\n    }\n}\n",
        ),
        (
            "or-pattern-block-arm",
            bot,
            5,
            "fn parse_subagent_plan(t: &str) {}\npub fn f(r: BotRouting, t: &str) {\n    match r {\n        BotRouting::DeskMcpTools | BotRouting::ResponseTags => {\n            parse_subagent_plan(t);\n        }\n    }\n}\n",
        ),
        (
            "cfg-test-struct-field-comma-does-not-swallow-prod",
            bot,
            6,
            "pub struct S {\n    #[cfg(test)]\n    pub probe: u8,\n}\nfn parse_subagent_plan(t: &str) {}\npub fn route(t: &str) { parse_subagent_plan(t); }\n",
        ),
        (
            "use-line-followed-by-call",
            bot,
            2,
            "fn parse_subagent_plan(t: &str) {}\nuse std::fmt; pub fn r(t: &str) { parse_subagent_plan(t); }\n",
        ),
        (
            "reexport-as-inside-allowlisted-file",
            bot,
            2,
            "fn parse_subagent_plan(t: &str) {}\npub(crate) use self::parse_subagent_plan as tag_plan;\n",
        ),
        (
            "pub-fn-visibility-forbidden",
            bot,
            1,
            "pub(crate) fn parse_subagent_plan(t: &str) {}\n",
        ),
        (
            "fn-pointer-assignment-alias",
            bot,
            5,
            "fn parse_subagent_plan(t: &str) {}\npub fn f(r: BotRouting, t: &str) {\n    let m = r == BotRouting::DeskMcpTools;\n    if !m {\n        let g = parse_subagent_plan;\n        let _ = g;\n    }\n}\n",
        ),
        (
            "other-file-import",
            other,
            1,
            "use crate::bot_chat_runner::parse_subagent_plan as p;\npub fn f(t: &str) { p(t); }\n",
        ),
        (
            "nested-src-examples-not-excluded",
            nested_examples,
            1,
            "pub fn f(t: &str) { crate::room_runner::parse_room_response(t); }\n",
        ),
        (
            "room-narrowed-mcp-else",
            room,
            7,
            "fn parse_room_response(t: &str) {}\npub fn f(r: BotRouting, extra: bool, t: &str) {\n    let m = r == BotRouting::DeskMcpTools;\n    if m && extra {\n        let _ = t;\n    } else {\n        parse_room_response(t);\n    }\n}\n",
        ),
        (
            "fn-boundary-resets-flag",
            bot,
            8,
            "fn parse_subagent_plan(t: &str) {}\npub fn first(r: BotRouting) -> bool {\n    let m = r == BotRouting::DeskMcpTools;\n    m\n}\npub fn second(m: bool, t: &str) {\n    if !m {\n        parse_subagent_plan(t);\n    }\n}\n",
        ),
    ];

    for (label, rel, expected_line, body) in cases {
        let dir = temp_tree(label);
        write_file(&dir, rel, body);
        let v = run_t3_adapter(&repo_root, &dir, "agy-no-text-driven-loop", "callsite");
        assert!(
            v.iter()
                .any(|item| item.path == *rel && item.line == *expected_line),
            "T3 callsite case '{label}' must report violation at {rel}:{expected_line} (got {v:?})"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    let clean_dir = temp_tree("t3-clean-plan-result-var");
    write_file(
        &clean_dir,
        bot,
        "fn parse_subagent_plan(t: &str) -> Option<String> { Some(t.to_string()) }\npub fn guarded(id: &str, t: &str) -> Option<String> {\n    let uses_mcp = SupportedProvider::from_id(id)\n        .is_ok_and(|p| p.descriptor().capabilities.bot_routing == BotRouting::DeskMcpTools);\n    if !uses_mcp {\n        let plan = parse_subagent_plan(t);\n        return plan;\n    }\n    None\n}\npub fn other(plan: &str) -> &str { plan }\n",
    );
    let clean_v = run_t3_adapter(
        &repo_root,
        &clean_dir,
        "agy-no-text-driven-loop",
        "callsite",
    );
    assert!(
        clean_v.is_empty(),
        "clean guarded call + unrelated 'plan' variable must pass (got {clean_v:?})"
    );
    let _ = fs::remove_dir_all(&clean_dir);
}

#[test]
fn t3_descriptor_each_bypass_vector_is_individually_detected() {
    let repo_root = workspace_repo_root();
    let agy_rel = "server-rs/crates/af-desk-server/src/providers/agy.rs";

    let cases: &[(&str, &str)] = &[
        (
            "desc-response-tags",
            "pub const C: Caps = Caps { bot_routing: BotRouting::ResponseTags, text_only_one_shot: false };\n",
        ),
        (
            "desc-text-only-true",
            "pub const C: Caps = Caps { bot_routing: BotRouting::DeskMcpTools, text_only_one_shot: true };\n",
        ),
        (
            "desc-text-only-not-false",
            "pub const C: Caps = Caps { bot_routing: BotRouting::DeskMcpTools, text_only_one_shot: !false };\n",
        ),
        (
            "desc-text-only-omitted-default",
            "pub const C: Caps = Caps { bot_routing: BotRouting::DeskMcpTools, ..Default::default() };\n",
        ),
    ];

    for (label, body) in cases {
        let dir = temp_tree(label);
        write_file(&dir, agy_rel, body);
        let v = run_t3_adapter(
            &repo_root,
            &dir,
            "agy-descriptor-no-text-proxy",
            "descriptor",
        );
        assert!(
            !v.is_empty(),
            "T3 descriptor case '{label}' must trigger violation (got none)"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
