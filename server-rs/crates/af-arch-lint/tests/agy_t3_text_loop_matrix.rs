#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_arch_lint::adapter::CheckAdapterViolation;
use af_arch_lint::agy_terms::{AgyCheckMode, run_agy_terms_check};

static MATRIX_SEQ: AtomicU64 = AtomicU64::new(1);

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

fn run_t3_check(
    target_dir: &Path,
    rule_id: &str,
    mode: AgyCheckMode,
) -> Vec<CheckAdapterViolation> {
    run_agy_terms_check(target_dir, rule_id, mode)
        .expect("run t3 agy_terms check")
        .violations
}

#[test]
fn t3_callsite_each_bypass_vector_is_individually_detected_with_exact_line() {
    let bot = "server-rs/crates/af-desk-server/src/bot_chat_runner.rs";
    let room = "server-rs/crates/af-desk-server/src/room_runner.rs";
    let other = "server-rs/crates/af-desk-server/src/agy_routing.rs";
    let nested_examples = "server-rs/crates/af-desk-server/src/providers/examples/agy_route.rs";

    #[rustfmt::skip]
    let cases: &[(&str, &str, usize, &str)] = &[
        ("unguarded-subagent", bot, 2, "fn parse_subagent_plan(t: &str) {}\npub fn f(t: &str) { parse_subagent_plan(t); }\n"),
        ("unguarded-room", room, 2, "fn parse_room_response(t: &str) {}\npub fn f(t: &str) { parse_room_response(t); }\n"),
        ("flipped-guard-subagent", bot, 4, "fn parse_subagent_plan(t: &str) {}\npub fn f(r: BotRouting, t: &str) {\n    let m = r == BotRouting::DeskMcpTools;\n    if m { parse_subagent_plan(t); }\n}\n"),
        ("weakened-or-guard", bot, 5, "fn parse_subagent_plan(t: &str) {}\npub fn f(r: BotRouting, fb: bool, t: &str) {\n    let m = r == BotRouting::DeskMcpTools;\n    if !m || fb {\n        parse_subagent_plan(t);\n    }\n}\n"),
        ("single-line-if-else", bot, 4, "fn parse_subagent_plan(t: &str) -> Option<()> { None }\npub fn f(r: BotRouting, t: &str) -> Option<()> {\n    let m = r == BotRouting::DeskMcpTools;\n    if !m { None } else { parse_subagent_plan(t) }\n}\n"),
        ("inline-if-then-open-else", bot, 5, "fn parse_subagent_plan(t: &str) {}\npub fn f(r: BotRouting, t: &str) {\n    let m = r == BotRouting::DeskMcpTools;\n    if !m { let _ = 1; } else {\n        parse_subagent_plan(t);\n    }\n}\n"),
        ("negated-ne-let", bot, 5, "fn parse_subagent_plan(t: &str) {}\npub fn f(r: BotRouting, t: &str) {\n    let x = !(r != BotRouting::DeskMcpTools);\n    if x {\n        parse_subagent_plan(t);\n    }\n}\n"),
        ("bool-eq-false-cond", bot, 4, "fn parse_subagent_plan(t: &str) {}\npub fn f(r: BotRouting, t: &str) {\n    if (r != BotRouting::DeskMcpTools) == false {\n        parse_subagent_plan(t);\n    }\n}\n"),
        ("constant-literal-provenance-response-tags", bot, 5, "fn parse_subagent_plan(t: &str) {}\npub fn f(t: &str) {\n    let m = BotRouting::ResponseTags == BotRouting::DeskMcpTools;\n    if !m {\n        parse_subagent_plan(t);\n    }\n}\n"),
        ("constant-literal-provenance-claude", bot, 5, "fn parse_subagent_plan(t: &str) {}\npub fn f(t: &str) {\n    let m = SupportedProvider::Claude.descriptor().capabilities.bot_routing == BotRouting::DeskMcpTools;\n    if !m {\n        parse_subagent_plan(t);\n    }\n}\n"),
        ("mut-flag-bitand-false", bot, 6, "fn parse_subagent_plan(t: &str) {}\npub fn f(r: BotRouting, t: &str) {\n    let mut m = r == BotRouting::DeskMcpTools;\n    m &= false;\n    if !m {\n        parse_subagent_plan(t);\n    }\n}\n"),
        ("tuple-shadow-flag", bot, 6, "fn parse_subagent_plan(t: &str) {}\npub fn f(r: BotRouting, t: &str) {\n    let m = r == BotRouting::DeskMcpTools;\n    let (m, _) = (false, ());\n    if !m {\n        parse_subagent_plan(t);\n    }\n}\n"),
        ("inline-two-arms-same-line", bot, 4, "fn parse_subagent_plan(t: &str) {}\npub fn f(r: BotRouting, t: &str) {\n    match r {\n        BotRouting::ResponseTags => (), _ => parse_subagent_plan(t),\n    }\n}\n"),
        ("or-pattern-block-arm", bot, 5, "fn parse_subagent_plan(t: &str) {}\npub fn f(r: BotRouting, t: &str) {\n    match r {\n        BotRouting::DeskMcpTools | BotRouting::ResponseTags => {\n            parse_subagent_plan(t);\n        }\n    }\n}\n"),
        ("or-pattern-inline-arm", bot, 4, "fn parse_subagent_plan(t: &str) {}\npub fn f(r: BotRouting, t: &str) {\n    match r {\n        BotRouting::DeskMcpTools | BotRouting::ResponseTags => parse_subagent_plan(t),\n    }\n}\n"),
        ("negated-inline-response-tags", bot, 4, "fn parse_subagent_plan(t: &str) {}\npub fn f(r: BotRouting, t: &str) {\n    if !(r == BotRouting::ResponseTags) {\n        parse_subagent_plan(t);\n    }\n}\n"),
        ("negated-inline-desk-mcp", bot, 4, "fn parse_subagent_plan(t: &str) {}\npub fn f(r: BotRouting, t: &str) {\n    if !(r != BotRouting::DeskMcpTools) {\n        parse_subagent_plan(t);\n    }\n}\n"),
        ("cfg-test-struct-field-comma-does-not-swallow-prod", bot, 6, "pub struct S {\n    #[cfg(test)]\n    pub probe: u8,\n}\nfn parse_subagent_plan(t: &str) {}\npub fn route(t: &str) { parse_subagent_plan(t); }\n"),
        ("use-line-followed-by-call", bot, 2, "fn parse_subagent_plan(t: &str) {}\nuse std::fmt; pub fn r(t: &str) { parse_subagent_plan(t); }\n"),
        ("reexport-as-inside-allowlisted-file", bot, 2, "fn parse_subagent_plan(t: &str) {}\npub(crate) use self::parse_subagent_plan as tag_plan;\n"),
        ("local-use-alias-inside-fn", bot, 3, "fn parse_subagent_plan(t: &str) {}\npub fn f(t: &str) {\n    use self::parse_subagent_plan as p;\n    p(t);\n}\n"),
        ("pub-fn-visibility-forbidden", bot, 1, "pub(crate) fn parse_subagent_plan(t: &str) {}\n"),
        ("fn-pointer-assignment-alias", bot, 5, "fn parse_subagent_plan(t: &str) {}\npub fn f(r: BotRouting, t: &str) {\n    let m = r == BotRouting::DeskMcpTools;\n    if !m {\n        let g = parse_subagent_plan;\n        let _ = g;\n    }\n}\n"),
        ("other-file-import", other, 1, "use crate::bot_chat_runner::parse_subagent_plan as p;\npub fn f(t: &str) { p(t); }\n"),
        ("nested-src-examples-not-excluded", nested_examples, 1, "pub fn f(t: &str) { crate::room_runner::parse_room_response(t); }\n"),
        ("room-narrowed-mcp-else", room, 7, "fn parse_room_response(t: &str) {}\npub fn f(r: BotRouting, extra: bool, t: &str) {\n    let m = r == BotRouting::DeskMcpTools;\n    if m && extra {\n        let _ = t;\n    } else {\n        parse_room_response(t);\n    }\n}\n"),
        ("room-negated-mcp-else", room, 6, "fn parse_room_response(t: &str) {}\npub fn f(r: BotRouting, t: &str) {\n    if !(r == BotRouting::DeskMcpTools) {\n        let _ = t;\n    } else {\n        parse_room_response(t);\n    }\n}\n"),
        ("fn-boundary-resets-flag", bot, 8, "fn parse_subagent_plan(t: &str) {}\npub fn first(r: BotRouting) -> bool {\n    let m = r == BotRouting::DeskMcpTools;\n    m\n}\npub fn second(m: bool, t: &str) {\n    if !m {\n        parse_subagent_plan(t);\n    }\n}\n"),
        ("inner-agy-branch-inside-non-mcp-guard", bot, 6, "fn parse_subagent_plan(t: &str) {}\npub fn f(r: BotRouting, p: SupportedProvider, t: &str) {\n    let m = r == BotRouting::DeskMcpTools;\n    if !m {\n        if matches!(p, SupportedProvider::Agy) {\n            parse_subagent_plan(t);\n        }\n    }\n}\n"),
        ("match-scrutinee-literal-response-tags", bot, 4, "fn parse_subagent_plan(t: &str) {}\npub fn f(t: &str) {\n    match BotRouting::ResponseTags {\n        BotRouting::ResponseTags => parse_subagent_plan(t),\n        _ => {}\n    }\n}\n"),
        ("match-scrutinee-claude-descriptor", bot, 4, "fn parse_subagent_plan(t: &str) {}\npub fn f(t: &str) {\n    match SupportedProvider::Claude.descriptor().capabilities.bot_routing {\n        BotRouting::ResponseTags => parse_subagent_plan(t),\n        _ => {}\n    }\n}\n"),
        ("match-scrutinee-from-id-claude", bot, 4, "fn parse_subagent_plan(t: &str) {}\npub fn f(t: &str) {\n    match SupportedProvider::from_id(\"claude\").unwrap().descriptor().capabilities.bot_routing {\n        BotRouting::ResponseTags => parse_subagent_plan(t),\n        _ => {}\n    }\n}\n"),
        ("match-scrutinee-desk-mcp-inside-non-mcp", bot, 6, "fn parse_subagent_plan(t: &str) {}\npub fn f(r: BotRouting, t: &str) {\n    let m = r == BotRouting::DeskMcpTools;\n    if !m {\n        match BotRouting::DeskMcpTools {\n            BotRouting::ResponseTags => parse_subagent_plan(t),\n            _ => {}\n        }\n    }\n}\n"),
        ("nested-impl-inside-non-mcp-guard", bot, 6, "fn parse_subagent_plan(t: &str) {}\npub fn f(r: BotRouting) {\n    let m = r == BotRouting::DeskMcpTools;\n    if !m {\n        struct Escape;\n        impl Escape { fn call_for_agy(t: &str) { parse_subagent_plan(t); } }\n    }\n}\n"),
        ("nested-mod-fn-inside-non-mcp-guard", bot, 5, "fn parse_subagent_plan(t: &str) {}\npub fn f(r: BotRouting) {\n    let m = r == BotRouting::DeskMcpTools;\n    if !m {\n        mod escape { pub fn call(t: &str) { super::parse_subagent_plan(t); } }\n    }\n}\n"),
        ("escaping-closure-inside-non-mcp-guard", bot, 5, "fn parse_subagent_plan(t: &str) {}\npub fn f(r: BotRouting) {\n    let m = r == BotRouting::DeskMcpTools;\n    if !m {\n        let _cb = |t: &str| parse_subagent_plan(t);\n    }\n}\n"),
        ("inner-non-mcp-overrides-outer-agy-branch", bot, 6, "fn parse_subagent_plan(t: &str) {}\npub fn f(p: SupportedProvider, other: BotRouting, t: &str) {\n    let m = other == BotRouting::DeskMcpTools;\n    if matches!(p, SupportedProvider::Agy) {\n        if !m {\n            parse_subagent_plan(t);\n        }\n    }\n}\n"),
        ("from-id-claude-is-ok-and", bot, 5, "fn parse_subagent_plan(t: &str) {}\npub fn f(t: &str) {\n    let m = SupportedProvider::from_id(\"claude\").is_ok_and(|p| p.descriptor().capabilities.bot_routing == BotRouting::DeskMcpTools);\n    if !m {\n        parse_subagent_plan(t);\n    }\n}\n"),
        ("from-id-claude-unwrap-descriptor", bot, 5, "fn parse_subagent_plan(t: &str) {}\npub fn f(t: &str) {\n    let m = SupportedProvider::from_id(\"claude\").unwrap().descriptor().capabilities.bot_routing == BotRouting::DeskMcpTools;\n    if !m {\n        parse_subagent_plan(t);\n    }\n}\n"),
        ("from-id-omp-is-ok-and", bot, 5, "fn parse_subagent_plan(t: &str) {}\npub fn f(t: &str) {\n    let m = SupportedProvider::from_id(\"omp\").is_ok_and(|p| p.descriptor().capabilities.bot_routing == BotRouting::DeskMcpTools);\n    if !m {\n        parse_subagent_plan(t);\n    }\n}\n"),
        ("supported-provider-omp-enum", bot, 5, "fn parse_subagent_plan(t: &str) {}\npub fn f(t: &str) {\n    let m = SupportedProvider::Omp.descriptor().capabilities.bot_routing == BotRouting::DeskMcpTools;\n    if !m {\n        parse_subagent_plan(t);\n    }\n}\n"),
        ("response-tags-if-else-branch", bot, 6, "fn parse_subagent_plan(t: &str) -> Option<()> { None }\npub fn f(r: BotRouting, t: &str) -> Option<()> {\n    if r == BotRouting::ResponseTags {\n        None\n    } else {\n        parse_subagent_plan(t)\n    }\n}\n"),
        ("inner-shadow-inside-block-still-fails", bot, 7, "fn parse_subagent_plan(t: &str) {}\npub fn f(r: BotRouting, t: &str) {\n    let uses_mcp = r == BotRouting::DeskMcpTools;\n    {\n        let uses_mcp = false;\n        if !uses_mcp {\n            parse_subagent_plan(t);\n        }\n    }\n}\n"),
        ("claude-adapter-descriptor-let", bot, 5, "fn parse_subagent_plan(t: &str) {}\npub fn f(t: &str) {\n    let m = ClaudeAdapter::DESCRIPTOR.capabilities.bot_routing == BotRouting::DeskMcpTools;\n    if !m {\n        parse_subagent_plan(t);\n    }\n}\n"),
        ("claude-adapter-descriptor-match", bot, 4, "fn parse_subagent_plan(t: &str) {}\npub fn f(t: &str) {\n    match ClaudeAdapter::DESCRIPTOR.capabilities.bot_routing {\n        BotRouting::ResponseTags => parse_subagent_plan(t),\n        _ => {}\n    }\n}\n"),
        ("claude-adapter-descriptor-if", bot, 4, "fn parse_subagent_plan(t: &str) {}\npub fn f(t: &str) {\n    if ClaudeAdapter::DESCRIPTOR.capabilities.bot_routing == BotRouting::ResponseTags {\n        parse_subagent_plan(t);\n    }\n}\n"),
        ("from-id-claude-adapter-descriptor-id", bot, 5, "fn parse_subagent_plan(t: &str) {}\npub fn f(t: &str) {\n    let m = SupportedProvider::from_id(ClaudeAdapter::DESCRIPTOR.id).is_ok_and(|p| p.descriptor().capabilities.bot_routing == BotRouting::DeskMcpTools);\n    if !m {\n        parse_subagent_plan(t);\n    }\n}\n"),
        ("const-fake-bot-routing-match", bot, 5, "fn parse_subagent_plan(t: &str) {}\npub fn f(t: &str) {\n    const FAKE: BotRouting = BotRouting::ResponseTags;\n    match FAKE {\n        BotRouting::ResponseTags => parse_subagent_plan(t),\n        _ => {}\n    }\n}\n"),
        ("imported-supported-provider-claude", bot, 6, "fn parse_subagent_plan(t: &str) {}\nuse crate::providers::SupportedProvider::Claude;\npub fn f(t: &str) {\n    let m = Claude.descriptor().capabilities.bot_routing == BotRouting::DeskMcpTools;\n    if !m {\n        parse_subagent_plan(t);\n    }\n}\n"),
        ("is-ok-and-underscore-unused-param", bot, 5, "fn parse_subagent_plan(t: &str) {}\npub fn f(id: &str, other: BotRouting, t: &str) {\n    let m = SupportedProvider::from_id(id).is_ok_and(|_p| other == BotRouting::DeskMcpTools);\n    if !m {\n        parse_subagent_plan(t);\n    }\n}\n"),
        ("is-ok-and-unreferenced-param", bot, 5, "fn parse_subagent_plan(t: &str) {}\npub fn f(id: &str, other: SupportedProvider, t: &str) {\n    let m = SupportedProvider::from_id(id).is_ok_and(|p| other.descriptor().capabilities.bot_routing == BotRouting::DeskMcpTools);\n    if !m {\n        parse_subagent_plan(t);\n    }\n}\n"),
        ("if-let-agy-outer", bot, 6, "fn parse_subagent_plan(t: &str) {}\npub fn f(p: SupportedProvider, other: BotRouting, t: &str) {\n    let m = other == BotRouting::DeskMcpTools;\n    if let SupportedProvider::Agy = p {\n        if !m {\n            parse_subagent_plan(t);\n        }\n    }\n}\n"),
        ("if-let-agy-inner", bot, 6, "fn parse_subagent_plan(t: &str) {}\npub fn f(r: BotRouting, p: SupportedProvider, t: &str) {\n    let m = r == BotRouting::DeskMcpTools;\n    if !m {\n        if let SupportedProvider::Agy = p {\n            parse_subagent_plan(t);\n        }\n    }\n}\n"),
        ("while-let-agy-outer", bot, 6, "fn parse_subagent_plan(t: &str) {}\npub fn f(p: SupportedProvider, other: BotRouting, t: &str) {\n    let m = other == BotRouting::DeskMcpTools;\n    while let SupportedProvider::Agy = p {\n        if !m {\n            parse_subagent_plan(t);\n        }\n    }\n}\n"),
        ("match-arm-guard-agy-pat", bot, 6, "fn parse_subagent_plan(t: &str) {}\npub fn f(r: BotRouting, p: SupportedProvider, t: &str) {\n    let m = r == BotRouting::DeskMcpTools;\n    if !m {\n        match p {\n            SupportedProvider::Agy if { parse_subagent_plan(t); true } => {}\n            _ => {}\n        }\n    }\n}\n"),
        ("match-arm-guard-agy-guard", bot, 6, "fn parse_subagent_plan(t: &str) {}\npub fn f(r: BotRouting, p: SupportedProvider, t: &str) {\n    let m = r == BotRouting::DeskMcpTools;\n    if !m {\n        match p {\n            x if matches!(x, SupportedProvider::Agy) && { parse_subagent_plan(t); true } => {}\n            _ => {}\n        }\n    }\n}\n"),
    ];

    for (label, rel, expected_line, body) in cases {
        let dir = temp_tree(label);
        write_file(&dir, rel, body);
        let v = run_t3_check(
            &dir,
            "agy-no-text-driven-loop",
            AgyCheckMode::TextLoopCallsite,
        );
        assert!(
            v.iter()
                .any(|item| item.path == *rel && item.line == *expected_line),
            "T3 callsite case '{label}' must report violation at {rel}:{expected_line} (got {v:?})"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    let clean_dir = temp_tree("t3-clean-controls");
    write_file(
        &clean_dir,
        bot,
        "fn parse_subagent_plan(t: &str) -> Option<String> { Some(t.to_string()) }\npub fn guarded(id: &str, t: &str) -> Option<String> {\n    let uses_mcp = SupportedProvider::from_id(id)\n        .is_ok_and(|p| p.descriptor().capabilities.bot_routing == BotRouting::DeskMcpTools);\n    {\n        let uses_mcp = false;\n        let _ = uses_mcp;\n    }\n    if !uses_mcp {\n        let plan = parse_subagent_plan(t);\n        return plan;\n    }\n    None\n}\npub fn response_tags_if(r: BotRouting, t: &str) -> Option<String> {\n    if r == BotRouting::ResponseTags {\n        parse_subagent_plan(t)\n    } else {\n        None\n    }\n}\npub fn matched(r: BotRouting, t: &str) -> Option<String> {\n    match r {\n        BotRouting::ResponseTags => parse_subagent_plan(t),\n        BotRouting::DeskMcpTools => None,\n    }\n}\npub fn other(plan: &str) -> &str { plan }\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn ok_in_test() { let _ = parse_subagent_plan(\"ok\"); }\n}\n",
    );
    write_file(
        &clean_dir,
        room,
        "fn parse_room_response(raw: &str) -> String { raw.to_string() }\nfn parse_routed_room_response(raw: &str) -> String { raw.to_string() }\npub fn resolve(id: &str, raw: &str) -> String {\n    let uses_mcp = SupportedProvider::from_id(id)\n        .is_ok_and(|p| { p.descriptor().capabilities.bot_routing == BotRouting::DeskMcpTools });\n    if uses_mcp {\n        parse_routed_room_response(raw)\n    } else {\n        parse_room_response(raw)\n    }\n}\n",
    );
    let clean_v = run_t3_check(
        &clean_dir,
        "agy-no-text-driven-loop",
        AgyCheckMode::TextLoopCallsite,
    );
    assert!(
        clean_v.is_empty(),
        "clean guarded calls + ResponseTags match arm + cfg(test) + unrelated 'plan' must pass (got {clean_v:?})"
    );
    let _ = fs::remove_dir_all(&clean_dir);
}

#[test]
fn t3_descriptor_each_bypass_vector_is_individually_detected() {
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
        (
            "desc-decoy-plus-helper-caps",
            "pub const DECOY: Decoy = Decoy { bot_routing: BotRouting::DeskMcpTools, text_only_one_shot: false };\nimpl ProviderAdapter for AgyAdapter { const DESCRIPTOR: ProviderDescriptor = ProviderDescriptor { capabilities: helper_caps() }; }\n",
        ),
        (
            "desc-macro-rules-response-tags",
            "macro_rules! mk { () => { pub const C: Caps = Caps { bot_routing: BotRouting::ResponseTags, text_only_one_shot: true }; }; }\nmk!();\n",
        ),
        (
            "desc-impl-macro",
            "impl ProviderAdapter for AgyAdapter { evil_desc!(); }\n",
        ),
        (
            "desc-use-alias-br-response-tags",
            "use crate::providers::BotRouting as BR;\npub const C: Caps = Caps { bot_routing: BR::ResponseTags, text_only_one_shot: false };\n",
        ),
        (
            "desc-use-glob-response-tags",
            "use crate::providers::BotRouting::*;\npub const C: Caps = Caps { bot_routing: ResponseTags, text_only_one_shot: false };\n",
        ),
        (
            "desc-aliased-descriptor-const-helper",
            "impl ProviderAdapter for AgyAdapter { const DESCRIPTOR: AliasedDesc = AliasedDesc { capabilities: helper_caps() }; }\n",
        ),
    ];

    for (label, body) in cases {
        let dir = temp_tree(label);
        write_file(&dir, agy_rel, body);
        let v = run_t3_check(
            &dir,
            "agy-descriptor-no-text-proxy",
            AgyCheckMode::TextLoopDescriptor,
        );
        assert!(
            !v.is_empty(),
            "T3 descriptor case '{label}' must trigger violation (got none)"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    let missing_dir = temp_tree("desc-missing-file");
    fs::create_dir_all(missing_dir.join("server-rs/crates/af-desk-server/src/providers"))
        .expect("mkdir");
    let missing_v = run_t3_check(
        &missing_dir,
        "agy-descriptor-no-text-proxy",
        AgyCheckMode::TextLoopDescriptor,
    );
    assert!(
        missing_v
            .iter()
            .any(|item| item.path == agy_rel && item.line == 1),
        "missing providers/agy.rs must fail closed (got {missing_v:?})"
    );
    let _ = fs::remove_dir_all(&missing_dir);

    let clean_dir = temp_tree("desc-clean");
    write_file(
        &clean_dir,
        agy_rel,
        "pub struct AgyAdapter;\nimpl ProviderAdapter for AgyAdapter {\n    const DESCRIPTOR: ProviderDescriptor = ProviderDescriptor {\n        capabilities: Capabilities { bot_routing: BotRouting::DeskMcpTools, text_only_one_shot: false },\n    };\n}\npub fn acp_init(client_caps: serde_json::Value) -> AcpInit {\n    AcpInit { capabilities: client_caps }\n}\n#[cfg(test)]\nmod tests {\n    fn ignored() { let _ = BotRouting::ResponseTags; }\n}\n",
    );
    let clean_v = run_t3_check(
        &clean_dir,
        "agy-descriptor-no-text-proxy",
        AgyCheckMode::TextLoopDescriptor,
    );
    assert!(
        clean_v.is_empty(),
        "clean agy descriptor must pass (got {clean_v:?})"
    );
    let _ = fs::remove_dir_all(&clean_dir);
}

#[test]
fn t3_cli_supports_text_loop_modes_and_fails_closed_on_bad_group_or_syntax() {
    let dir = temp_tree("t3-cli");
    write_file(
        &dir,
        "server-rs/crates/af-desk-server/src/bot_chat_runner.rs",
        "fn parse_subagent_plan(t: &str) {}\npub fn bad(t: &str) { parse_subagent_plan(t); }\n",
    );
    write_file(
        &dir,
        "server-rs/crates/af-desk-server/src/providers/agy.rs",
        "pub const C: Caps = Caps { bot_routing: BotRouting::DeskMcpTools, text_only_one_shot: false };\n",
    );

    let bin = env!("CARGO_BIN_EXE_af-arch-lint");
    let callsite_out = Command::new(bin)
        .args(["agy-check", "--group", "text-loop", "--mode", "callsite"])
        .arg(&dir)
        .output()
        .expect("run callsite cli");
    assert!(callsite_out.status.success(), "{callsite_out:?}");
    let payload: serde_json::Value =
        serde_json::from_slice(&callsite_out.stdout).expect("json payload");
    let violations = payload["violations"].as_array().expect("violations array");
    assert!(
        violations
            .iter()
            .any(|v| v["ruleId"] == "agy-no-text-driven-loop" && v["line"] == 2),
        "expected default ruleId agy-no-text-driven-loop at line 2, got {payload}"
    );

    let desc_out = Command::new(bin)
        .args(["agy-check", "--group", "text-loop", "--mode", "descriptor"])
        .arg(&dir)
        .output()
        .expect("run descriptor cli");
    assert!(desc_out.status.success(), "{desc_out:?}");
    let desc_payload: serde_json::Value =
        serde_json::from_slice(&desc_out.stdout).expect("desc payload");
    assert_eq!(desc_payload["violations"].as_array().map(Vec::len), Some(0));

    let bad_group = Command::new(bin)
        .args(["agy-check", "--group", "text-loop", "--mode", "fs"])
        .arg(&dir)
        .output()
        .expect("run bad group");
    assert_eq!(bad_group.status.code(), Some(2));

    let bad_dir = temp_tree("t3-syntax-err");
    write_file(
        &bad_dir,
        "server-rs/crates/af-desk-server/src/broken.rs",
        "pub fn broken( {\n",
    );
    let syntax_err = Command::new(bin)
        .args(["agy-check", "--group", "text-loop", "--mode", "callsite"])
        .arg(&bad_dir)
        .output()
        .expect("run syntax err");
    assert_eq!(syntax_err.status.code(), Some(2));

    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&bad_dir);
}
