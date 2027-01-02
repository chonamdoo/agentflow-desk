use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use af_desk_db::DeskDb;
use af_desk_server::agent_instructions::{
    AUTO_SKILLS_REMINDER_HEADER, AUTO_SKILLS_SECTION_HEADER, AutoSkillsPolicy,
    MAX_AUTO_SKILLS_PROMPT_BYTES, format_auto_skills_mcp_compact_section,
    resolve_worker_product_skill_catalog, session_skill_receipts_path,
    worker_skill_catalog_scope_key,
};
use af_desk_server::providers::{
    AccountRuntimeEnv, IsolationScope, ReadOnlyMcpAttachment, ResolvedPermission,
    SessionWorkItemsMcpAttachment, SkillTransport, SupportedProvider, TurnInstructions,
    TurnRequest, TurnTransport,
};
use af_desk_server::session_runner::{
    SkillMcpSessionOptions, ToolProfile, TurnPermissionPolicy,
    prepare_session_turn_context_with_skill_mcp_options,
};
use af_desk_server::skill_mcp::{
    ProductSkillCatalogError, ProductSkillCatalogOpKind, ProductSkillCatalogOutcome,
    SKILL_MCP_CATALOG_DEFAULT_PAGE_SIZE, SKILL_MCP_DESCRIPTION_MAX_BYTES, SKILL_MCP_INDEX_RULE,
    SKILL_MCP_PIN_MANIFEST_SCHEMA, SKILL_MCP_PIN_MANIFEST_SCHEMA_V3, SKILL_MCP_SERVER_NAME,
    SKILL_MCP_TOOLS, is_skill_mcp_class_b_off_values, maybe_prepare_bot_skill_mcp_with_af_bin,
    maybe_prepare_product_catalog_skill_mcp_with_af_bin,
    maybe_prepare_session_skill_mcp_with_af_bin, probe_af_supports_skill_mcp,
    probe_af_supports_skill_mcp_v2, sanitize_mcp_description,
};
use af_skill_bundle::auto_resolve::{
    AutoSkillTaskKind, EMBEDDED_REVIEWED_CATALOG_SOURCE, MANDATORY_CODING_PRINCIPLES_SKILL_ID,
    resolve_auto_skills,
};
use af_skill_bundle::registry::find_reviewed_release;
use af_skill_bundle::tree::sha256_lower_hex;
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use uuid::Uuid;

struct TempDirGuard {
    root: PathBuf,
}

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let root = std::env::temp_dir().join(format!("{prefix}-{}", Uuid::new_v4()));
        fs::create_dir_all(&root).expect("create temp root");
        Self { root }
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn write_executable(path: &Path, body: &str) {
    fs::write(path, body).expect("write executable");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod 755");
    }
}

fn create_old_af_bin(dir: &Path) -> PathBuf {
    let bin = dir.join("old-af");
    let script = "#!/bin/sh\necho 'error: unrecognized subcommand mcp' >&2\nexit 2\n";
    write_executable(&bin, script);
    bin
}

fn create_rust_workspace(root: &Path) -> PathBuf {
    let ws = root.join("rust-ws");
    fs::create_dir_all(ws.join("src")).expect("create src");
    fs::write(
        ws.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .expect("write Cargo.toml");
    fs::write(
        ws.join("src/lib.rs"),
        "pub fn add(a: i32, b: i32) -> i32 { a + b }\n",
    )
    .expect("write lib.rs");
    ws
}

fn open_test_db_with_session(
    data_dir: &Path,
    workspace: &Path,
    provider: &str,
) -> (Arc<DeskDb>, af_desk_db::models::SessionRecord) {
    let db = Arc::new(DeskDb::open(&data_dir.join("desk.db"), None).expect("open db"));
    let (project, _) = db
        .create_project(&json!({
            "name": "demo",
            "path": workspace.display().to_string(),
            "defaultBranch": "main",
        }))
        .expect("create project");
    let (session, _) = db
        .create_session(
            &json!({
                "projectId": project.id,
                "role": "worker",
                "title": "skill-mcp test",
                "provider": provider,
                "permissionMode": "supervised",
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create session");
    (db, session)
}

#[tokio::test]
async fn fake_af_stdio_mcp_e2e_serves_verified_pinned_skills_and_companions() {
    let tmp = TempDirGuard::new("af-skill-mcp-e2e");
    let data_dir = tmp.root.join("data");
    fs::create_dir_all(&data_dir).expect("data dir");
    let ws = create_rust_workspace(&tmp.root);
    let fake_af = PathBuf::from(env!("CARGO_BIN_EXE_fake_af_skill_mcp"));
    assert!(probe_af_supports_skill_mcp(&fake_af));
    assert!(!probe_af_supports_skill_mcp_v2(&fake_af));

    let prompt = "Implement a Rust parser module with codebase-design and security-audit review";
    let res = resolve_auto_skills(&ws, AutoSkillTaskKind::Coding, Some(prompt), 6)
        .expect("resolve auto skills");
    let active = maybe_prepare_session_skill_mcp_with_af_bin(
        &data_dir,
        &fake_af,
        SupportedProvider::Claude,
        &res,
        false,
    )
    .expect("v1 skill_mcp session must attach for pinned bundle regression");
    assert_eq!(active.attachment.server_name, SKILL_MCP_SERVER_NAME);
    assert_eq!(SKILL_MCP_TOOLS, ["skills_list", "skills_get"]);
    assert_eq!(
        active.attachment.allowed_tool_names,
        vec!["skills_list".to_string(), "skills_get".to_string()]
    );
    assert!(
        !active
            .attachment
            .allowed_tool_names
            .iter()
            .any(|tool| tool == "skill_resources_read")
    );
    assert!(active.attachment.mcp_config_path.is_some());
    assert!(active.manifest_path.is_file());
    assert!(active.skill_count >= 2);
    assert_eq!(active.mandatory_count, 1);

    let manifest_dir = active
        .manifest_path
        .parent()
        .expect("manifest parent")
        .to_path_buf();
    let manifest: Value =
        serde_json::from_slice(&fs::read(&active.manifest_path).expect("read manifest"))
            .expect("parse manifest");
    assert_eq!(manifest["schema"], json!(SKILL_MCP_PIN_MANIFEST_SCHEMA));
    let manifest_skills = manifest["skills"].as_array().expect("skills array");
    assert_eq!(manifest_skills.len(), active.skill_count);
    for entry in manifest_skills {
        let p = PathBuf::from(entry["path"].as_str().expect("path"));
        assert!(p.is_absolute());
        assert_eq!(fs::canonicalize(&p).expect("canonical"), p);
        let raw = fs::read(&p).expect("read materialized SKILL.md");
        assert_eq!(
            sha256_lower_hex(&raw),
            entry["sha256"].as_str().expect("sha")
        );
        assert_eq!(raw.len() as u64, entry["bytes"].as_u64().expect("bytes"));
    }

    let design = manifest_skills
        .iter()
        .find(|entry| entry["name"] == "codebase-design")
        .expect("codebase-design");
    let sha = design["sha256"].as_str().expect("codebase-design sha");
    let design_resolved = res
        .skills
        .iter()
        .find(|entry| entry.id == "codebase-design")
        .expect("codebase-design resolved");
    let release = find_reviewed_release("codebase-design", &design_resolved.version)
        .expect("reviewed")
        .expect("codebase-design release");
    assert_eq!(design_resolved.sha256, release.release.tree.sha256);
    assert_ne!(design_resolved.sha256, sha);
    assert_skill_rpc(&active, "codebase-design", sha);

    let non_mandatory = manifest_skills
        .iter()
        .find(|s| s["mandatory"] == json!(false))
        .expect("at least one non-mandatory skill");
    let non_mandatory_name = non_mandatory["name"].as_str().expect("name");
    assert_skill_rpc(
        &active,
        non_mandatory_name,
        non_mandatory["sha256"].as_str().expect("expected sha"),
    );

    drop(active);
    assert!(
        !manifest_dir.exists(),
        "dropping ActiveSkillMcpSession must remove temporary pin manifest dir"
    );

    let (db, mut session) = open_test_db_with_session(&data_dir, &ws, "claude");
    session.start_meta = Some(json!({"pinnedSkills": [MANDATORY_CODING_PRINCIPLES_SKILL_ID]}));
    let perm = ResolvedPermission::from_parts(
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::Supervised,
        false,
    );
    let prepared = prepare_session_turn_context_with_skill_mcp_options(
        &db,
        &data_dir,
        &session,
        &ws.display().to_string(),
        prompt,
        SkillMcpSessionOptions {
            permission: perm,
            af_bin_override: Some(fake_af),
            afdesk_b_off: false,
            af_b_off: false,
        },
    )
    .await;
    assert!(prepared.skill_mcp.is_none());
    assert!(prepared.staged_skills_dir.is_none());
    assert!(
        prepared
            .effective_prompt
            .contains("reason=skill_mcp_v2_unsupported")
    );
    assert!(!prepared.effective_prompt.contains("<<<skill-mcp "));
    assert!(
        !prepared
            .effective_prompt
            .contains("codebase-design@sha256:")
    );
    assert!(prepared.effective_prompt.contains(&format!(
        "### Skill: {MANDATORY_CODING_PRINCIPLES_SKILL_ID}@"
    )));
}

#[test]
fn session_mcp_index_falls_back_when_the_release_is_missing_or_the_tree_pin_differs() {
    let tmp = TempDirGuard::new("af-skill-mcp-missing");
    let ws = create_rust_workspace(&tmp.root);
    let mut resolution = resolve_auto_skills(
        &ws,
        AutoSkillTaskKind::Coding,
        Some("rust codebase-design"),
        6,
    )
    .expect("resolve");
    let ix = resolution
        .skills
        .iter()
        .position(|skill| skill.id == "codebase-design")
        .expect("codebase-design");
    let render = |resolution: &_| {
        format_auto_skills_mcp_compact_section(resolution, &[], MAX_AUTO_SKILLS_PROMPT_BYTES).0
    };
    assert!(render(&resolution).contains("<<<skill-mcp codebase-design "));
    let prepare = |resolution: &_| {
        maybe_prepare_session_skill_mcp_with_af_bin(
            &tmp.root,
            Path::new(env!("CARGO_BIN_EXE_fake_af_skill_mcp")),
            SupportedProvider::Claude,
            resolution,
            false,
        )
    };
    let original = resolution.skills[ix].clone();
    resolution.skills[ix].sha256 = format!("sha256:{}", original.sha256);
    assert!(prepare(&resolution).is_some());
    assert!(render(&resolution).contains("<<<skill-mcp codebase-design "));
    resolution.skills[ix].version = "missing".into();
    assert!(render(&resolution).is_empty());
    assert!(prepare(&resolution).is_none());
    resolution.skills[ix] = original;
    resolution.skills[ix].sha256 = "0".repeat(64);
    assert!(render(&resolution).is_empty());
    assert!(prepare(&resolution).is_none());
}

fn assert_skill_rpc(
    active: &af_desk_server::skill_mcp::ActiveSkillMcpSession,
    name: &str,
    expected_sha: &str,
) {
    let mut child = Command::new(&active.attachment.command)
        .args(&active.attachment.args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn af skill mcp");
    let mut stdin = child.stdin.take().expect("stdin");
    let mut reader = BufReader::new(child.stdout.take().expect("stdout"));

    let mut rpc = |req: Value| -> Value {
        writeln!(stdin, "{req}").expect("write rpc");
        stdin.flush().expect("flush rpc");
        let mut line = String::new();
        reader.read_line(&mut line).expect("read rpc");
        serde_json::from_str(&line).expect("parse rpc")
    };

    let init = rpc(
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2026-07-28"}}),
    );
    assert_eq!(init["result"]["protocolVersion"], json!("2026-07-28"));

    let listed = rpc(json!({
        "jsonrpc":"2.0",
        "id":2,
        "method":"tools/call",
        "params":{"name":"skills_list","arguments":{}}
    }));
    let list_json: Value = serde_json::from_str(
        listed["result"]["content"][0]["text"]
            .as_str()
            .expect("list text"),
    )
    .expect("list payload");
    assert_eq!(
        list_json["skills"].as_array().expect("skills").len(),
        active.skill_count
    );

    let fetched = rpc(json!({
        "jsonrpc":"2.0",
        "id":3,
        "method":"tools/call",
        "params":{"name":"skills_get","arguments":{"id":name}}
    }));
    let fetched_text = fetched["result"]["content"][0]["text"]
        .as_str()
        .expect("fetched text");
    assert_eq!(sha256_lower_hex(fetched_text.as_bytes()), expected_sha);

    drop(stdin);
    let status = child.wait().expect("wait child");
    assert!(status.success());
}

#[tokio::test]
async fn fail_closed_fallback_produces_byte_identical_full_injection_on_b_off_no_tools_unattended_and_old_af()
 {
    assert!(is_skill_mcp_class_b_off_values(Some("1"), None));
    assert!(is_skill_mcp_class_b_off_values(None, Some(" 1 ")));
    assert!(!is_skill_mcp_class_b_off_values(Some("0"), Some("false")));
    assert!(!is_skill_mcp_class_b_off_values(None, None));

    let tmp = TempDirGuard::new("af-skill-mcp-fallback");
    let data_dir = tmp.root.join("data");
    fs::create_dir_all(&data_dir).expect("data dir");
    let ws = create_rust_workspace(&tmp.root);
    let fake_af = PathBuf::from(env!("CARGO_BIN_EXE_fake_af_skill_mcp"));
    let v2_only_af = create_v2_fake_af_bin(&tmp.root);
    let v3_af = create_v3_fake_af_bin(&tmp.root);
    let old_af = create_old_af_bin(&tmp.root);
    assert!(!probe_af_supports_skill_mcp(&old_af));
    assert!(!probe_af_supports_skill_mcp_v2(&old_af));
    assert!(!probe_af_supports_skill_mcp_v2(&fake_af));
    assert!(!probe_af_supports_skill_mcp_v2(&v2_only_af));
    assert!(probe_af_supports_skill_mcp_v2(&v3_af));

    let (db, session) = open_test_db_with_session(&data_dir, &ws, "claude");
    let prompt = "Implement a Rust state machine with codebase-design and security-audit checks";
    let supervised = ResolvedPermission::from_parts(
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::Supervised,
        false,
    );

    let baseline_unsupported = prepare_session_turn_context_with_skill_mcp_options(
        &db,
        &data_dir,
        &session,
        &ws.display().to_string(),
        prompt,
        SkillMcpSessionOptions {
            permission: supervised,
            af_bin_override: Some(old_af),
            afdesk_b_off: false,
            af_b_off: false,
        },
    )
    .await;
    assert!(baseline_unsupported.skill_mcp.is_none());
    assert!(baseline_unsupported.staged_skills_dir.is_none());
    assert!(baseline_unsupported.loaded_receipt.is_empty());
    assert!(!baseline_unsupported.persist_loaded_receipt);
    assert!(
        baseline_unsupported
            .effective_prompt
            .contains("reason=skill_mcp_v2_unsupported")
    );
    assert!(
        !baseline_unsupported
            .effective_prompt
            .contains("<<<skill-mcp ")
            && !baseline_unsupported
                .effective_prompt
                .contains(AUTO_SKILLS_SECTION_HEADER)
            && !baseline_unsupported
                .effective_prompt
                .contains("codebase-design@sha256:")
            && !baseline_unsupported.effective_prompt.contains("### Skill:")
    );

    let unsupported_cases: [(&str, Option<PathBuf>); 3] = [
        ("v1_only_af", Some(fake_af)),
        ("v2_only_af", Some(v2_only_af)),
        ("missing_af", Some(tmp.root.join("nonexistent-af"))),
    ];

    for (label, af_bin) in unsupported_cases {
        let got = prepare_session_turn_context_with_skill_mcp_options(
            &db,
            &data_dir,
            &session,
            &ws.display().to_string(),
            prompt,
            SkillMcpSessionOptions {
                permission: supervised,
                af_bin_override: af_bin,
                afdesk_b_off: false,
                af_b_off: false,
            },
        )
        .await;
        assert!(got.skill_mcp.is_none(), "{label} must not attach skill_mcp");
        assert!(
            got.staged_skills_dir.is_none(),
            "{label} must not stage skills"
        );
        assert_eq!(
            got.effective_prompt, baseline_unsupported.effective_prompt,
            "{label} must report unavailable without legacy body injection"
        );
        assert_eq!(
            got.instructions, baseline_unsupported.instructions,
            "{label} instructions must remain byte-identical"
        );
    }

    let no_tools_perm =
        ResolvedPermission::from_parts(ToolProfile::NoTools, TurnPermissionPolicy::ReadOnly, false);
    let unattended_perm = ResolvedPermission::from_parts(
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::UnattendedReject,
        true,
    );
    for (label, perm, afdesk_b_off, af_b_off) in [
        ("NoTools", no_tools_perm, false, false),
        ("UnattendedReject", unattended_perm, false, false),
        ("AF_B_OFF=1", supervised, false, true),
        ("AFDESK_B_OFF=1", supervised, true, false),
    ] {
        let got = prepare_session_turn_context_with_skill_mcp_options(
            &db,
            &data_dir,
            &session,
            &ws.display().to_string(),
            prompt,
            SkillMcpSessionOptions {
                permission: perm,
                af_bin_override: Some(v3_af.clone()),
                afdesk_b_off,
                af_b_off,
            },
        )
        .await;
        assert!(got.skill_mcp.is_none(), "{label} must not attach skill_mcp");
        assert!(
            got.staged_skills_dir.is_none(),
            "{label} must not stage skills"
        );
        assert!(
            !got.effective_prompt.contains(AUTO_SKILLS_SECTION_HEADER)
                && !got.effective_prompt.contains(AUTO_SKILLS_REMINDER_HEADER)
                && !got.effective_prompt.contains("<<<skill-mcp ")
                && !got.effective_prompt.contains("### Skill:")
                && !got.effective_prompt.contains("codebase-design@sha256:")
                && !got
                    .effective_prompt
                    .contains("reason=skill_mcp_v2_unsupported"),
            "{label} must not inject auto-skills or unavailable catalog note"
        );
        assert!(got.loaded_receipt.is_empty());
        assert!(!got.persist_loaded_receipt);
        if afdesk_b_off || af_b_off {
            assert_eq!(
                got.instructions, baseline_unsupported.instructions,
                "{label} must preserve Class A instructions byte-identically"
            );
        }
    }
}

#[test]
fn provider_adapters_attach_stdio_skill_mcp_for_session_and_bot_and_block_af_worker_and_no_tools() {
    let tmp = TempDirGuard::new("af-skill-mcp-providers");
    let data_dir = tmp.root.join("data");
    fs::create_dir_all(&data_dir).expect("data dir");
    let ws = create_rust_workspace(&tmp.root);
    let fake_af = PathBuf::from(env!("CARGO_BIN_EXE_fake_af_skill_mcp"));

    let res = resolve_auto_skills(
        &ws,
        AutoSkillTaskKind::Coding,
        Some("rust tdd security-audit"),
        6,
    )
    .expect("resolve auto skills");
    let claude_active = maybe_prepare_session_skill_mcp_with_af_bin(
        &data_dir,
        &fake_af,
        SupportedProvider::Claude,
        &res,
        false,
    )
    .expect("claude active");
    let codex_active = maybe_prepare_session_skill_mcp_with_af_bin(
        &data_dir,
        &fake_af,
        SupportedProvider::Codex,
        &res,
        false,
    )
    .expect("codex active");
    let agy_active = maybe_prepare_session_skill_mcp_with_af_bin(
        &data_dir,
        &fake_af,
        SupportedProvider::Agy,
        &res,
        false,
    )
    .expect("agy active");

    let env = AccountRuntimeEnv {
        env: BTreeMap::new(),
        env_remove: Vec::new(),
    };
    let instructions = TurnInstructions::empty();
    let supervised = ResolvedPermission::from_parts(
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::Supervised,
        false,
    );
    let bot_ro = ResolvedPermission::for_bot(ToolProfile::ReadOnlyExplorer);
    let no_tools =
        ResolvedPermission::from_parts(ToolProfile::NoTools, TurnPermissionPolicy::ReadOnly, false);

    let wi_cfg = tmp.root.join("wi.json");
    fs::write(&wi_cfg, "{}").expect("wi cfg");
    let wi = SessionWorkItemsMcpAttachment {
        url: "http://127.0.0.1:4317/mcp".to_string(),
        token: "tok".to_string(),
        server_name: "afdesk_wi".to_string(),
        token_env_var: "AFDESK_WI_TOKEN".to_string(),
        allowed_tool_names: vec!["list_work_items".to_string()],
        mcp_config_path: Some(wi_cfg),
    };
    let ro_cfg = tmp.root.join("ro.json");
    fs::write(&ro_cfg, "{}").expect("ro cfg");
    let ro = ReadOnlyMcpAttachment {
        url: "http://127.0.0.1:4318/mcp".to_string(),
        token: "rotok".to_string(),
        server_name: "afdesk_ro".to_string(),
        allowed_tool_names: vec!["get_project_brief".to_string()],
        mcp_config_path: Some(ro_cfg),
        pm_swarm: None,
    };

    let TurnTransport::OneShotCli {
        spawn: claude_sess, ..
    } = SupportedProvider::Claude
        .try_launch(&TurnRequest {
            prompt: "hello",
            resume_token: None,
            model: None,
            effort: None,
            service_tier: None,
            instructions: &instructions,
            handoff_context: None,
            permission: supervised,
            isolation: IsolationScope::Session,
            account_env: &env,
            routing: None,
            readonly_mcp: None,
            session_work_items_mcp: Some(wi),
            lsp_bridge_mcp: None,
            inline_report_mcp: None,
            fallback_todo_mcp: None,
            secret_request_mcp: None,
            skill_mcp: Some(claude_active.attachment.clone()),
            external_mcp: None,
            attachments: &[],
            extra_readable_dirs: &[],
            cwd: Some(&ws),
        })
        .expect("claude session")
    else {
        panic!("expected OneShotCli");
    };
    let mcp_cfg_count = claude_sess
        .args
        .iter()
        .filter(|a| a.as_str() == "--mcp-config")
        .count();
    assert_eq!(mcp_cfg_count, 2);
    let allowed_idx = claude_sess
        .args
        .iter()
        .position(|a| a == "--allowedTools")
        .expect("allowedTools");
    assert!(claude_sess.args[allowed_idx + 1].contains("mcp__af_skills__skills_list"));
    assert!(claude_sess.args[allowed_idx + 1].contains("mcp__af_skills__skills_get"));
    assert!(!claude_sess.args[allowed_idx + 1].contains("skill_resources_read"));
    assert!(claude_sess.args[allowed_idx + 1].contains("mcp__afdesk_wi__list_work_items"));

    let TurnTransport::OneShotCli {
        spawn: claude_bot, ..
    } = SupportedProvider::Claude
        .try_launch(&TurnRequest {
            prompt: "hello",
            resume_token: None,
            model: None,
            effort: None,
            service_tier: None,
            instructions: &instructions,
            handoff_context: None,
            permission: bot_ro,
            isolation: IsolationScope::Bot,
            account_env: &env,
            routing: None,
            readonly_mcp: Some(ro),
            session_work_items_mcp: None,
            lsp_bridge_mcp: None,
            inline_report_mcp: None,
            fallback_todo_mcp: None,
            secret_request_mcp: None,
            skill_mcp: Some(claude_active.attachment.clone()),
            external_mcp: None,
            attachments: &[],
            extra_readable_dirs: &[],
            cwd: Some(&ws),
        })
        .expect("claude bot")
    else {
        panic!("expected OneShotCli");
    };
    assert!(
        claude_bot
            .args
            .iter()
            .any(|a| a.contains("mcp__af_skills__skills_list"))
    );

    for (scope, perm) in [
        (IsolationScope::AfWorker, supervised),
        (IsolationScope::Session, no_tools),
        (IsolationScope::Bot, no_tools),
    ] {
        let TurnTransport::OneShotCli { spawn, .. } = SupportedProvider::Claude
            .try_launch(&TurnRequest {
                prompt: "hello",
                resume_token: None,
                model: None,
                effort: None,
                service_tier: None,
                instructions: &instructions,
                handoff_context: None,
                permission: perm,
                isolation: scope,
                account_env: &env,
                routing: None,
                readonly_mcp: None,
                session_work_items_mcp: None,
                lsp_bridge_mcp: None,
                inline_report_mcp: None,
                fallback_todo_mcp: None,
                secret_request_mcp: None,
                skill_mcp: Some(claude_active.attachment.clone()),
                external_mcp: None,
                attachments: &[],
                extra_readable_dirs: &[],
                cwd: Some(&ws),
            })
            .expect("claude blocked")
        else {
            panic!("expected OneShotCli");
        };
        assert!(
            !spawn.args.iter().any(|a| a.contains("mcp__af_skills__")),
            "Claude must never attach af_skills under {scope:?}/{perm:?}"
        );
    }

    let TurnTransport::OneShotCli {
        spawn: codex_bot, ..
    } = SupportedProvider::Codex
        .try_launch(&TurnRequest {
            prompt: "hello",
            resume_token: None,
            model: None,
            effort: None,
            service_tier: None,
            instructions: &instructions,
            handoff_context: None,
            permission: bot_ro,
            isolation: IsolationScope::Bot,
            account_env: &env,
            routing: None,
            readonly_mcp: None,
            session_work_items_mcp: None,
            lsp_bridge_mcp: None,
            inline_report_mcp: None,
            fallback_todo_mcp: None,
            secret_request_mcp: None,
            skill_mcp: Some(codex_active.attachment.clone()),
            external_mcp: None,
            attachments: &[],
            extra_readable_dirs: &[],
            cwd: Some(&ws),
        })
        .expect("codex bot")
    else {
        panic!("expected OneShotCli");
    };
    let cmd_idx = codex_bot
        .args
        .iter()
        .position(|a| a.starts_with("mcp_servers.af_skills.command="))
        .expect("codex command");
    let args_idx = codex_bot
        .args
        .iter()
        .position(|a| a.starts_with("mcp_servers.af_skills.args="))
        .expect("codex args");
    let sep_idx = codex_bot
        .args
        .iter()
        .position(|a| a == "--")
        .expect("codex trailing --");
    assert!(cmd_idx < sep_idx && args_idx < sep_idx);
    let codex_enabled_tools = codex_bot
        .args
        .iter()
        .find(|a| a.starts_with("mcp_servers.af_skills.enabled_tools="))
        .expect("codex enabled_tools");
    assert!(codex_enabled_tools.contains("skills_list"));
    assert!(codex_enabled_tools.contains("skills_get"));
    assert!(!codex_enabled_tools.contains("skill_resources_read"));

    let TurnTransport::OneShotCli {
        spawn: codex_worker,
        ..
    } = SupportedProvider::Codex
        .try_launch(&TurnRequest {
            prompt: "hello",
            resume_token: None,
            model: None,
            effort: None,
            service_tier: None,
            instructions: &instructions,
            handoff_context: None,
            permission: supervised,
            isolation: IsolationScope::AfWorker,
            account_env: &env,
            routing: None,
            readonly_mcp: None,
            session_work_items_mcp: None,
            lsp_bridge_mcp: None,
            inline_report_mcp: None,
            fallback_todo_mcp: None,
            secret_request_mcp: None,
            skill_mcp: Some(codex_active.attachment.clone()),
            external_mcp: None,
            attachments: &[],
            extra_readable_dirs: &[],
            cwd: Some(&ws),
        })
        .expect("codex worker")
    else {
        panic!("expected OneShotCli");
    };
    assert!(
        !codex_worker
            .args
            .iter()
            .any(|a| a.contains("mcp_servers.af_skills."))
    );

    for (scope, perm) in [
        (IsolationScope::Session, no_tools),
        (IsolationScope::Bot, no_tools),
    ] {
        let TurnTransport::OneShotCli { spawn, .. } = SupportedProvider::Codex
            .try_launch(&TurnRequest {
                prompt: "hello",
                resume_token: None,
                model: None,
                effort: None,
                service_tier: None,
                instructions: &instructions,
                handoff_context: None,
                permission: perm,
                isolation: scope,
                account_env: &env,
                routing: None,
                readonly_mcp: None,
                session_work_items_mcp: None,
                lsp_bridge_mcp: None,
                inline_report_mcp: None,
                fallback_todo_mcp: None,
                secret_request_mcp: None,
                skill_mcp: Some(codex_active.attachment.clone()),
                external_mcp: None,
                attachments: &[],
                extra_readable_dirs: &[],
                cwd: Some(&ws),
            })
            .expect("codex no_tools blocked")
        else {
            panic!("expected OneShotCli");
        };
        assert!(
            !spawn
                .args
                .iter()
                .any(|a| a.contains("mcp_servers.af_skills.")),
            "Codex must never attach af_skills under {scope:?}/{perm:?}"
        );
    }

    let TurnTransport::AcpSession { plan: agy_sess, .. } = SupportedProvider::Agy
        .try_launch(&TurnRequest {
            prompt: "hello",
            resume_token: None,
            model: None,
            effort: None,
            service_tier: None,
            instructions: &instructions,
            handoff_context: None,
            permission: supervised,
            isolation: IsolationScope::Session,
            account_env: &env,
            routing: None,
            readonly_mcp: None,
            session_work_items_mcp: None,
            lsp_bridge_mcp: None,
            inline_report_mcp: None,
            fallback_todo_mcp: None,
            secret_request_mcp: None,
            skill_mcp: Some(agy_active.attachment.clone()),
            external_mcp: None,
            attachments: &[],
            extra_readable_dirs: &[],
            cwd: Some(&ws),
        })
        .expect("agy session")
    else {
        panic!("expected Acp");
    };
    let agy_sm = agy_sess.skill_mcp.as_ref().expect("agy skill_mcp");
    assert_eq!(
        agy_sm.allowed_tool_names,
        vec!["skills_list".to_string(), "skills_get".to_string()]
    );
    assert!(
        !agy_sm
            .allowed_tool_names
            .iter()
            .any(|tool| tool == "skill_resources_read")
    );
    let entry = agy_sm.acp_server_entry();
    assert_eq!(entry["name"], json!(SKILL_MCP_SERVER_NAME));
    assert!(entry.get("type").is_none());
    assert_eq!(entry["env"], json!([]));

    let TurnTransport::AcpSession {
        plan: agy_worker, ..
    } = SupportedProvider::Agy
        .try_launch(&TurnRequest {
            prompt: "hello",
            resume_token: None,
            model: None,
            effort: None,
            service_tier: None,
            instructions: &instructions,
            handoff_context: None,
            permission: supervised,
            isolation: IsolationScope::AfWorker,
            account_env: &env,
            routing: None,
            readonly_mcp: None,
            session_work_items_mcp: None,
            lsp_bridge_mcp: None,
            inline_report_mcp: None,
            fallback_todo_mcp: None,
            secret_request_mcp: None,
            skill_mcp: Some(agy_active.attachment.clone()),
            external_mcp: None,
            attachments: &[],
            extra_readable_dirs: &[],
            cwd: Some(&ws),
        })
        .expect("agy worker")
    else {
        panic!("expected Acp");
    };
    assert!(agy_worker.skill_mcp.is_none());

    for (scope, perm) in [
        (IsolationScope::Session, no_tools),
        (IsolationScope::Bot, no_tools),
    ] {
        match SupportedProvider::Agy.try_launch(&TurnRequest {
            prompt: "hello",
            resume_token: None,
            model: None,
            effort: None,
            service_tier: None,
            instructions: &instructions,
            handoff_context: None,
            permission: perm,
            isolation: scope,
            account_env: &env,
            routing: None,
            readonly_mcp: None,
            session_work_items_mcp: None,
            lsp_bridge_mcp: None,
            inline_report_mcp: None,
            fallback_todo_mcp: None,
            secret_request_mcp: None,
            skill_mcp: Some(agy_active.attachment.clone()),
            external_mcp: None,
            attachments: &[],
            extra_readable_dirs: &[],
            cwd: Some(&ws),
        }) {
            Ok(TurnTransport::AcpSession { plan, .. }) => {
                assert!(
                    plan.skill_mcp.is_none(),
                    "AGY must never attach af_skills under {scope:?}/{perm:?}"
                );
            }
            Ok(_) => panic!("expected Acp"),
            Err(err) => {
                assert_eq!(
                    err.capability(),
                    Some(af_protocol::capabilities::CapabilityId::ProvidersAgyReadOnly),
                    "AGY must fail closed on {scope:?}/{perm:?}: {err}"
                );
            }
        }
    }
}

fn assert_bot_skill_transport(
    provider: SupportedProvider,
    active: &af_desk_server::skill_mcp::ActiveSkillMcpSession,
    cwd: &Path,
    prompt: &str,
) {
    let env = AccountRuntimeEnv {
        env: BTreeMap::new(),
        env_remove: Vec::new(),
    };
    let instructions = TurnInstructions::empty().with_section(&active.compact_index_section);
    let transport = provider.try_launch(&TurnRequest {
        prompt,
        resume_token: None,
        model: None,
        effort: None,
        service_tier: None,
        instructions: &instructions,
        handoff_context: None,
        permission: ResolvedPermission::for_bot(ToolProfile::ReadOnlyExplorer),
        isolation: IsolationScope::Bot,
        account_env: &env,
        routing: None,
        readonly_mcp: None,
        session_work_items_mcp: None,
        lsp_bridge_mcp: None,
        inline_report_mcp: None,
        fallback_todo_mcp: None,
        secret_request_mcp: None,
        skill_mcp: Some(active.attachment.clone()),
        external_mcp: None,
        attachments: &[],
        extra_readable_dirs: &[],
        cwd: Some(cwd),
    });
    if provider == SupportedProvider::Agy
        && !af_desk_server::providers::agy_sandbox_profile::agy_pm_sandbox_support_for_desk(None)
            .is_supported()
    {
        let Err(err) = transport else {
            panic!("unsandboxed read-only bot")
        };
        assert_eq!(
            err.capability(),
            Some(af_protocol::capabilities::CapabilityId::ProvidersAgyReadOnly)
        );
        return;
    }
    let transport = transport.expect("bot skill transport");
    let expected = ["skills_list", "skills_get"];
    let attachment = &active.attachment;
    assert_eq!(attachment.allowed_tool_names, expected);
    match provider {
        SupportedProvider::Claude => {
            let TurnTransport::OneShotCli { spawn, .. } = transport else {
                panic!("expected CLI")
            };
            let config = attachment.mcp_config_path.as_ref().expect("Claude config");
            assert!(
                spawn
                    .args
                    .windows(2)
                    .any(|a| a[0] == "--mcp-config" && a[1] == config.to_string_lossy())
            );
            let value: Value = serde_json::from_slice(&fs::read(config).unwrap()).unwrap();
            let server = &value["mcpServers"][SKILL_MCP_SERVER_NAME];
            assert_eq!(server["command"], json!(attachment.command));
            assert_eq!(server["args"], json!(attachment.args));
            for tool in expected {
                assert!(
                    spawn
                        .args
                        .iter()
                        .any(|a| a.contains(&format!("mcp__af_skills__{tool}")))
                );
            }
        }
        SupportedProvider::Codex => {
            let TurnTransport::OneShotCli { spawn, .. } = transport else {
                panic!("expected CLI")
            };
            let args = &spawn.args[..spawn
                .args
                .iter()
                .position(|a| a == "--")
                .expect("prompt separator")];
            for (key, expected_value) in [
                ("command", json!(attachment.command)),
                ("args", json!(attachment.args)),
                ("enabled_tools", json!(expected)),
            ] {
                let prefix = format!("mcp_servers.af_skills.{key}=");
                let value = args
                    .iter()
                    .find_map(|a| a.strip_prefix(&prefix))
                    .expect("Codex MCP config");
                assert_eq!(
                    serde_json::from_str::<Value>(value).unwrap(),
                    expected_value
                );
            }
        }
        SupportedProvider::Agy => {
            let TurnTransport::AcpSession { plan, .. } = transport else {
                panic!("expected ACP")
            };
            let server = plan.skill_mcp.expect("Agy skill MCP");
            assert_eq!(server.allowed_tool_names, expected);
            let entry = server.acp_server_entry();
            assert_eq!(entry["name"], json!(SKILL_MCP_SERVER_NAME));
            assert_eq!(entry["command"], json!(attachment.command));
            assert_eq!(entry["args"], json!(attachment.args));
        }
        SupportedProvider::Grok => {
            assert_eq!(provider.skill_transport(), SkillTransport::Host);
            assert!(attachment.mcp_config_path.is_none());
            let TurnTransport::AcpSession { spawn, plan } = transport else {
                panic!("expected ACP")
            };
            assert!(spawn.args.windows(2).any(|w| w == ["--deny", "MCPTool"]));
            assert!(plan.skill_mcp.is_none());
        }
        #[cfg(feature = "synthetic-provider")]
        SupportedProvider::Synthetic | SupportedProvider::SyntheticLocal => {
            let TurnTransport::OneShotCli { spawn, .. } = transport else {
                panic!("expected CLI")
            };
            assert!(spawn.args.iter().any(|a| a == "--no-tools"));
            assert!(
                !spawn
                    .args
                    .iter()
                    .any(|a| a == "--mcp-config" || a.contains("mcp_servers.af_skills"))
            );
        }
    }
}

#[tokio::test]
async fn writing_editor_backfills_once_and_serves_the_reviewed_skill_over_mcp() {
    use af_desk_server::routes_batch3::bots_platform::backfill_default_bot_skills_on_boot;

    let tmp = TempDirGuard::new("af-skill-mcp-writing-editor");
    let data_dir = tmp.root.join("data");
    fs::create_dir_all(&data_dir).expect("data dir");
    let db = Arc::new(DeskDb::open(&data_dir.join("desk.db"), None).expect("open db"));
    let bot = db
        .create_bot(&json!({
            "slug": "my-editor",
            "displayName": "내 편집자",
            "role": "원고 분석과 퇴고",
            "originTemplateId": "writing-editor",
            "instructionsMd": "내 말투 유지",
            "writeMode": "read_only",
            "autonomyLevel": 0
        }))
        .expect("create writing bot");
    let id = bot["botId"].as_str().expect("bot id");
    assert_eq!(
        backfill_default_bot_skills_on_boot(&db, &data_dir).unwrap(),
        1
    );
    assert_eq!(
        backfill_default_bot_skills_on_boot(&db, &data_dir).unwrap(),
        0
    );
    assert_eq!(
        db.get_bot_instructions_md(id).unwrap().as_deref(),
        Some("내 말투 유지")
    );

    for provider in SupportedProvider::ALL {
        let active = maybe_prepare_bot_skill_mcp_with_af_bin(
            Arc::clone(&db),
            data_dir.clone(),
            id,
            PathBuf::from(env!("CARGO_BIN_EXE_fake_af_skill_mcp")),
            provider,
            false,
        )
        .await
        .expect("writing skill MCP");
        assert_bot_skill_transport(provider, &active, &data_dir, "회고록의 흐름을 검토해 줘");
        assert_eq!(active.skill_count, 2);
        assert_eq!(active.mandatory_count, 0);
        for name in ["write-for-work", "edit-manuscript"] {
            let release = find_reviewed_release(name, "1.0.0").unwrap().unwrap();
            assert!(
                active
                    .compact_index_section
                    .contains(&format!("<<<skill-mcp {name} "))
            );
            assert!(
                !active
                    .compact_index_section
                    .contains(&release.parsed.instructions_md)
            );
            assert_skill_rpc(&active, name, &sha256_lower_hex(release.raw_skill_md));
        }
    }
}

#[tokio::test]
async fn bot_pinned_skills_attach_verified_skill_mcp_and_fail_closed_on_tamper() {
    let tmp = TempDirGuard::new("af-skill-mcp-bot");
    let data_dir = tmp.root.join("data");
    fs::create_dir_all(&data_dir).expect("data dir");
    let fake_af = PathBuf::from(env!("CARGO_BIN_EXE_fake_af_skill_mcp"));
    let db = Arc::new(DeskDb::open(&data_dir.join("desk.db"), None).expect("open db"));

    let bot = db
        .create_bot(&json!({
            "botId": "bot-skill-mcp-test",
            "title": "Gardener Bot",
            "role": "custom",
            "provider": "claude",
            "autonomyLevel": 0,
            "instructionsMd": "# Bot",
        }))
        .expect("create bot");
    let bot_id = bot["botId"].as_str().expect("botId");

    let rel = find_reviewed_release("codebase-design", "1.0.0")
        .expect("reviewed releases")
        .expect("codebase-design@1.0.0");
    let bots_root = data_dir.join("bots");
    db.install_bot_skill_release(
        bot_id,
        &bots_root,
        "codebase-design",
        "1.0.0",
        &rel.release.tree.sha256,
    )
    .expect("install codebase-design release");

    for provider in SupportedProvider::ALL {
        let active = maybe_prepare_bot_skill_mcp_with_af_bin(
            Arc::clone(&db),
            data_dir.clone(),
            bot_id,
            fake_af.clone(),
            provider,
            false,
        )
        .await
        .expect("bot skill_mcp must attach for verified pinned release");
        assert_eq!(active.skill_count, 1);
        assert_bot_skill_transport(
            provider,
            &active,
            &data_dir,
            "codebase-design 스킬 적용해 줘",
        );
        assert!(
            !active
                .compact_index_section
                .contains(&rel.parsed.instructions_md)
        );
        assert_skill_rpc(
            &active,
            "codebase-design",
            &sha256_lower_hex(rel.raw_skill_md),
        );
        assert!(
            active
                .compact_index_section
                .contains("<<<skill-mcp codebase-design ")
        );
        assert!(active.compact_index_section.contains(SKILL_MCP_INDEX_RULE));

        let manifest: Value =
            serde_json::from_slice(&fs::read(&active.manifest_path).expect("read manifest"))
                .expect("parse manifest");
        assert_eq!(manifest["skills"][0]["name"], json!("codebase-design"));
        assert!(
            !manifest["skills"][0]["files"]
                .as_array()
                .expect("companion files")
                .is_empty(),
            "multi-file reviewed release codebase-design@1.0.0 must expose verified companions"
        );
    }

    let disabled = maybe_prepare_bot_skill_mcp_with_af_bin(
        Arc::clone(&db),
        data_dir.clone(),
        bot_id,
        fake_af.clone(),
        SupportedProvider::Claude,
        true,
    )
    .await;
    assert!(
        disabled.is_none(),
        "Class B disable (AFDESK_B_OFF=1 / AF_B_OFF=1) must omit bot skill_mcp cleanly"
    );

    let pinned_skill_md = bots_root
        .join(bot_id)
        .join("skills")
        .join("codebase-design")
        .join("SKILL.md");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&pinned_skill_md, fs::Permissions::from_mode(0o644))
            .expect("make SKILL.md writable for tamper test");
    }
    fs::write(&pinned_skill_md, "tampered content").expect("tamper SKILL.md");
    let tampered = maybe_prepare_bot_skill_mcp_with_af_bin(
        Arc::clone(&db),
        data_dir,
        bot_id,
        fake_af,
        SupportedProvider::Claude,
        false,
    )
    .await;
    assert!(
        tampered.is_none(),
        "tampered pinned bot skill must fail closed without attaching skill_mcp"
    );
}

#[tokio::test]
async fn deterministic_20_turn_token_byte_comparison_across_providers() {
    let tmp = TempDirGuard::new("af-skill-mcp-20turn");
    let data_dir = tmp.root.join("data");
    fs::create_dir_all(&data_dir).expect("data dir");
    let ws = create_rust_workspace(&tmp.root);
    let v3_af = create_v3_fake_af_bin(&tmp.root);
    let inline_perm =
        ResolvedPermission::from_parts(ToolProfile::NoTools, TurnPermissionPolicy::ReadOnly, false);
    let perm = ResolvedPermission::from_parts(
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::Supervised,
        false,
    );

    for provider in ["claude", "codex", "agy"] {
        let measure = async |label: &str,
                             permission: ResolvedPermission,
                             af_b_off: bool,
                             pinned: bool| {
            let dir = data_dir.join(format!("{provider}-{label}"));
            fs::create_dir_all(&dir).expect("measurement dir");
            let (db, mut session) = open_test_db_with_session(&dir, &ws, provider);
            if pinned {
                session.start_meta =
                    Some(json!({"pinnedSkills": [MANDATORY_CODING_PRINCIPLES_SKILL_ID]}));
            }
            let mut bytes = 0usize;
            let mut receipts = Vec::new();
            for turn in 1..=20 {
                let prompt = match turn {
                    1 => "Implement a Rust parser with tdd and security-audit checks",
                    7 | 14 => {
                        "/compact summarize state and continue implementing Rust parser with tdd and security-audit"
                    }
                    11 => {
                        "Add database-design schema and security-audit checks to the Rust parser with tdd"
                    }
                    _ => {
                        "Continue refining the Rust parser implementation with tdd and security-audit"
                    }
                };
                if turn > 1 {
                    session.resume_token = Some(format!("resume-{provider}"));
                }
                let prepared = prepare_session_turn_context_with_skill_mcp_options(
                    &db,
                    &dir,
                    &session,
                    &ws.display().to_string(),
                    prompt,
                    SkillMcpSessionOptions {
                        permission,
                        af_bin_override: Some(v3_af.clone()),
                        afdesk_b_off: false,
                        af_b_off,
                    },
                )
                .await;
                assert_eq!(
                    prepared.skill_mcp.is_some(),
                    !af_b_off,
                    "{provider} {label} turn {turn}"
                );
                let principles = prepared
                    .loaded_receipt
                    .iter()
                    .find(|r| r.slug == MANDATORY_CODING_PRINCIPLES_SKILL_ID);
                assert_eq!(
                    principles.map(|r| r.source.as_str()),
                    pinned.then_some("owner_pin"),
                    "{provider} {label} turn {turn}"
                );
                bytes += prepared.effective_prompt.len()
                    + prepared.instructions.as_deref().map_or(0, str::len);
                if prepared.persist_loaded_receipt {
                    af_desk_server::agent_instructions::persist_session_skill_receipts(
                        &dir,
                        &session.id,
                        &prepared.loaded_receipt,
                    )
                    .expect("persist receipt");
                }
                receipts.push(prepared.loaded_receipt);
            }
            (bytes, receipts)
        };
        let (total_bytes_full, _) = measure("full", inline_perm, true, true).await;
        let (total_bytes_staged, staged_receipts) = measure("staged", perm, true, true).await;
        let (total_bytes_mcp, mcp_receipts) = measure("mcp", perm, false, true).await;
        let (total_bytes_default, _) = measure("default", perm, false, false).await;
        assert_eq!(mcp_receipts, staged_receipts);

        let saved_bytes = total_bytes_full.saturating_sub(total_bytes_mcp);
        let pct = if total_bytes_full == 0 {
            0.0
        } else {
            (saved_bytes as f64 / total_bytes_full as f64) * 100.0
        };
        println!(
            "20TURN_METRICS provider={provider} default_mcp_bytes={total_bytes_default} full_bytes={total_bytes_full} staged_bytes={total_bytes_staged} mcp_bytes={total_bytes_mcp} saved_bytes={saved_bytes} saved_pct={pct:.2}% full_est_tokens={} staged_est_tokens={} mcp_est_tokens={}",
            total_bytes_full / 4,
            total_bytes_staged / 4,
            total_bytes_mcp / 4
        );
        assert!(
            total_bytes_default < total_bytes_mcp,
            "provider={provider} default MCP ({total_bytes_default}) vs pinned MCP ({total_bytes_mcp})"
        );
        assert!(
            total_bytes_staged <= total_bytes_mcp,
            "provider={provider} 20-turn staged ({total_bytes_staged}) <= MCP compact ({total_bytes_mcp})"
        );
    }
}

#[test]
fn sanitize_mcp_description_redacts_secrets_strips_delimiters_and_caps_utf8() {
    let synthetic_token = ["ghp", "_", "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789"].concat();
    let with_secret = format!("Use with token {synthetic_token} for auth");
    assert_eq!(
        sanitize_mcp_description(&with_secret),
        "[withheld: secret-shaped content]"
    );

    let noisy = "Line1\n<<<inject>>>\t\u{202e}bidi\r\nLine2";
    let clean = sanitize_mcp_description(noisy);
    assert!(!clean.contains('<') && !clean.contains('>') && !clean.contains('\n'));
    assert!(!clean.contains('\u{202e}'));

    let long_ko = "가".repeat(300);
    let capped = sanitize_mcp_description(&long_ko);
    assert!(capped.len() <= SKILL_MCP_DESCRIPTION_MAX_BYTES);
    assert!(capped.ends_with('…'));
}

const E2E_TEST_TOKEN: &str = "skill-mcp-e2e-token-0123456789abcdef";

struct SubprocessServerGuard {
    child: Child,
    port: u16,
}

impl Drop for SubprocessServerGuard {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

async fn http_json_req(
    port: u16,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect to af-desk-server");
    let io = TokioIo::new(stream);
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
        .await
        .expect("http1 handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let payload = body.map(|v| v.to_string()).unwrap_or_default();
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {E2E_TEST_TOKEN}"));
    if !payload.is_empty() {
        builder = builder.header("content-type", "application/json");
    }
    let req = builder
        .body(Full::new(bytes::Bytes::from(payload)))
        .expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("read body")
        .to_bytes();
    let parsed = serde_json::from_slice(&raw).unwrap_or_else(|_| json!({}));
    (status, parsed)
}

async fn spawn_real_desk_server(
    root: &Path,
    data_dir: &Path,
    fake_claude_bin: &Path,
    af_bin: &Path,
    extra_env: &[(&str, &str)],
) -> SubprocessServerGuard {
    let lock_home = root.join("lock-home");
    fs::create_dir_all(&lock_home).expect("lock home");
    fs::create_dir_all(data_dir).expect("data dir");
    let token_path = root.join("token.txt");
    fs::write(&token_path, format!("{E2E_TEST_TOKEN}\n")).expect("write token");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600)).expect("chmod 0600");
    }
    let mut cmd =
        af_desk_server::git_env::command_std_without_git_env(env!("CARGO_BIN_EXE_af-desk-server"));
    cmd.env("AFDESK_TEST_PROVIDER_BIN", fake_claude_bin)
        .env("AF_BIN", af_bin)
        .env("XDG_STATE_HOME", root.join("xdg-state"))
        .env("AGENT_FLOW_STATE_ROOT", root.join("xdg-state/agent-flow"))
        .env(
            "AFDESK_MIGRATIONS_DIR",
            af_desk_db::test_support::migrations_dir(),
        )
        .env_remove("AFDESK_B_OFF")
        .env_remove("AF_B_OFF")
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            "0",
            "--token-file",
            token_path.to_str().expect("token path"),
            "--lock-home",
            lock_home.to_str().expect("lock path"),
            "--data-dir",
            data_dir.to_str().expect("data path"),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    let mut child = cmd.spawn().expect("spawn af-desk-server");
    let stdout = child.stdout.take().expect("stdout");
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let n = reader.read_line(&mut line).expect("read ready line");
    assert!(n > 0, "af-desk-server exited before ready line");
    let ready: Value = serde_json::from_str(line.trim()).expect("parse ready json");
    let port = ready["port"].as_u64().expect("ready port") as u16;
    let guard = SubprocessServerGuard { child, port };

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let (StatusCode::OK, _) =
            http_json_req(guard.port, Method::GET, "/api/health", None).await
        {
            return guard;
        }
        assert!(Instant::now() < deadline, "server did not become healthy");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

fn create_capturing_fake_claude(dir: &Path, capture_json: &Path) -> PathBuf {
    let bin = dir.join("claude");
    fs::copy(env!("CARGO_BIN_EXE_fake_provider"), &bin).unwrap();
    fs::write(
        bin.with_extension("json"),
        json!({"provider":"capture","record":capture_json}).to_string(),
    )
    .unwrap();
    bin
}

#[tokio::test]
async fn real_server_env_split_af_b_off_full_fallback_vs_afdesk_b_off_class_b_disable() {
    let tmp = TempDirGuard::new("af-skill-mcp-real-env");
    let ws = create_rust_workspace(&tmp.root);
    let pin_af = create_v3_fake_af_bin(&tmp.root);
    let old_af = create_old_af_bin(&tmp.root);
    let task_prompt = "Implement a Rust state machine with codebase-design";

    let mut captures: BTreeMap<&str, (Value, bool)> = BTreeMap::new();
    let matrix = [
        ("old_af_ref", old_af.as_path(), &[][..]),
        ("pin_af_default", pin_af.as_path(), &[][..]),
        (
            "pin_af_af_b_off",
            pin_af.as_path(),
            &[("AF_B_OFF", "1")][..],
        ),
        (
            "pin_af_afdesk_b_off",
            pin_af.as_path(),
            &[("AFDESK_B_OFF", "1")][..],
        ),
    ];

    for (label, af_bin, extra_env) in matrix {
        let case_root = tmp.root.join(label);
        let data_dir = case_root.join("data");
        fs::create_dir_all(&data_dir).expect("case data dir");
        fs::write(
            data_dir.join("INSTRUCTIONS.md"),
            "CLASS_A_SHARED_SENTINEL_V1",
        )
        .expect("write INSTRUCTIONS.md");
        let capture_path = case_root.join("capture.json");
        let fake_claude = create_capturing_fake_claude(&case_root, &capture_path);

        let srv =
            spawn_real_desk_server(&case_root, &data_dir, &fake_claude, af_bin, extra_env).await;
        let (st, proj) = http_json_req(
            srv.port,
            Method::POST,
            "/api/projects",
            Some(json!({ "name": format!("Proj-{label}"), "path": ws.display().to_string() })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "label={label}: {proj}");
        let pid = proj["project"]["id"].as_str().expect("project id");

        let (st, sess) = http_json_req(
            srv.port,
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": pid,
                "provider": "claude",
                "role": "worker",
                "cwd": ws.display().to_string(),
                "prompt": task_prompt
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "label={label}: {sess}");
        let sid = sess["session"]["id"].as_str().expect("session id");

        let (st, msg) = http_json_req(
            srv.port,
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": task_prompt })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "label={label}: {msg}");

        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            if capture_path.is_file() {
                let (st_s, sess_now) =
                    http_json_req(srv.port, Method::GET, &format!("/api/sessions/{sid}"), None)
                        .await;
                if st_s == StatusCode::OK
                    && sess_now["session"]["status"].as_str() != Some("running")
                {
                    break;
                }
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for provider capture on {label}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        let captured: Value =
            serde_json::from_str(&fs::read_to_string(&capture_path).expect("read capture"))
                .expect("parse capture");
        let receipt_exists = session_skill_receipts_path(&data_dir, sid).is_file();
        captures.insert(label, (captured, receipt_exists));
        drop(srv);
    }

    let (ref_cap, ref_receipt) = &captures["old_af_ref"];
    let ref_prompt = ref_cap["prompt"].as_str().expect("ref prompt");
    let ref_inst = ref_cap["instructions"].as_str().expect("ref inst");
    assert!(ref_cap["mcpServers"].get(SKILL_MCP_SERVER_NAME).is_none());
    assert!(!ref_prompt.contains(AUTO_SKILLS_SECTION_HEADER));
    assert!(!ref_prompt.contains("coding-and-review-principles@sha256:"));
    assert!(!ref_prompt.contains("codebase-design@sha256:"));
    assert!(!ref_prompt.contains("<<<skill-mcp "));
    assert!(ref_prompt.contains("reason=skill_mcp_v2_unsupported"));
    assert!(ref_inst.contains("CLASS_A_SHARED_SENTINEL_V1"));
    assert!(!*ref_receipt);

    let (pin_cap, pin_receipt) = &captures["pin_af_default"];
    let pin_prompt = pin_cap["prompt"].as_str().expect("pin prompt");
    assert!(
        pin_cap["mcpServers"].get(SKILL_MCP_SERVER_NAME).is_some(),
        "v3-aware af must attach af_skills MCP server"
    );
    assert!(pin_prompt.contains("Product skill catalog (metadata-only MCP;"));
    assert!(!pin_prompt.contains("<<<skill-mcp "));
    assert!(!pin_prompt.contains(AUTO_SKILLS_SECTION_HEADER));
    assert!(!pin_prompt.contains("coding-and-review-principles@sha256:"));
    assert!(!pin_prompt.contains("codebase-design@sha256:"));
    assert!(!*pin_receipt);

    let (af_off_cap, af_off_receipt) = &captures["pin_af_af_b_off"];
    let af_off_prompt = af_off_cap["prompt"].as_str().expect("af_b_off prompt");
    assert!(
        af_off_cap["mcpServers"]
            .get(SKILL_MCP_SERVER_NAME)
            .is_none(),
        "AF_B_OFF=1 must omit af_skills MCP server"
    );
    assert!(
        !af_off_prompt.contains(AUTO_SKILLS_SECTION_HEADER)
            && !af_off_prompt.contains("<<<skill-mcp ")
            && !af_off_prompt.contains("codebase-design@sha256:")
            && !af_off_prompt.contains("reason=skill_mcp_v2_unsupported")
    );
    assert_eq!(
        af_off_cap["instructions"]
            .as_str()
            .expect("af_b_off instructions"),
        ref_inst,
        "AF_B_OFF=1 instructions must match reference byte for byte"
    );
    assert!(!*af_off_receipt);

    let (desk_off_cap, desk_off_receipt) = &captures["pin_af_afdesk_b_off"];
    let desk_off_prompt = desk_off_cap["prompt"]
        .as_str()
        .expect("afdesk_b_off prompt");
    assert!(
        desk_off_cap["mcpServers"]
            .get(SKILL_MCP_SERVER_NAME)
            .is_none(),
        "AFDESK_B_OFF=1 must omit af_skills MCP server"
    );
    assert!(
        !desk_off_prompt.contains(AUTO_SKILLS_SECTION_HEADER)
            && !desk_off_prompt.contains(AUTO_SKILLS_REMINDER_HEADER)
            && !desk_off_prompt.contains("<<<skill-mcp ")
            && !desk_off_prompt.contains("reason=skill_mcp_v2_unsupported"),
        "AFDESK_B_OFF=1 must inject 0 B of Class B auto-skills on sessions per #352 F2"
    );
    assert!(
        !*desk_off_receipt,
        "AFDESK_B_OFF=1 must persist 0 skill receipts on sessions per #352 F2"
    );
    assert_eq!(
        desk_off_cap["instructions"]
            .as_str()
            .expect("afdesk_b_off instructions"),
        ref_inst,
        "AFDESK_B_OFF=1 must preserve Class A instructions byte for byte"
    );
}

#[test]
fn rust_fixture_verifies_raw_body_and_resource_bytes_before_serving() {
    let tmp = TempDirGuard::new("af-mcp-pin-bytes");
    let path = tmp.root.join("pinned");
    let manifest = tmp.root.join("manifest.json");
    let text = "\u{feff}tdd 한글\n";
    fs::write(&path, text).unwrap();
    let pin = json!({"path":path,"bytes":text.len(),"sha256":sha256_lower_hex(text.as_bytes())});
    let mut file = pin.clone();
    file["rel"] = json!("nested/file");
    let mut skill = pin;
    skill["name"] = json!("tdd");
    skill["files"] = json!([file]);
    let mut doc = json!({"schema":1,"skills":[skill]});
    let save = |doc: &Value| fs::write(&manifest, doc.to_string()).unwrap();
    save(&doc);
    let cmd = || {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_fake_af_skill_mcp"));
        cmd.args(["skill", "mcp", "--pin-manifest"]).arg(&manifest);
        cmd
    };
    let mut child = cmd()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    writeln!(
        input,
        "{}",
        json!({"jsonrpc":"2.0","method":"notifications/initialized"})
    )
    .unwrap();
    for (id, (method, params)) in [
        (
            "tools/call",
            json!({"name":"skills_get","arguments":{"id":"tdd"}}),
        ),
        (
            "tools/call",
            json!({"name":"skills_get","arguments":{"name":"tdd"}}),
        ),
        ("resources/read", json!({"uri":"skill://tdd/nested/file"})),
        (
            "tools/call",
            json!({"name":"search_skills","arguments":{"query":"tdd"}}),
        ),
        (
            "tools/call",
            json!({"name":"search_skills","arguments":{"limit":0}}),
        ),
        ("unknown", json!({})),
        ("resources/read", json!({"uri":"skill://tdd/absent"})),
        ("resources/read", json!({"uri":"skill://tdd"})),
    ]
    .into_iter()
    .enumerate()
    {
        writeln!(
            input,
            "{}",
            json!({"jsonrpc":"2.0","id":id,"method":method,"params":params})
        )
        .unwrap();
    }
    drop(input);
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let replies: Vec<Value> = serde_json::Deserializer::from_slice(&output.stdout)
        .into_iter()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(replies.len(), 8);
    for (id, reply) in replies.iter().enumerate() {
        assert_eq!(reply["id"], id);
    }
    assert_eq!(replies[0]["result"]["content"][0]["text"], text);
    assert_eq!(replies[1]["result"]["content"][0]["text"], text);
    assert_eq!(replies[2]["result"]["contents"][0]["text"], text);
    assert_eq!(
        replies[3]["result"]["structuredContent"]["skills"][0]["name"],
        "tdd"
    );
    for (reply, code) in replies[4..].iter().zip([-32602, -32601, -32002, -32602]) {
        assert_eq!(reply["error"]["code"], code);
    }
    for pointer in ["/skills/0", "/skills/0/files/0"] {
        for (key, invalid) in [("bytes", json!(1)), ("sha256", json!("wrong"))] {
            let mut bad = doc.clone();
            bad.pointer_mut(pointer).unwrap()[key] = invalid;
            save(&bad);
            assert_eq!(cmd().output().unwrap().status.code(), Some(2));
        }
    }
    let raw = [0xff; 3];
    fs::write(&path, raw).unwrap();
    for pointer in ["/skills/0", "/skills/0/files/0"] {
        let entry = doc.pointer_mut(pointer).unwrap();
        entry["bytes"] = json!(raw.len());
        entry["sha256"] = json!(sha256_lower_hex(&raw));
    }
    save(&doc);
    assert_eq!(cmd().output().unwrap().status.code(), Some(1));
    assert_eq!(
        Command::new(env!("CARGO_BIN_EXE_fake_af_skill_mcp"))
            .arg("--bogus")
            .output()
            .unwrap()
            .status
            .code(),
        Some(2)
    );
}

#[tokio::test]
async fn behavior_requests_deliver_the_reviewed_qa_procedure_in_the_matching_turn() {
    let release = find_reviewed_release("qa", "1.1.0").unwrap().unwrap();
    let body = std::str::from_utf8(release.raw_skill_md).unwrap();
    let reference = release
        .files
        .iter()
        .find(|(path, _)| *path == "references/behavior-verification.md")
        .unwrap();
    let reference = std::str::from_utf8(reference.1).unwrap();
    for provider in ["claude", "codex", "agy"] {
        let tmp = TempDirGuard::new("af-qa-procedure");
        let data_dir = tmp.root.join("data");
        fs::create_dir_all(&data_dir).unwrap();
        let ws = create_rust_workspace(&tmp.root);
        let v3_af = create_v3_fake_af_bin(&tmp.root);
        let (db, mut session) = open_test_db_with_session(&data_dir, &ws, provider);
        for prompt in [
            "이거 검증해줘",
            "테스트해봐",
            "테스트 코드 작성해줘",
            "왜 검증해?",
        ] {
            let prepared = prepare_session_turn_context_with_skill_mcp_options(
                &db,
                &data_dir,
                &session,
                &ws.display().to_string(),
                prompt,
                SkillMcpSessionOptions {
                    permission: ResolvedPermission::from_parts(
                        ToolProfile::WriteWorker,
                        TurnPermissionPolicy::Supervised,
                        false,
                    ),
                    af_bin_override: Some(v3_af.clone()),
                    afdesk_b_off: false,
                    af_b_off: false,
                },
            )
            .await;
            assert!(
                prepared
                    .skill_mcp
                    .as_ref()
                    .is_some_and(|s| s.has_product_catalog()),
                "{provider}"
            );
            af_desk_server::agent_instructions::persist_session_skill_receipts(
                &data_dir,
                &session.id,
                &prepared.loaded_receipt,
            )
            .unwrap();
            session.resume_token = Some(format!("{provider}-resumed"));
            let delivered = format!(
                "{}\n{}",
                prepared.instructions.as_deref().unwrap_or_default(),
                prepared.effective_prompt
            );
            assert!(
                delivered.contains("Product skill catalog (metadata-only MCP;"),
                "{provider}: {prompt}"
            );
            assert_eq!(delivered.matches(body).count(), 0, "{provider}: {prompt}");
            assert_eq!(
                delivered.matches(reference).count(),
                0,
                "{provider}: {prompt}"
            );
        }
    }
}

#[test]
fn skills_get_contract_diff_between_distribution_and_af_servers_verified_against_lock() {
    use af_desk_server::skill_mcp::wire_contract::{
        ExpectedSkillFile, ExpectedSkillRelease, SkillGetServerKind, SkillVerifyError,
        canonical_skills_get_params, require_full_metadata, verify_skills_get_response,
    };
    use af_skills_mcp::wire::{ProtocolMode, SkillsWireState};

    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .and_then(Path::parent)
        .expect("repo root")
        .to_path_buf();
    let lock_json: Value = serde_json::from_slice(
        &fs::read(repo_root.join("skills/skills.lock.json")).expect("read lock"),
    )
    .expect("parse lock");
    let locked_skill = lock_json["skills"]
        .as_array()
        .expect("skills array")
        .iter()
        .find(|s| s["id"] == "qa-summary")
        .expect("qa-summary in lock");
    let locked_release = locked_skill["releases"]
        .as_array()
        .expect("releases array")
        .iter()
        .find(|r| r["version"] == "1.0.0")
        .expect("qa-summary@1.0.0 in lock");
    let locked_file = locked_release["files"]
        .as_array()
        .expect("files array")
        .iter()
        .find(|f| f["relPath"] == "SKILL.md")
        .expect("SKILL.md in lock");
    let expected_bytes = locked_file["bytes"].as_u64().expect("bytes");
    let expected_sha = locked_file["sha256"].as_str().expect("sha256");
    assert_eq!(expected_bytes, 1494);
    assert_eq!(
        expected_sha,
        "71be67d1972f1e344e8ed802190d03f58fb9640a1d594d1a06df5bb293973382"
    );

    let expected = ExpectedSkillRelease {
        id: "qa-summary".into(),
        version: Some("1.0.0".into()),
        files: vec![ExpectedSkillFile {
            rel_path: "SKILL.md".into(),
            bytes: expected_bytes,
            sha256: expected_sha.into(),
        }],
    };

    let wire =
        SkillsWireState::from_embedded_with_mode(Some("qa-summary"), ProtocolMode::StandardOnly)
            .expect("desk-skills wire");
    let dist_ok = wire
        .dispatch_request(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": canonical_skills_get_params("qa-summary", Some("1.0.0"))
        }))
        .expect("dist ok");
    let dist_verified = verify_skills_get_response(
        SkillGetServerKind::Distribution,
        &dist_ok["result"],
        &expected,
    )
    .expect("verify real desk-skills response");
    assert!(require_full_metadata(&dist_verified).is_ok());

    let dist_name_err = wire
        .dispatch_request(&json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {"name": "skills_get", "arguments": {"name": "qa-summary"}}
        }))
        .expect("dist name err");
    assert_eq!(dist_name_err["error"]["code"], -32602);

    let dist_bad_id = wire
        .dispatch_request(&json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": canonical_skills_get_params("no-such-skill", None)
        }))
        .expect("dist bad id");
    assert_eq!(dist_bad_id["error"]["code"], -32602);

    let dist_bad_digest = wire
        .dispatch_request(&json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "skills_get",
                "arguments": {"id": "qa-summary", "expectedDigest": format!("sha256:{}", "0".repeat(64))}
            }
        }))
        .expect("dist bad digest");
    assert_eq!(dist_bad_digest["error"]["code"], -32602);

    let dist_ext_unsupported = wire
        .dispatch_request(&json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "skills/get",
            "params": {"uri": "skill://desk/releases/1.0.0/qa-summary/SKILL.md"}
        }))
        .expect("dist ext unsupported");
    assert_eq!(dist_ext_unsupported["error"]["code"], -32601);

    let tmp = TempDirGuard::new("af-skills-contract-diff");
    let skill_path = tmp.root.join("SKILL.md");
    let release = find_reviewed_release("qa-summary", "1.0.0")
        .expect("registry")
        .expect("qa-summary@1.0.0");
    let raw_bytes = release.raw_skill_md;
    assert_eq!(raw_bytes.len() as u64, expected_bytes);
    assert_eq!(sha256_lower_hex(raw_bytes), expected_sha);
    fs::write(&skill_path, raw_bytes).expect("write SKILL.md");
    let manifest_path = tmp.root.join("manifest.json");
    fs::write(
        &manifest_path,
        json!({
            "schema": 1,
            "skills": [{
                "name": "qa-summary",
                "version": "1.0.0",
                "description": "QA summary",
                "path": skill_path,
                "bytes": expected_bytes,
                "sha256": expected_sha
            }]
        })
        .to_string(),
    )
    .expect("write manifest");

    for (mode_args, is_dist) in [
        (vec!["skill", "mcp", "--pin-manifest"], false),
        (vec!["skill", "mcp", "--pin-manifest"], true),
    ] {
        fs::write(&skill_path, raw_bytes).expect("restore SKILL.md");
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_fake_af_skill_mcp"));
        cmd.args(&mode_args).arg(&manifest_path);
        if is_dist {
            cmd.args(["--mode", "desk-skills"]);
        }
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn fake server");
        let mut stdin = child.stdin.take().expect("stdin");
        let mut reader = BufReader::new(child.stdout.take().expect("stdout"));
        let mut rpc = |id: u64, method: &str, params: Value| -> Value {
            writeln!(
                stdin,
                "{}",
                json!({"jsonrpc":"2.0","id":id,"method":method,"params":params})
            )
            .expect("write");
            stdin.flush().expect("flush");
            let mut line = String::new();
            reader.read_line(&mut line).expect("read");
            serde_json::from_str(&line).expect("json")
        };

        let ok_id = rpc(
            1,
            "tools/call",
            canonical_skills_get_params("qa-summary", None),
        );
        let kind = if is_dist {
            SkillGetServerKind::Distribution
        } else {
            SkillGetServerKind::Execution
        };
        let verified = verify_skills_get_response(kind, &ok_id["result"], &expected)
            .expect("verify id response");
        if is_dist {
            assert!(require_full_metadata(&verified).is_ok());
        } else {
            assert_eq!(verified.reported_id, None);
            assert!(matches!(
                require_full_metadata(&verified),
                Err(SkillVerifyError::MissingMetadata(_))
            ));
        }

        let by_name = rpc(
            2,
            "tools/call",
            json!({"name": "skills_get", "arguments": {"name": "qa-summary"}}),
        );
        if is_dist {
            assert_eq!(by_name["error"]["code"], -32602);
        } else {
            verify_skills_get_response(
                SkillGetServerKind::Execution,
                &by_name["result"],
                &expected,
            )
            .expect("af keeps name compat");
            let conflict = rpc(
                3,
                "tools/call",
                json!({"name": "skills_get", "arguments": {"id": "qa-summary", "name": "other"}}),
            );
            assert_eq!(conflict["error"]["code"], -32602);
        }

        let bad_id = rpc(
            4,
            "tools/call",
            canonical_skills_get_params("wrong-id", None),
        );
        assert_eq!(bad_id["error"]["code"], -32602);

        let ext_err = rpc(
            5,
            "skills/get",
            json!({"uri": "skill://run/qa-summary/SKILL.md"}),
        );
        assert_eq!(ext_err["error"]["code"], -32601);

        let mut tampered = raw_bytes.to_vec();
        let last = tampered.last_mut().expect("non-empty skill bytes");
        *last = if *last == b'\n' { b' ' } else { b'\n' };
        assert_eq!(tampered.len(), raw_bytes.len());
        fs::write(&skill_path, &tampered).expect("tamper 1 byte in place");
        let tamper_err = rpc(
            6,
            "tools/call",
            canonical_skills_get_params("qa-summary", None),
        );
        assert_eq!(tamper_err["error"]["code"], -32002);
        assert_eq!(
            tamper_err["error"]["message"],
            "pinned resource digest mismatch"
        );

        fs::remove_file(&skill_path).expect("remove file");
        let missing_err = rpc(
            7,
            "tools/call",
            canonical_skills_get_params("qa-summary", None),
        );
        assert_eq!(missing_err["error"]["code"], -32002);

        drop(stdin);
        assert!(child.wait().expect("wait").success());
    }
}

fn create_v2_fake_af_bin(dir: &Path) -> PathBuf {
    let bin = dir.join("af-v2");
    let script = r#"#!/usr/bin/env python3
import hashlib
import json
import os
import sys

def fail(msg):
    sys.stderr.write(msg + "\n")
    sys.exit(2)

args = sys.argv[1:]
if args == ["skill", "mcp", "--help"]:
    print("Usage: af skill mcp --pin-manifest <path>")
    sys.exit(0)
if len(args) != 4 or args[:3] != ["skill", "mcp", "--pin-manifest"]:
    fail("unsupported args")

manifest_path = os.path.abspath(args[3])
try:
    with open(manifest_path, "rb") as f:
        manifest_raw = f.read()
except OSError as e:
    fail(str(e))

manifest_digest = hashlib.sha256(manifest_raw).hexdigest()
manifest = json.loads(manifest_raw.decode("utf-8"))
if set(manifest.keys()) - {"schema", "read_budget_bytes", "skills"}:
    fail("unknown manifest field")
if manifest.get("schema") != 2:
    fail("expected schema 2")
budget = manifest.get("read_budget_bytes")
if not isinstance(budget, int) or isinstance(budget, bool) or budget < 0:
    fail("invalid read_budget_bytes")

skills = {}
for item in manifest.get("skills", []):
    if set(item.keys()) - {"name", "description", "sha256", "path", "mandatory", "bytes", "files"}:
        fail("unknown skill field")
    if "frontmatter" in item:
        fail("frontmatter forbidden in schema 2")
    desc = " ".join(str(item.get("description", "")).split())
    if not desc:
        fail("description required")
    if not isinstance(item.get("bytes"), int) or isinstance(item.get("bytes"), bool):
        fail("bytes required")
    files = {"SKILL.md": (item["path"], item["sha256"], item["bytes"])}
    for comp in item.get("files", []):
        if set(comp.keys()) - {"rel", "path", "sha256", "bytes"}:
            fail("unknown file field")
        if not isinstance(comp.get("bytes"), int) or isinstance(comp.get("bytes"), bool):
            fail("file bytes required")
        files[comp["rel"]] = (comp["path"], comp["sha256"], comp["bytes"])
    skills[item["name"]] = {
        "name": item["name"],
        "description": desc,
        "sha256": item["sha256"],
        "bytes": item["bytes"],
        "mandatory": bool(item.get("mandatory", False)),
        "files": files,
    }

revoked = False
delivered = set()
delivered_bytes = 0

def check_grant():
    global revoked
    if revoked:
        return False
    try:
        with open(manifest_path, "rb") as f:
            cur = f.read()
        if hashlib.sha256(cur).hexdigest() != manifest_digest:
            revoked = True
            return False
        return True
    except OSError:
        revoked = True
        return False

def err(req_id, code, msg):
    return {"jsonrpc": "2.0", "id": req_id, "error": {"code": code, "message": msg}}

def ok(req_id, result):
    return {"jsonrpc": "2.0", "id": req_id, "result": result}

def read_verified(name, rel):
    global delivered_bytes
    if name not in skills:
        return None, err_pair(-32602, "unknown skill")
    entry = skills[name]["files"].get(rel)
    if entry is None:
        return None, err_pair(-32602, "unknown file")
    if rel != "SKILL.md" and name not in delivered:
        return None, err_pair(-32002, "read the skill body before its references")
    path, expected_sha, expected_bytes = entry
    if expected_bytes > max(0, budget - delivered_bytes):
        return None, err_pair(-32002, "skill read budget exhausted")
    try:
        with open(path, "rb") as f:
            raw = f.read(expected_bytes + 1)
    except OSError:
        return None, err_pair(-32002, "resource unavailable")
    if len(raw) != expected_bytes or hashlib.sha256(raw).hexdigest() != expected_sha:
        return None, err_pair(-32002, "pinned resource digest mismatch")
    delivered_bytes += expected_bytes
    delivered.add(name)
    return raw.decode("utf-8"), None

def err_pair(code, msg):
    return (code, msg)

for line in sys.stdin:
    if not line.strip():
        continue
    req = json.loads(line)
    req_id = req.get("id")
    if req_id is None:
        continue
    method = req.get("method", "")
    params = req.get("params") or {}
    if not check_grant():
        print(json.dumps(err(req_id, -32002, "host skill grant expired")), flush=True)
        continue
    out = None
    if method == "initialize":
        out = ok(req_id, {"protocolVersion": params.get("protocolVersion", "2026-07-28"), "capabilities": {"tools": {}, "resources": {}, "extensions": {"io.modelcontextprotocol/skills": {}}}, "serverInfo": {"name": "af-skill-mcp"}})
    elif method == "skills/list":
        offset = int(params.get("cursor") or 0)
        ordered = [skills[k] for k in sorted(skills.keys())][offset:]
        items = [{"uri": f"skill://run/{s['name']}/SKILL.md", "frontmatter": {"name": s["name"], "description": s["description"]}, "mandatory": s["mandatory"]} for s in ordered]
        res = {"skills": items, "resultType": "complete", "ttlMs": 0, "cacheScope": "private"}
        out = ok(req_id, res)
    elif method == "tools/list":
        out = ok(req_id, {"tools": [{"name": "skills_list"}, {"name": "skills_get"}]})
    elif method == "tools/call":
        tool = params.get("name")
        targs = params.get("arguments") or {}
        if tool == "skills_list":
            offset = int(targs.get("cursor") or 0)
            ordered = [skills[k] for k in sorted(skills.keys())][offset:]
            items = [{"name": s["name"], "description": s["description"], "sha256": s["sha256"], "bytes": s["bytes"], "mandatory": s["mandatory"]} for s in ordered]
            payload = {"skills": items}
            out = ok(req_id, {"content": [{"type": "text", "text": json.dumps(payload)}], "structuredContent": payload, "isError": False})
        elif tool == "skills_get":
            name = targs.get("id") or targs.get("name")
            rel = targs.get("file") or "SKILL.md"
            text, e = read_verified(name, rel)
            if e is not None:
                out = err(req_id, e[0], e[1])
            else:
                out = ok(req_id, {"content": [{"type": "text", "text": text}], "isError": False})
        else:
            out = err(req_id, -32602, "unknown tool")
    elif method == "resources/read":
        uri = params.get("uri", "")
        prefix = "skill://run/"
        if not uri.startswith(prefix) or "/" not in uri[len(prefix):]:
            out = err(req_id, -32602, "bad uri")
        else:
            name, rel = uri[len(prefix):].split("/", 1)
            text, e = read_verified(name, rel)
            if e is not None:
                out = err(req_id, e[0], e[1])
            else:
                out = ok(req_id, {"contents": [{"uri": uri, "text": text}]})
    else:
        out = err(req_id, -32601, "method not found")
    if not check_grant():
        out = err(req_id, -32002, "host skill grant expired")
    print(json.dumps(out), flush=True)
"#;
    write_executable(&bin, script);
    bin
}

pub(crate) fn create_v3_fake_af_bin(dir: &Path) -> PathBuf {
    let bin = dir.join("af-v3");
    let script = r#"#!/usr/bin/env python3
import hashlib
import json
import os
import socket
import stat
import sys

ZERO_HOST_KEY = "0" * 32
ZERO_SNAPSHOT = "0" * 64
MAX_MANIFEST_BYTES = 1024 * 1024
MAX_RPC_BYTES = 8192
PAGE_LIMIT = 20

def fail(msg):
    sys.stderr.write(msg + "\n")
    sys.exit(2)

def is_lower_hex(val, length):
    return isinstance(val, str) and len(val) == length and all(c in "0123456789abcdef" for c in val)

def is_valid_name(name):
    return isinstance(name, str) and 1 <= len(name) <= 64 and all(
        c.isascii() and (c.islower() or c.isdigit() or c == "-") for c in name
    )

def is_safe_rel(rel):
    if not isinstance(rel, str) or not rel or rel.startswith("/") or rel.endswith("/"):
        return False
    if "\\" in rel or "\x00" in rel:
        return False
    if any(ord(c) < 32 or ord(c) == 127 or c in "<>" for c in rel):
        return False
    return all(seg and seg not in (".", "..") for seg in rel.split("/"))

def open_no_follow_bytes(path, max_bytes):
    try:
        fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW)
    except OSError:
        return None
    try:
        st = os.fstat(fd)
        if not stat.S_ISREG(st.st_mode):
            return None
        f = os.fdopen(fd, "rb")
        fd = -1
        with f:
            raw = f.read(max_bytes + 1)
    except OSError:
        return None
    finally:
        if fd >= 0:
            os.close(fd)
    if len(raw) > max_bytes:
        return None
    return raw

args = sys.argv[1:]
if args == ["skill", "mcp", "--help"]:
    print("Usage: af skill mcp --pin-manifest <path>")
    sys.exit(0)
if len(args) != 4 or args[:3] != ["skill", "mcp", "--pin-manifest"]:
    fail("unsupported args")

manifest_path = os.path.abspath(args[3])
manifest_raw = open_no_follow_bytes(manifest_path, MAX_MANIFEST_BYTES)
if manifest_raw is None:
    fail("manifest unavailable")

manifest_digest = hashlib.sha256(manifest_raw).hexdigest()
manifest = json.loads(manifest_raw.decode("utf-8"))
if not isinstance(manifest, dict):
    fail("invalid manifest")
expected_keys = {"schema", "read_budget_bytes", "host_key", "snapshot_sha256", "skills"}
if set(manifest.keys()) != expected_keys:
    fail("invalid manifest keys")
if type(manifest.get("schema")) is not int or manifest.get("schema") != 3:
    fail("expected schema 3")
budget = manifest.get("read_budget_bytes")
if type(budget) is not int or budget < 0:
    fail("invalid read_budget_bytes")
host_key = manifest.get("host_key")
if not is_lower_hex(host_key, 32):
    fail("invalid host_key")
snapshot_sha256 = manifest.get("snapshot_sha256")
if not is_lower_hex(snapshot_sha256, 64):
    fail("invalid snapshot_sha256")
raw_skills = manifest.get("skills")
if not isinstance(raw_skills, list):
    fail("invalid skills")

is_probe = (
    raw_skills == []
    and budget == 0
    and host_key == ZERO_HOST_KEY
    and snapshot_sha256 == ZERO_SNAPSHOT
)
if not is_probe:
    if host_key == ZERO_HOST_KEY or snapshot_sha256 == ZERO_SNAPSHOT or not raw_skills:
        fail("invalid non-probe manifest")

skills = {}
req_skill_keys = {"name", "source", "version", "description", "sha256", "path", "mandatory", "bytes"}
opt_skill_keys = req_skill_keys | {"files"}
req_file_keys = {"rel", "path", "sha256", "bytes"}
for item in raw_skills:
    if not isinstance(item, dict):
        fail("invalid skill entry")
    keys = set(item.keys())
    if not req_skill_keys.issubset(keys) or keys - opt_skill_keys:
        fail("invalid skill keys")
    if "frontmatter" in item:
        fail("frontmatter forbidden in schema 3")
    name = item["name"]
    if not is_valid_name(name) or name in skills:
        fail("invalid or duplicate skill name")
    source = item["source"]
    version = item["version"]
    if not isinstance(source, str) or not (1 <= len(source) <= 64):
        fail("invalid source")
    if not isinstance(version, str) or not (1 <= len(version) <= 64):
        fail("invalid version")
    desc = " ".join(str(item["description"]).split())
    if not desc:
        fail("description required")
    if type(item["bytes"]) is not int or item["bytes"] < 0:
        fail("bytes required")
    if type(item["mandatory"]) is not bool:
        fail("mandatory required")
    if not is_lower_hex(item["sha256"], 64):
        fail("invalid sha256")
    if not isinstance(item["path"], str) or not item["path"]:
        fail("invalid path")
    files = {"SKILL.md": (item["path"], item["sha256"], item["bytes"])}
    comp_list = item.get("files", [])
    if not isinstance(comp_list, list):
        fail("invalid files")
    for comp in comp_list:
        if not isinstance(comp, dict) or set(comp.keys()) != req_file_keys:
            fail("invalid file entry")
        rel = comp["rel"]
        if rel == "SKILL.md" or not is_safe_rel(rel) or rel in files:
            fail("invalid file rel")
        if type(comp["bytes"]) is not int or comp["bytes"] < 0:
            fail("file bytes required")
        if not is_lower_hex(comp["sha256"], 64):
            fail("file sha256 required")
        if not isinstance(comp["path"], str) or not comp["path"]:
            fail("file path required")
        files[rel] = (comp["path"], comp["sha256"], comp["bytes"])
    skills[name] = {
        "name": name,
        "source": source,
        "version": version,
        "description": desc,
        "sha256": item["sha256"],
        "bytes": item["bytes"],
        "mandatory": item["mandatory"],
        "files": files,
    }

ordered = [skills[k] for k in sorted(skills.keys())]
revoked = False
delivered = set()
delivered_bytes = 0

def host_rpc(payload):
    if is_probe:
        return False
    body = json.dumps(payload, separators=(",", ":")).encode("utf-8") + b"\n"
    if len(body) > MAX_RPC_BYTES or b"\r" in body or b"\x00" in body:
        return False
    tmp_root = os.path.realpath("/tmp")
    rpc_dir = os.path.join(tmp_root, f"afskill-{host_key}")
    rpc_sock = os.path.join(rpc_dir, "rpc")
    try:
        uid = os.getuid()
        dir_st = os.lstat(rpc_dir)
        if not stat.S_ISDIR(dir_st.st_mode) or dir_st.st_uid != uid or (stat.S_IMODE(dir_st.st_mode) & 0o077) != 0:
            return False
        sock_st = os.lstat(rpc_sock)
        if not stat.S_ISSOCK(sock_st.st_mode) or sock_st.st_uid != uid or (stat.S_IMODE(sock_st.st_mode) & 0o077) != 0:
            return False
        sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        sock.settimeout(3.0)
        try:
            sock.connect(rpc_sock)
            sock.sendall(body)
            resp = b""
            while len(resp) < 16 and not resp.endswith(b"\n"):
                chunk = sock.recv(16 - len(resp))
                if not chunk:
                    break
                resp += chunk
            return resp == b"ok\n"
        finally:
            sock.close()
    except OSError:
        return False

def check_grant():
    global revoked
    if revoked:
        return False
    cur = open_no_follow_bytes(manifest_path, MAX_MANIFEST_BYTES)
    if cur is None or hashlib.sha256(cur).hexdigest() != manifest_digest:
        revoked = True
        return False
    return True

def err(req_id, code, msg):
    return {"jsonrpc": "2.0", "id": req_id, "error": {"code": code, "message": msg}}

def ok(req_id, result):
    return {"jsonrpc": "2.0", "id": req_id, "result": result}

def parse_cursor(cursor):
    if cursor is None:
        return 0, None
    if not isinstance(cursor, str) or not cursor or any(c.isspace() for c in cursor):
        return None, "invalid cursor"
    if ":" not in cursor:
        return None, "invalid cursor"
    off_str, digest = cursor.split(":", 1)
    if not off_str.isdigit() or not is_lower_hex(digest, 64) or digest != snapshot_sha256:
        return None, "invalid cursor"
    offset = int(off_str)
    if offset < 0 or offset > len(ordered):
        return None, "invalid cursor"
    return offset, None

def authorize_and_slice(cursor_val, limit_val):
    limit = PAGE_LIMIT if limit_val is None else limit_val
    if type(limit) is not int:
        return None, (-32602, "invalid page size")
    if not host_rpc({"grant": manifest_digest, "op": "list", "cursor": cursor_val, "limit": limit}):
        return None, (-32002, "skill catalog request denied")
    offset, cerr = parse_cursor(cursor_val)
    if cerr is not None:
        return None, (-32602, cerr)
    page = ordered[offset:offset + limit]
    end = offset + len(page)
    next_cursor = f"{end}:{snapshot_sha256}" if end < len(ordered) else None
    return (page, next_cursor), None

def read_verified(name, rel):
    global delivered_bytes
    if name not in skills:
        return None, (-32602, "unknown skill")
    if not is_safe_rel(rel) or rel not in skills[name]["files"]:
        return None, (-32602, "unknown file")
    if rel != "SKILL.md" and name not in delivered:
        return None, (-32002, "read the skill body before its references")
    path, expected_sha, expected_bytes = skills[name]["files"][rel]
    if expected_bytes > max(0, budget - delivered_bytes):
        return None, (-32002, "skill read budget exhausted")
    if not check_grant():
        return None, (-32002, "host skill grant expired")
    if not host_rpc({"grant": manifest_digest, "op": "read", "name": name, "rel": rel}):
        return None, (-32002, "skill read denied")
    raw = open_no_follow_bytes(path, expected_bytes)
    if raw is None or len(raw) != expected_bytes or hashlib.sha256(raw).hexdigest() != expected_sha:
        return None, (-32002, "pinned resource digest mismatch")
    try:
        text = raw.decode("utf-8")
    except UnicodeDecodeError:
        return None, (-32002, "pinned resource is not valid utf-8")
    if not check_grant():
        return None, (-32002, "host skill grant expired")
    if not host_rpc({"grant": manifest_digest, "op": "delivered", "name": name, "rel": rel}):
        return None, (-32002, "skill delivery denied")
    if not check_grant():
        return None, (-32002, "host skill grant expired")
    delivered_bytes += expected_bytes
    if rel == "SKILL.md":
        delivered.add(name)
    return (skills[name], text, expected_sha, expected_bytes), None

for line in sys.stdin:
    if not line.strip():
        continue
    req = json.loads(line)
    req_id = req.get("id")
    if req_id is None:
        continue
    method = req.get("method", "")
    params = req.get("params") or {}
    if not check_grant():
        print(json.dumps(err(req_id, -32002, "host skill grant expired")), flush=True)
        continue
    if is_probe:
        if method == "skills/list":
            out = ok(req_id, {"skills": [], "ttlMs": 0, "snapshot_sha256": ZERO_SNAPSHOT})
        else:
            out = err(req_id, -32601, "method not found")
        print(json.dumps(out), flush=True)
        continue
    out = None
    if method == "initialize":
        out = ok(req_id, {
            "protocolVersion": params.get("protocolVersion", "2026-07-28"),
            "capabilities": {
                "tools": {},
                "resources": {},
                "extensions": {"io.modelcontextprotocol/skills": {}},
            },
            "serverInfo": {"name": "af-skill-mcp"},
        })
    elif method == "skills/list":
        sliced, e = authorize_and_slice(params.get("cursor"), params.get("limit"))
        if e is not None:
            out = err(req_id, e[0], e[1])
        else:
            page, next_cursor = sliced
            items = [{
                "uri": f"skill://run/{s['name']}/SKILL.md",
                "name": s["name"],
                "source": s["source"],
                "version": s["version"],
                "frontmatter": {"name": s["name"], "description": s["description"]},
                "sha256": s["sha256"],
                "bytes": s["bytes"],
                "mandatory": s["mandatory"],
            } for s in page]
            res = {"skills": items, "snapshot_sha256": snapshot_sha256, "ttlMs": 0, "cacheScope": "private"}
            if next_cursor is not None:
                res["nextCursor"] = next_cursor
            else:
                res["resultType"] = "complete"
            out = ok(req_id, res)
    elif method == "resources/list":
        sliced, e = authorize_and_slice(params.get("cursor"), params.get("limit"))
        if e is not None:
            out = err(req_id, e[0], e[1])
        else:
            page, next_cursor = sliced
            resources = [{
                "uri": f"skill://run/{s['name']}/SKILL.md",
                "name": s["name"],
                "source": s["source"],
                "version": s["version"],
                "sha256": s["sha256"],
                "bytes": s["bytes"],
            } for s in page]
            res = {"resources": resources, "snapshot_sha256": snapshot_sha256, "ttlMs": 0}
            if next_cursor is not None:
                res["nextCursor"] = next_cursor
            out = ok(req_id, res)
    elif method == "tools/list":
        out = ok(req_id, {"tools": [{"name": "skills_list"}, {"name": "skills_get"}]})
    elif method == "tools/call":
        tool = params.get("name")
        targs = params.get("arguments") or {}
        if tool == "skills_list":
            sliced, e = authorize_and_slice(targs.get("cursor"), targs.get("limit"))
            if e is not None:
                out = err(req_id, e[0], e[1])
            else:
                page, next_cursor = sliced
                items = [{
                    "name": s["name"],
                    "source": s["source"],
                    "version": s["version"],
                    "description": s["description"],
                    "sha256": s["sha256"],
                    "bytes": s["bytes"],
                    "mandatory": s["mandatory"],
                } for s in page]
                payload = {"skills": items, "snapshot_sha256": snapshot_sha256}
                if next_cursor is not None:
                    payload["nextCursor"] = next_cursor
                out = ok(req_id, {
                    "content": [{"type": "text", "text": json.dumps(payload)}],
                    "structuredContent": payload,
                    "isError": False,
                })
        elif tool == "skills_get":
            sid = targs.get("id")
            sname = targs.get("name")
            if sid is not None and sname is not None and sid != sname:
                out = err(req_id, -32602, "conflicting id and name")
            else:
                name = sid if sid is not None else sname
                rel = targs.get("file") or "SKILL.md"
                loaded, e = read_verified(name, rel)
                if e is not None:
                    out = err(req_id, e[0], e[1])
                else:
                    meta, text, sha, fbytes = loaded
                    out = ok(req_id, {
                        "content": [{"type": "text", "text": text}],
                        "structuredContent": {
                            "name": meta["name"],
                            "source": meta["source"],
                            "version": meta["version"],
                            "file": rel,
                            "sha256": sha,
                            "bytes": fbytes,
                            "text": text,
                        },
                        "isError": False,
                    })
        else:
            out = err(req_id, -32602, "unknown tool")
    elif method == "skills/get":
        uri = params.get("uri", "")
        prefix = "skill://run/"
        if isinstance(uri, str) and uri.startswith(prefix) and "/" in uri[len(prefix):]:
            name, rel = uri[len(prefix):].split("/", 1)
        else:
            name = params.get("id") or params.get("name")
            rel = params.get("file") or "SKILL.md"
        loaded, e = read_verified(name, rel)
        if e is not None:
            out = err(req_id, e[0], e[1])
        else:
            meta, text, sha, fbytes = loaded
            out = ok(req_id, {
                "name": meta["name"],
                "source": meta["source"],
                "version": meta["version"],
                "file": rel,
                "sha256": sha,
                "bytes": fbytes,
                "text": text,
            })
    elif method == "resources/read":
        uri = params.get("uri", "")
        prefix = "skill://run/"
        if not isinstance(uri, str) or not uri.startswith(prefix) or "/" not in uri[len(prefix):]:
            out = err(req_id, -32602, "bad uri")
        else:
            name, rel = uri[len(prefix):].split("/", 1)
            loaded, e = read_verified(name, rel)
            if e is not None:
                out = err(req_id, e[0], e[1])
            else:
                meta, text, sha, fbytes = loaded
                out = ok(req_id, {
                    "contents": [{
                        "uri": uri,
                        "name": meta["name"],
                        "source": meta["source"],
                        "version": meta["version"],
                        "sha256": sha,
                        "bytes": fbytes,
                        "text": text,
                    }]
                })
    else:
        out = err(req_id, -32601, "method not found")
    if not check_grant():
        out = err(req_id, -32002, "host skill grant expired")
    print(json.dumps(out), flush=True)
"#;
    write_executable(&bin, script);
    bin
}

#[cfg(unix)]
fn skill_host_socket_paths(host_key: &str) -> (PathBuf, PathBuf) {
    let dir = fs::canonicalize("/tmp")
        .expect("canonical /tmp")
        .join(format!("afskill-{host_key}"));
    let sock = dir.join("rpc");
    (dir, sock)
}

#[cfg(unix)]
fn raw_skill_host_rpc(host_key: &str, payload: &Value) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    use std::os::unix::net::UnixStream;

    let (_, sock) = skill_host_socket_paths(host_key);
    let mut stream = UnixStream::connect(&sock)?;
    stream.set_read_timeout(Some(Duration::from_secs(3)))?;
    stream.set_write_timeout(Some(Duration::from_secs(3)))?;
    let mut body = serde_json::to_vec(payload)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
    body.push(b'\n');
    stream.write_all(&body)?;
    stream.flush()?;
    let mut reply = Vec::new();
    stream.read_to_end(&mut reply)?;
    Ok(reply)
}

fn spawn_mcp_stdio(
    active: &af_desk_server::skill_mcp::ActiveSkillMcpSession,
    cwd: &Path,
) -> (
    Child,
    std::process::ChildStdin,
    BufReader<std::process::ChildStdout>,
) {
    let mut child = Command::new(&active.attachment.command)
        .args(&active.attachment.args)
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn v3 af skill mcp");
    let stdin = child.stdin.take().expect("stdin");
    let reader = BufReader::new(child.stdout.take().expect("stdout"));
    (child, stdin, reader)
}

fn mcp_rpc_line(
    stdin: &mut std::process::ChildStdin,
    reader: &mut BufReader<std::process::ChildStdout>,
    req: &Value,
) -> (String, Value) {
    writeln!(stdin, "{req}").expect("write rpc");
    stdin.flush().expect("flush rpc");
    let mut line = String::new();
    reader.read_line(&mut line).expect("read rpc");
    let parsed: Value = serde_json::from_str(&line).expect("parse rpc");
    (line, parsed)
}

fn count_files_recursive(dir: &Path) -> usize {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    let mut total = 0usize;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            total += count_files_recursive(&path);
        } else if path.is_file() {
            total += 1;
        }
    }
    total
}

#[tokio::test]
async fn product_catalog_v2_lists_all_allowed_in_fixed_order_with_paging_and_zero_eager_copy_or_injection()
 {
    let tmp = TempDirGuard::new("af-skill-mcp-v2-catalog");
    let data_dir = tmp.root.join("data");
    fs::create_dir_all(&data_dir).expect("data dir");
    let ws = create_rust_workspace(&tmp.root);
    let fake_v1_af = PathBuf::from(env!("CARGO_BIN_EXE_fake_af_skill_mcp"));
    let old_af = create_old_af_bin(&tmp.root);
    let v2_only_af = create_v2_fake_af_bin(&tmp.root);
    let v3_af = create_v3_fake_af_bin(&tmp.root);

    assert!(probe_af_supports_skill_mcp_v2(&v3_af));
    assert!(!probe_af_supports_skill_mcp_v2(&v2_only_af));
    assert!(!probe_af_supports_skill_mcp_v2(&fake_v1_af));
    assert!(!probe_af_supports_skill_mcp_v2(&old_af));

    let (db, session) = open_test_db_with_session(&data_dir, &ws, "claude");
    let perm = ResolvedPermission::from_parts(
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::Supervised,
        false,
    );
    let opts = SkillMcpSessionOptions {
        permission: perm,
        af_bin_override: Some(v3_af.clone()),
        afdesk_b_off: false,
        af_b_off: false,
    };

    let prep_code = prepare_session_turn_context_with_skill_mcp_options(
        &db,
        &data_dir,
        &session,
        &ws.display().to_string(),
        "Implement a Rust parser module with codebase-design and security-audit checks",
        opts.clone(),
    )
    .await;
    let prep_mail = prepare_session_turn_context_with_skill_mcp_options(
        &db,
        &data_dir,
        &session,
        &ws.display().to_string(),
        "고객에게 보낼 일정 안내 메일 초안을 작성해줘",
        opts,
    )
    .await;

    let active_code = prep_code
        .skill_mcp
        .as_ref()
        .expect("v3 catalog MCP must attach for coding prompt");
    let active_mail = prep_mail
        .skill_mcp
        .as_ref()
        .expect("v3 catalog MCP must attach for writing prompt");
    assert!(active_code.has_product_catalog());
    assert!(active_mail.has_product_catalog());
    assert!(prep_code.staged_skills_dir.is_none());
    assert!(prep_mail.staged_skills_dir.is_none());
    assert!(prep_code.loaded_receipt.is_empty());
    assert!(prep_mail.loaded_receipt.is_empty());
    assert!(!prep_code.effective_prompt.contains("<<<skill-mcp "));
    assert!(!prep_code.effective_prompt.contains("### Skill: "));
    assert!(!prep_mail.effective_prompt.contains("<<<skill-mcp "));
    assert!(!prep_mail.effective_prompt.contains("### Skill: "));

    let catalog_code = prep_code
        .worker_skill_catalog
        .as_ref()
        .expect("worker_skill_catalog for coding prompt");
    let catalog_mail = prep_mail
        .worker_skill_catalog
        .as_ref()
        .expect("worker_skill_catalog for writing prompt");
    assert_eq!(catalog_code.entries, catalog_mail.entries);
    assert!(catalog_code.total_count > SKILL_MCP_CATALOG_DEFAULT_PAGE_SIZE);
    assert_eq!(catalog_code.entries.len(), active_code.skill_count);

    let manifest_dir = active_code
        .manifest_path
        .parent()
        .expect("manifest parent")
        .to_path_buf();
    let manifest_raw = fs::read(&active_code.manifest_path).expect("read manifest v3");
    let grant = sha256_lower_hex(&manifest_raw);
    let manifest: Value = serde_json::from_slice(&manifest_raw).expect("parse manifest v3");
    assert_eq!(manifest["schema"], json!(SKILL_MCP_PIN_MANIFEST_SCHEMA_V3));
    assert_eq!(
        manifest["read_budget_bytes"],
        json!(MAX_AUTO_SKILLS_PROMPT_BYTES as u64)
    );
    let host_key = manifest["host_key"].as_str().expect("host_key");
    assert_eq!(host_key.len(), 32);
    assert!(
        host_key
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    );
    assert_ne!(host_key, "0".repeat(32));
    let snapshot_sha256 = manifest["snapshot_sha256"]
        .as_str()
        .expect("snapshot_sha256");
    assert_eq!(snapshot_sha256, catalog_code.snapshot_sha256);

    let manifest_skills = manifest["skills"].as_array().expect("manifest skills");
    assert_eq!(manifest_skills.len(), catalog_code.total_count);
    let mut manifest_names = Vec::with_capacity(manifest_skills.len());
    for skill in manifest_skills {
        assert!(skill.get("frontmatter").is_none());
        assert!(!skill["source"].as_str().expect("source").is_empty());
        assert!(!skill["version"].as_str().expect("version").is_empty());
        assert!(skill["bytes"].as_u64().is_some());
        assert!(!skill["description"].as_str().expect("desc").is_empty());
        manifest_names.push(skill["name"].as_str().expect("name").to_string());
    }
    let expected_ids: Vec<String> = catalog_code.entries.iter().map(|e| e.id.clone()).collect();
    assert_eq!(manifest_names, expected_ids);

    #[cfg(unix)]
    let (rpc_dir, rpc_sock) = {
        use std::os::unix::fs::{FileTypeExt, PermissionsExt};
        let (dir, sock) = skill_host_socket_paths(host_key);
        let dir_meta = fs::symlink_metadata(&dir).expect("stat rpc dir");
        assert!(!dir_meta.file_type().is_symlink() && dir_meta.is_dir());
        assert_eq!(dir_meta.permissions().mode() & 0o777, 0o700);
        let sock_meta = fs::symlink_metadata(&sock).expect("stat rpc sock");
        assert!(!sock_meta.file_type().is_symlink() && sock_meta.file_type().is_socket());
        assert_eq!(sock_meta.permissions().mode() & 0o777, 0o600);
        (dir, sock)
    };

    let skills_root = manifest_dir.join("skills");
    assert_eq!(
        count_files_recursive(&skills_root),
        0,
        "prepare must materialize 0 skill bodies or reference files"
    );

    let chosen_entry = catalog_code
        .entries
        .iter()
        .find(|e| e.reference_count.unwrap_or(0) > 0)
        .expect("embedded skill with companion reference");
    let chosen_release = find_reviewed_release(&chosen_entry.id, &chosen_entry.version)
        .expect("registry")
        .expect("chosen release");
    let chosen_ref_rel = chosen_release
        .release
        .files
        .iter()
        .find(|f| f.rel_path != "SKILL.md")
        .expect("companion file")
        .rel_path
        .clone();
    let chosen_ref_raw = chosen_release
        .files
        .iter()
        .find(|(rel, _)| *rel == chosen_ref_rel)
        .expect("companion bytes")
        .1;

    let other_entry = catalog_code
        .entries
        .iter()
        .find(|e| e.id != chosen_entry.id && e.reference_count.unwrap_or(0) > 0)
        .expect("second embedded skill with companion reference");
    let other_release = find_reviewed_release(&other_entry.id, &other_entry.version)
        .expect("registry")
        .expect("other release");
    let other_ref_rel = other_release
        .release
        .files
        .iter()
        .find(|f| f.rel_path != "SKILL.md")
        .expect("other companion file")
        .rel_path
        .clone();

    let (mut child, mut stdin, mut reader) = spawn_mcp_stdio(active_code, &manifest_dir);
    let mut next_id = 1u64;
    let mut call = |method: &str, params: Value| -> (String, Value) {
        let id = next_id;
        next_id += 1;
        mcp_rpc_line(
            &mut stdin,
            &mut reader,
            &json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}),
        )
    };

    let (_, init) = call("initialize", json!({"protocolVersion":"2026-07-28"}));
    assert_eq!(init["result"]["protocolVersion"], json!("2026-07-28"));

    let mut cursor: Option<String> = None;
    let mut paged_ids = Vec::new();
    let mut pages = 0usize;
    loop {
        let mut params =
            json!({"_meta": {"io.modelcontextprotocol/protocolVersion": "2026-07-28"}});
        if let Some(cur) = cursor.as_deref() {
            params["cursor"] = json!(cur);
        }
        let (line, list_resp) = call("skills/list", params);
        assert!(
            list_resp.get("error").is_none(),
            "skills/list error: {list_resp}"
        );
        assert!(!line.contains(&manifest_dir.display().to_string()));
        assert_eq!(list_resp["result"]["ttlMs"], json!(0));
        assert_eq!(
            list_resp["result"]["snapshot_sha256"],
            json!(snapshot_sha256)
        );
        let page_skills = list_resp["result"]["skills"].as_array().expect("skills");
        assert!(!page_skills.is_empty());
        for item in page_skills {
            assert!(!item["source"].as_str().expect("source").is_empty());
            assert!(!item["version"].as_str().expect("version").is_empty());
            assert_eq!(item["sha256"].as_str().expect("sha256").len(), 64);
            assert!(item["bytes"].as_u64().is_some());
            paged_ids.push(item["name"].as_str().expect("name").to_string());
        }
        pages += 1;
        match list_resp["result"]["nextCursor"].as_str() {
            Some(next) => cursor = Some(next.to_string()),
            None => break,
        }
    }
    assert!(pages >= 2);
    assert_eq!(paged_ids, expected_ids);
    assert_eq!(
        count_files_recursive(&skills_root),
        0,
        "listing and paging via child stdio must materialize 0 skill files"
    );

    let (tool_list_line, tool_list_resp) = call(
        "tools/call",
        json!({"name": "skills_list", "arguments": {}}),
    );
    assert!(tool_list_resp.get("error").is_none());
    assert!(!tool_list_line.contains(&manifest_dir.display().to_string()));
    let tool_payload = &tool_list_resp["result"]["structuredContent"];
    assert_eq!(tool_payload["snapshot_sha256"], json!(snapshot_sha256));
    assert!(tool_payload["nextCursor"].as_str().is_some());
    let tool_first_page: Vec<String> = tool_payload["skills"]
        .as_array()
        .expect("tool skills")
        .iter()
        .map(|item| {
            assert!(!item["source"].as_str().expect("source").is_empty());
            assert!(!item["version"].as_str().expect("version").is_empty());
            item["name"].as_str().expect("name").to_string()
        })
        .collect();
    assert_eq!(
        tool_first_page,
        expected_ids[..SKILL_MCP_CATALOG_DEFAULT_PAGE_SIZE].to_vec()
    );

    let (res_list_line, res_list_resp) = call("resources/list", json!({}));
    assert!(res_list_resp.get("error").is_none());
    assert!(!res_list_line.contains(&manifest_dir.display().to_string()));
    assert_eq!(
        res_list_resp["result"]["snapshot_sha256"],
        json!(snapshot_sha256)
    );
    assert_eq!(count_files_recursive(&skills_root), 0);

    for (method, params, label) in [
        ("skills/list", json!({"cursor": "bad"}), "bad_cursor"),
        (
            "skills/list",
            json!({"cursor": format!("0 :{snapshot_sha256}")}),
            "whitespace_cursor",
        ),
        (
            "skills/list",
            json!({"cursor": "0:0000000000000000000000000000000000000000000000000000000000000000"}),
            "wrong_snapshot_cursor",
        ),
        (
            "tools/call",
            json!({"name": "skills_list", "arguments": {"limit": 5}}),
            "bad_limit",
        ),
        (
            "tools/call",
            json!({"name": "skills_get", "arguments": {"id": chosen_entry.id, "file": "../SKILL.md"}}),
            "traversal_rel",
        ),
        (
            "tools/call",
            json!({"name": "skills_get", "arguments": {"id": chosen_entry.id, "file": chosen_ref_rel}}),
            "ref_before_body_tool",
        ),
        (
            "resources/read",
            json!({"uri": format!("skill://run/{}/{chosen_ref_rel}", chosen_entry.id)}),
            "ref_before_body_resource",
        ),
        (
            "tools/call",
            json!({"name": "skills_get", "arguments": {"id": "no-such-skill"}}),
            "unknown_skill",
        ),
    ] {
        let (_, denied) = call(method, params);
        assert!(
            denied.get("error").is_some(),
            "{label} must be denied: {denied}"
        );
    }

    #[cfg(unix)]
    {
        let peer_raw = fs::read(&active_mail.manifest_path).expect("peer manifest");
        let peer: Value = serde_json::from_slice(&peer_raw).expect("peer json");
        let peer_key = peer["host_key"].as_str().expect("peer key");
        let peer_grant = sha256_lower_hex(&peer_raw);
        for (key, foreign) in [(peer_key, &grant), (host_key, &peer_grant)] {
            assert_eq!(
                raw_skill_host_rpc(key, &json!({"grant": foreign, "op": "read", "name": chosen_entry.id, "rel": "SKILL.md"})).expect("cross-turn read"),
                b"no\n"
            );
        }
        assert_eq!(
            raw_skill_host_rpc(
                host_key,
                &json!({"grant": grant, "op": "delivered", "name": chosen_entry.id, "rel": "SKILL.md"}),
            )
            .expect("forged delivered rpc"),
            b"no\n"
        );
        assert_eq!(
            raw_skill_host_rpc(
                host_key,
                &json!({"grant": "0".repeat(64), "op": "list", "cursor": null, "limit": SKILL_MCP_CATALOG_DEFAULT_PAGE_SIZE}),
            )
            .expect("wrong grant rpc"),
            b"no\n"
        );
        assert_eq!(
            raw_skill_host_rpc(
                host_key,
                &json!({"grant": grant, "op": "read", "name": chosen_entry.id, "rel": chosen_ref_rel}),
            )
            .expect("ref before body host rpc"),
            b"no\n"
        );
        assert_eq!(
            raw_skill_host_rpc(
                host_key,
                &json!({"grant": grant, "op": "read", "name": chosen_entry.id, "rel": "../SKILL.md"}),
            )
            .expect("traversal host rpc"),
            b"no\n"
        );
    }
    assert_eq!(count_files_recursive(&skills_root), 0);

    let (body_line, body_resp) = call(
        "tools/call",
        json!({"name": "skills_get", "arguments": {"id": chosen_entry.id}}),
    );
    assert!(
        body_resp.get("error").is_none(),
        "skills_get error: {body_resp}"
    );
    assert!(!body_line.contains(&manifest_dir.display().to_string()));
    let body_text = body_resp["result"]["content"][0]["text"]
        .as_str()
        .expect("body text");
    assert_eq!(body_text.len(), chosen_release.raw_skill_md.len());
    assert_eq!(
        sha256_lower_hex(body_text.as_bytes()),
        sha256_lower_hex(chosen_release.raw_skill_md)
    );
    assert_eq!(
        body_resp["result"]["structuredContent"]["source"],
        json!(EMBEDDED_REVIEWED_CATALOG_SOURCE)
    );
    assert_eq!(
        body_resp["result"]["structuredContent"]["version"],
        json!(chosen_entry.version)
    );
    assert_eq!(
        count_files_recursive(&skills_root),
        1,
        "child reading one SKILL.md must materialize only that single file"
    );
    assert!(
        !skills_root.join(&other_entry.id).exists(),
        "unselected skill must remain private on disk"
    );

    let (_, other_ref_denied) = call(
        "resources/read",
        json!({"uri": format!("skill://run/{}/{other_ref_rel}", other_entry.id)}),
    );
    assert!(other_ref_denied.get("error").is_some());
    assert_eq!(count_files_recursive(&skills_root), 1);
    assert!(!skills_root.join(&other_entry.id).exists());

    let (ref_line, ref_resp) = call(
        "resources/read",
        json!({"uri": format!("skill://run/{}/{chosen_ref_rel}", chosen_entry.id)}),
    );
    assert!(
        ref_resp.get("error").is_none(),
        "resources/read error: {ref_resp}"
    );
    assert!(!ref_line.contains(&manifest_dir.display().to_string()));
    let ref_text = ref_resp["result"]["contents"][0]["text"]
        .as_str()
        .expect("ref text");
    assert_eq!(ref_text.len(), chosen_ref_raw.len());
    assert_eq!(
        sha256_lower_hex(ref_text.as_bytes()),
        sha256_lower_hex(chosen_ref_raw)
    );
    assert_eq!(count_files_recursive(&skills_root), 2);
    assert!(!skills_root.join(&other_entry.id).exists());

    #[cfg(unix)]
    assert_eq!(
        raw_skill_host_rpc(
            host_key,
            &json!({"grant": grant, "op": "delivered", "name": chosen_entry.id, "rel": "SKILL.md"}),
        )
        .expect("replayed delivered rpc"),
        b"no\n"
    );

    let events = active_code.product_catalog_events();
    assert!(events.iter().any(|e| {
        e.op == ProductSkillCatalogOpKind::List && e.outcome == ProductSkillCatalogOutcome::Allowed
    }));
    assert_eq!(
        events
            .iter()
            .filter(|e| {
                e.op == ProductSkillCatalogOpKind::Read
                    && e.outcome == ProductSkillCatalogOutcome::Allowed
            })
            .count(),
        2
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| {
                e.op == ProductSkillCatalogOpKind::Delivered
                    && e.outcome == ProductSkillCatalogOutcome::Allowed
            })
            .count(),
        2
    );
    assert!(events.iter().any(|e| {
        e.op == ProductSkillCatalogOpKind::List && e.outcome == ProductSkillCatalogOutcome::Denied
    }));
    assert!(events.iter().any(|e| {
        e.op == ProductSkillCatalogOpKind::Read
            && e.outcome == ProductSkillCatalogOutcome::Denied
            && e.reason == Some("body_not_yet_read")
    }));
    assert!(events.iter().any(|e| {
        e.op == ProductSkillCatalogOpKind::Delivered
            && e.outcome == ProductSkillCatalogOutcome::Denied
            && e.reason == Some("read_not_recorded")
    }));

    let manifest_backup = fs::read(&active_code.manifest_path).expect("backup manifest");
    active_code.revoke_product_catalog();
    fs::write(&active_code.manifest_path, &manifest_backup).expect("restore manifest bytes");
    #[cfg(unix)]
    assert!(!rpc_dir.exists() && !rpc_sock.exists());
    for (method, params, label) in [
        ("skills/list", json!({}), "list_after_revoke"),
        ("resources/list", json!({}), "resources_list_after_revoke"),
        (
            "tools/call",
            json!({"name": "skills_get", "arguments": {"id": chosen_entry.id}}),
            "chosen_get_after_revoke",
        ),
        (
            "tools/call",
            json!({"name": "skills_get", "arguments": {"id": other_entry.id}}),
            "other_get_after_revoke",
        ),
    ] {
        let (_, after) = call(method, params);
        assert!(
            after.get("error").is_some(),
            "{label} must fail after revoke"
        );
    }
    #[cfg(unix)]
    assert!(
        raw_skill_host_rpc(
            host_key,
            &json!({"grant": grant, "op": "list", "cursor": null, "limit": SKILL_MCP_CATALOG_DEFAULT_PAGE_SIZE}),
        )
        .is_err()
    );
    let scope = active_code.product_catalog_scope_key().expect("scope key");
    assert_eq!(
        active_code.list_product_catalog_page(scope, 5, None),
        Err(ProductSkillCatalogError::Revoked)
    );
    assert_eq!(
        active_code.read_product_catalog_file(
            scope,
            EMBEDDED_REVIEWED_CATALOG_SOURCE,
            &chosen_entry.id,
            "SKILL.md"
        ),
        Err(ProductSkillCatalogError::Revoked)
    );
    assert!(
        active_code
            .product_catalog_events()
            .iter()
            .any(|e| e.op == ProductSkillCatalogOpKind::Revoked)
    );
    drop(stdin);
    assert!(child.wait().expect("wait v3 child").success());

    let zero_budget_active = maybe_prepare_product_catalog_skill_mcp_with_af_bin(
        &data_dir,
        &v3_af,
        SupportedProvider::Claude,
        catalog_mail,
        0,
        &[],
        false,
    )
    .expect("zero budget session attaches metadata-only catalog");
    let zero_dir = zero_budget_active
        .manifest_path
        .parent()
        .expect("zero manifest parent")
        .to_path_buf();
    let (mut z_child, mut z_stdin, mut z_reader) = spawn_mcp_stdio(&zero_budget_active, &zero_dir);
    let (_, z_list) = mcp_rpc_line(
        &mut z_stdin,
        &mut z_reader,
        &json!({"jsonrpc":"2.0","id":1,"method":"skills/list","params":{}}),
    );
    assert!(z_list.get("error").is_none());
    let (_, z_get) = mcp_rpc_line(
        &mut z_stdin,
        &mut z_reader,
        &json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"skills_get","arguments":{"id":chosen_entry.id}}}),
    );
    assert!(z_get.get("error").is_some());
    assert_eq!(count_files_recursive(&zero_dir.join("skills")), 0);
    drop(z_stdin);
    assert!(z_child.wait().expect("wait zero budget child").success());
    drop(zero_budget_active);

    drop(prep_code);
    drop(prep_mail);
    assert!(!manifest_dir.exists());
}

#[tokio::test]
async fn product_catalog_v2_respects_b_off_no_tools_unattended_policy_and_host_transport() {
    let tmp = TempDirGuard::new("af-skill-mcp-v2-guards");
    let data_dir = tmp.root.join("data");
    fs::create_dir_all(&data_dir).expect("data dir");
    let ws = create_rust_workspace(&tmp.root);
    let v3_af = create_v3_fake_af_bin(&tmp.root);

    let (db, mut session) = open_test_db_with_session(&data_dir, &ws, "claude");
    let supervised = ResolvedPermission::from_parts(
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::Supervised,
        false,
    );
    let no_tools =
        ResolvedPermission::from_parts(ToolProfile::NoTools, TurnPermissionPolicy::ReadOnly, false);
    let unattended = ResolvedPermission::from_parts(
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::UnattendedReject,
        true,
    );
    let prompt = "Implement a Rust state machine with codebase-design";

    for (label, perm, afdesk_b_off, af_b_off) in [
        ("AFDESK_B_OFF=1", supervised, true, false),
        ("AF_B_OFF=1", supervised, false, true),
        ("NoTools", no_tools, false, false),
        ("UnattendedReject", unattended, false, false),
    ] {
        let prepared = prepare_session_turn_context_with_skill_mcp_options(
            &db,
            &data_dir,
            &session,
            &ws.display().to_string(),
            prompt,
            SkillMcpSessionOptions {
                permission: perm,
                af_bin_override: Some(v3_af.clone()),
                afdesk_b_off,
                af_b_off,
            },
        )
        .await;
        assert!(
            prepared.skill_mcp.is_none(),
            "{label} must block v3 catalog"
        );
        assert!(
            prepared.worker_skill_catalog.is_none(),
            "{label} must omit worker_skill_catalog"
        );
    }

    session.start_meta = Some(json!({"autoSkills": false}));
    let disabled = prepare_session_turn_context_with_skill_mcp_options(
        &db,
        &data_dir,
        &session,
        &ws.display().to_string(),
        prompt,
        SkillMcpSessionOptions {
            permission: supervised,
            af_bin_override: Some(v3_af.clone()),
            afdesk_b_off: false,
            af_b_off: false,
        },
    )
    .await;
    assert!(disabled.skill_mcp.is_none());
    assert!(disabled.worker_skill_catalog.is_none());

    session.start_meta = Some(json!({"pinnedSkills": [MANDATORY_CODING_PRINCIPLES_SKILL_ID]}));
    let pinned = prepare_session_turn_context_with_skill_mcp_options(
        &db,
        &data_dir,
        &session,
        &ws.display().to_string(),
        prompt,
        SkillMcpSessionOptions {
            permission: supervised,
            af_bin_override: Some(v3_af.clone()),
            afdesk_b_off: false,
            af_b_off: false,
        },
    )
    .await;
    assert!(
        pinned
            .skill_mcp
            .as_ref()
            .is_some_and(|s| s.has_product_catalog())
    );
    assert!(pinned.effective_prompt.contains(&format!(
        "### Skill: {MANDATORY_CODING_PRINCIPLES_SKILL_ID}@"
    )));
    assert_eq!(pinned.loaded_receipt.len(), 1);
    assert_eq!(
        pinned.loaded_receipt[0].slug,
        MANDATORY_CODING_PRINCIPLES_SKILL_ID
    );
    assert!(!pinned.effective_prompt.contains("<<<skill-mcp "));

    let scope = worker_skill_catalog_scope_key(None, &session.id, None);
    let policy = AutoSkillsPolicy::default();
    let valid_snapshot = resolve_worker_product_skill_catalog(
        &scope,
        Some(SupportedProvider::Claude),
        &policy,
        false,
    )
    .expect("valid snapshot");
    for provider in SupportedProvider::ALL {
        let attached = maybe_prepare_product_catalog_skill_mcp_with_af_bin(
            &data_dir,
            &v3_af,
            provider,
            &valid_snapshot,
            MAX_AUTO_SKILLS_PROMPT_BYTES as u64,
            &[],
            false,
        );
        assert_eq!(
            attached.is_some(),
            provider.descriptor().to_dto(true).capabilities.skills_mcp,
            "provider {provider:?} transport mismatch"
        );
    }

    let mut tampered = valid_snapshot.clone();
    tampered.snapshot_sha256 = "0".repeat(64);
    assert!(
        maybe_prepare_product_catalog_skill_mcp_with_af_bin(
            &data_dir,
            &v3_af,
            SupportedProvider::Claude,
            &tampered,
            MAX_AUTO_SKILLS_PROMPT_BYTES as u64,
            &[],
            false,
        )
        .is_none()
    );
}

#[tokio::test]
async fn mixed_product_and_project_catalog_v3_fixed_name_order_prompt_invariance_lazy_reads_and_failures()
 {
    use af_desk_server::agent_instructions::project_skill_trust::PROJECT_APPROVED_CATALOG_SOURCE;
    use af_desk_server::config::{Config, HostMode};
    use af_desk_server::server::spawn_server;
    use af_desk_server::skill_mcp::{
        ProductSkillCatalogFileKind,
        maybe_prepare_product_catalog_skill_mcp_with_af_bin_and_project_db,
    };
    use af_skill_bundle::auto_resolve::RegisteredSkillCatalog;

    let tmp = TempDirGuard::new("af-skill-mcp-v3-mixed");
    let data_dir = tmp.root.join("data");
    let lock_dir = tmp.root.join("lock");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&lock_dir).expect("lock dir");
    let ws = create_rust_workspace(&tmp.root);
    let approved_body = "---\nname: a0-project-guide\ndescription: Approved project guide for mixed catalog\n---\nAAA_PROJECT_GUIDE_BODY_4773\n";
    let approved_ref = "AAA_PROJECT_GUIDE_REF_4773\n";
    let unapproved_body = "---\nname: unapproved-local\ndescription: Unapproved local skill\n---\nUNAPPROVED_LOCAL_BODY_4773\n";
    let approved_dir = ws.join(".agent-flow/skills/a0-project-guide");
    fs::create_dir_all(approved_dir.join("references")).expect("refs dir");
    fs::write(approved_dir.join("SKILL.md"), approved_body).expect("write approved skill");
    fs::write(approved_dir.join("references/notes.md"), approved_ref).expect("write approved ref");
    let unapproved_dir = ws.join(".agent-flow/skills/unapproved-local");
    fs::create_dir_all(&unapproved_dir).expect("unapproved dir");
    fs::write(unapproved_dir.join("SKILL.md"), unapproved_body).expect("write unapproved skill");

    let cfg = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: E2E_TEST_TOKEN.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home: lock_dir,
        data_dir: Some(data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        version: "0.2.0-test".to_string(),
        instance_id: "mixed-catalog-v3-e2e".to_string(),
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let srv = spawn_server(cfg, None).await.expect("spawn server");
    let port = srv.port();

    let (st, proj_resp) = http_json_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "MixedCatalog", "path": ws.display().to_string() })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{proj_resp}");
    let pid = proj_resp["project"]["id"]
        .as_str()
        .expect("pid")
        .to_string();

    let (st, skills_resp) = http_json_req(
        port,
        Method::GET,
        &format!("/api/agent-config/skills?projectId={pid}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{skills_resp}");
    let approval = skills_resp["projectTrust"]["candidates"]
        .as_array()
        .expect("candidates")
        .iter()
        .find(|c| c["approval"]["slug"] == "a0-project-guide")
        .expect("a0-project-guide candidate")["approval"]
        .clone();
    assert_eq!(skills_resp["projectTrust"]["version"], json!(0));

    let (st, patch_resp) = http_json_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "projects": {
                (&pid): {
                    "approvedSkills": [approval],
                    "approvedSkillsVersion": 0
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{patch_resp}");
    assert_eq!(
        patch_resp["projects"][&pid]["approvedSkillsVersion"],
        json!(1)
    );

    let db = Arc::new(
        DeskDb::open(
            &data_dir.join("agentflow.db"),
            Some(&af_desk_db::test_support::migrations_dir()),
        )
        .expect("open server db"),
    );
    let (session, _) = db
        .create_session(
            &json!({
                "projectId": pid,
                "role": "worker",
                "title": "mixed-v3",
                "provider": "claude",
                "cwd": ws.display().to_string(),
                "permissionMode": "supervised",
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create session");
    let v3_af = create_v3_fake_af_bin(&tmp.root);
    let perm = ResolvedPermission::from_parts(
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::Supervised,
        false,
    );
    let opts = SkillMcpSessionOptions {
        permission: perm,
        af_bin_override: Some(v3_af.clone()),
        afdesk_b_off: false,
        af_b_off: false,
    };

    let prompts = [
        "Implement a Rust parser module with codebase-design and security-audit checks",
        "고객에게 보낼 일정 안내 메일 초안을 작성해줘",
        "DB 스키마 설계를 도와줘",
        "Review this PR diff",
    ];
    let mut prepared_list = Vec::with_capacity(prompts.len());
    for prompt in prompts {
        let prep = prepare_session_turn_context_with_skill_mcp_options(
            &db,
            &data_dir,
            &session,
            &ws.display().to_string(),
            prompt,
            opts.clone(),
        )
        .await;
        assert!(prep.staged_skills_dir.is_none());
        assert!(prep.loaded_receipt.is_empty());
        assert!(!prep.effective_prompt.contains("<<<skill-mcp "));
        assert!(!prep.effective_prompt.contains("### Skill: "));
        assert!(
            !prep
                .effective_prompt
                .contains("AAA_PROJECT_GUIDE_BODY_4773")
        );
        assert!(!prep.effective_prompt.contains("AAA_PROJECT_GUIDE_REF_4773"));
        assert!(!prep.effective_prompt.contains("UNAPPROVED_LOCAL_BODY_4773"));
        assert!(
            !prep
                .instructions
                .as_deref()
                .unwrap_or_default()
                .contains("AAA_PROJECT_GUIDE_BODY_4773")
        );
        assert!(
            !prep
                .instructions
                .as_deref()
                .unwrap_or_default()
                .contains("AAA_PROJECT_GUIDE_REF_4773")
        );
        prepared_list.push(prep);
    }

    let first_catalog = prepared_list[0]
        .worker_skill_catalog
        .as_ref()
        .expect("mixed catalog present");
    assert!(
        first_catalog
            .entries
            .iter()
            .any(|e| e.id == "a0-project-guide" && e.source == PROJECT_APPROVED_CATALOG_SOURCE)
    );
    assert!(
        first_catalog
            .entries
            .iter()
            .any(|e| e.source == EMBEDDED_REVIEWED_CATALOG_SOURCE)
    );
    assert!(
        !first_catalog
            .entries
            .iter()
            .any(|e| e.id == "unapproved-local")
    );
    for (idx, prep) in prepared_list.iter().enumerate().skip(1) {
        let cat = prep.worker_skill_catalog.as_ref().expect("catalog present");
        assert_ne!(
            cat.snapshot_sha256, first_catalog.snapshot_sha256,
            "prompt #{idx} must use a distinct attempt snapshot"
        );
        assert_eq!(
            cat.entries, first_catalog.entries,
            "prompt #{idx} changed candidate set or order"
        );
    }

    let mut reversed = first_catalog.entries.clone();
    reversed.reverse();
    let recatalog = RegisteredSkillCatalog::from_entries(reversed).expect("reversed catalog");
    assert_eq!(
        recatalog
            .snapshot_sha256(&first_catalog.scope_key)
            .expect("reversed snapshot"),
        first_catalog.snapshot_sha256
    );
    assert_eq!(recatalog.entries(), first_catalog.entries.as_slice());

    let active = prepared_list[0].skill_mcp.as_ref().expect("active v3 mcp");
    let manifest_dir = active
        .manifest_path
        .parent()
        .expect("manifest parent")
        .to_path_buf();
    let skills_root = manifest_dir.join("skills");
    assert_eq!(count_files_recursive(&skills_root), 0);

    let scope = active.product_catalog_scope_key().expect("scope key");
    let manifest_dir_str = manifest_dir.display().to_string();
    let mut host_ids = Vec::new();
    let mut host_cursor: Option<String> = None;
    loop {
        let page = active
            .list_product_catalog_page(
                scope,
                SKILL_MCP_CATALOG_DEFAULT_PAGE_SIZE,
                host_cursor.as_deref(),
            )
            .expect("host page");
        for entry in &page.entries {
            let entry_val = serde_json::to_value(entry).expect("serialize host entry");
            assert!(
                !entry_val.to_string().contains(&manifest_dir_str),
                "host entry leaked manifest_dir"
            );
            let entry_obj = entry_val.as_object().expect("host entry object");
            for forbidden in [
                "score",
                "rank",
                "priority",
                "body",
                "instructionsMd",
                "path",
            ] {
                assert!(
                    !entry_obj.contains_key(forbidden),
                    "host entry contains forbidden key {forbidden}"
                );
            }
            host_ids.push(entry.id.clone());
        }
        match page.next_cursor {
            Some(next) => host_cursor = Some(next),
            None => break,
        }
    }
    assert!(host_ids.len() > SKILL_MCP_CATALOG_DEFAULT_PAGE_SIZE);
    assert_eq!(host_ids[0], "a0-project-guide");
    assert!(host_ids.windows(2).all(|w| w[0] < w[1]));
    assert!(!host_ids.iter().any(|id| id == "unapproved-local"));

    let manifest_val: Value =
        serde_json::from_slice(&fs::read(&active.manifest_path).expect("read pin manifest"))
            .expect("parse pin manifest");
    let manifest_names: Vec<String> = manifest_val["skills"]
        .as_array()
        .expect("manifest skills")
        .iter()
        .map(|item| {
            item["name"]
                .as_str()
                .expect("manifest skill name")
                .to_string()
        })
        .collect();
    assert_eq!(manifest_names, host_ids);
    assert_eq!(manifest_names[0], "a0-project-guide");
    assert!(manifest_names.windows(2).all(|w| w[0] < w[1]));

    let (mut child, mut stdin, mut reader) = spawn_mcp_stdio(active, &manifest_dir);
    let mut next_id = 1u64;
    let mut call = |method: &str, params: Value| -> (String, Value) {
        let id = next_id;
        next_id += 1;
        mcp_rpc_line(
            &mut stdin,
            &mut reader,
            &json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}),
        )
    };
    let (_, init) = call("initialize", json!({"protocolVersion":"2026-07-28"}));
    assert_eq!(init["result"]["protocolVersion"], json!("2026-07-28"));

    let mut stdio_ids = Vec::new();
    let mut stdio_cursor: Option<String> = None;
    let mut saw_project_entry = false;
    loop {
        let mut params =
            json!({"_meta": {"io.modelcontextprotocol/protocolVersion": "2026-07-28"}});
        if let Some(cur) = stdio_cursor.as_deref() {
            params["cursor"] = json!(cur);
        }
        let (line, resp) = call("skills/list", params);
        assert!(resp.get("error").is_none(), "skills/list error: {resp}");
        assert!(!line.contains(&manifest_dir.display().to_string()));
        for item in resp["result"]["skills"].as_array().expect("skills") {
            let obj = item.as_object().expect("skill obj");
            for forbidden in [
                "score",
                "rank",
                "priority",
                "body",
                "instructionsMd",
                "path",
            ] {
                assert!(!obj.contains_key(forbidden), "forbidden key {forbidden}");
            }
            let name = item["name"].as_str().expect("name").to_string();
            if name == "a0-project-guide" {
                assert_eq!(item["source"], json!(PROJECT_APPROVED_CATALOG_SOURCE));
                assert!(!item["version"].as_str().expect("version").is_empty());
                saw_project_entry = true;
            }
            stdio_ids.push(name);
        }
        match resp["result"]["nextCursor"].as_str() {
            Some(next) => stdio_cursor = Some(next.to_string()),
            None => break,
        }
    }
    assert!(saw_project_entry);
    assert_eq!(stdio_ids, host_ids);
    assert_eq!(count_files_recursive(&skills_root), 0);

    let (_, ref_before_body) = call(
        "resources/read",
        json!({"uri": "skill://run/a0-project-guide/references/notes.md"}),
    );
    assert!(ref_before_body.get("error").is_some());
    assert_eq!(count_files_recursive(&skills_root), 0);

    let (_, body_resp) = call(
        "tools/call",
        json!({"name": "skills_get", "arguments": {"id": "a0-project-guide"}}),
    );
    assert!(body_resp.get("error").is_none(), "{body_resp}");
    assert_eq!(
        body_resp["result"]["content"][0]["text"].as_str(),
        Some(approved_body)
    );
    assert_eq!(
        body_resp["result"]["structuredContent"]["source"],
        json!(PROJECT_APPROVED_CATALOG_SOURCE)
    );
    assert_eq!(count_files_recursive(&skills_root), 1);

    let (_, missing_ref_resp) = call(
        "resources/read",
        json!({"uri": "skill://run/a0-project-guide/references/missing.md"}),
    );
    assert!(missing_ref_resp.get("error").is_some());
    assert_eq!(count_files_recursive(&skills_root), 1);

    let (_, ref_resp) = call(
        "resources/read",
        json!({"uri": "skill://run/a0-project-guide/references/notes.md"}),
    );
    assert!(ref_resp.get("error").is_none(), "{ref_resp}");
    assert_eq!(
        ref_resp["result"]["contents"][0]["text"].as_str(),
        Some(approved_ref)
    );
    assert_eq!(count_files_recursive(&skills_root), 2);

    let events = active.product_catalog_events();
    assert!(events.iter().any(|e| {
        e.op == ProductSkillCatalogOpKind::List && e.outcome == ProductSkillCatalogOutcome::Allowed
    }));
    assert!(events.iter().any(|e| {
        e.op == ProductSkillCatalogOpKind::Read
            && e.outcome == ProductSkillCatalogOutcome::Allowed
            && e.skill_id.as_deref() == Some("a0-project-guide")
            && e.file_kind == Some(ProductSkillCatalogFileKind::Body)
            && e.source.as_deref() == Some(PROJECT_APPROVED_CATALOG_SOURCE)
            && e.approval_version == Some(1)
    }));
    assert!(events.iter().any(|e| {
        e.op == ProductSkillCatalogOpKind::Delivered
            && e.outcome == ProductSkillCatalogOutcome::Allowed
            && e.skill_id.as_deref() == Some("a0-project-guide")
            && e.file_kind == Some(ProductSkillCatalogFileKind::Reference)
            && e.source.as_deref() == Some(PROJECT_APPROVED_CATALOG_SOURCE)
            && e.approval_version == Some(1)
    }));
    drop(stdin);
    assert!(child.wait().expect("wait mixed child").success());

    let partial_active = maybe_prepare_product_catalog_skill_mcp_with_af_bin_and_project_db(
        &data_dir,
        &v3_af,
        SupportedProvider::Claude,
        first_catalog,
        approved_body.len() as u64,
        &[],
        Arc::clone(&db),
    )
    .expect("partial budget mixed catalog");
    let partial_dir = partial_active
        .manifest_path
        .parent()
        .expect("partial dir")
        .to_path_buf();
    let (mut p_child, mut p_stdin, mut p_reader) = spawn_mcp_stdio(&partial_active, &partial_dir);
    let (_, p_body) = mcp_rpc_line(
        &mut p_stdin,
        &mut p_reader,
        &json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"skills_get","arguments":{"id":"a0-project-guide"}}}),
    );
    assert!(p_body.get("error").is_none(), "{p_body}");
    assert_eq!(count_files_recursive(&partial_dir.join("skills")), 1);
    let (_, p_ref) = mcp_rpc_line(
        &mut p_stdin,
        &mut p_reader,
        &json!({"jsonrpc":"2.0","id":2,"method":"resources/read","params":{"uri":"skill://run/a0-project-guide/references/notes.md"}}),
    );
    assert!(
        p_ref.get("error").is_some(),
        "ref exceeding remaining budget must fail"
    );
    let partial_scope = partial_active
        .product_catalog_scope_key()
        .expect("partial scope");
    assert!(matches!(
        partial_active.read_product_catalog_file(
            partial_scope,
            PROJECT_APPROVED_CATALOG_SOURCE,
            "a0-project-guide",
            "references/notes.md",
        ),
        Err(ProductSkillCatalogError::BudgetExhausted { .. })
    ));
    assert_eq!(count_files_recursive(&partial_dir.join("skills")), 1);
    drop(p_stdin);
    assert!(p_child.wait().expect("wait partial child").success());
    drop(partial_active);

    let revoke_active = maybe_prepare_product_catalog_skill_mcp_with_af_bin_and_project_db(
        &data_dir,
        &v3_af,
        SupportedProvider::Claude,
        first_catalog,
        MAX_AUTO_SKILLS_PROMPT_BYTES as u64,
        &[],
        Arc::clone(&db),
    )
    .expect("revoke test mixed catalog");
    let revoke_dir = revoke_active
        .manifest_path
        .parent()
        .expect("revoke dir")
        .to_path_buf();
    let (mut r_child, mut r_stdin, mut r_reader) = spawn_mcp_stdio(&revoke_active, &revoke_dir);
    let (_, r_list_before) = mcp_rpc_line(
        &mut r_stdin,
        &mut r_reader,
        &json!({"jsonrpc":"2.0","id":1,"method":"skills/list","params":{}}),
    );
    assert!(r_list_before.get("error").is_none(), "{r_list_before}");
    assert_eq!(count_files_recursive(&revoke_dir.join("skills")), 0);

    let (st, revoke_resp) = http_json_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "projects": {
                (&pid): {
                    "approvedSkills": [],
                    "approvedSkillsVersion": 1
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{revoke_resp}");
    let (_, r_get_after) = mcp_rpc_line(
        &mut r_stdin,
        &mut r_reader,
        &json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"skills_get","arguments":{"id":"a0-project-guide"}}}),
    );
    assert!(
        r_get_after.get("error").is_some(),
        "revoked project skill must fail"
    );
    assert_eq!(count_files_recursive(&revoke_dir.join("skills")), 0);
    assert!(revoke_active.product_catalog_events().iter().any(|e| {
        e.op == ProductSkillCatalogOpKind::Read
            && e.outcome == ProductSkillCatalogOutcome::Denied
            && e.skill_id.as_deref() == Some("a0-project-guide")
            && e.file_kind == Some(ProductSkillCatalogFileKind::Body)
            && e.reason == Some("revoked")
    }));
    revoke_active.revoke_product_catalog();
    assert!(
        revoke_active
            .product_catalog_events()
            .iter()
            .any(|e| e.op == ProductSkillCatalogOpKind::Revoked)
    );
    drop(r_stdin);
    assert!(r_child.wait().expect("wait revoke child").success());
    drop(revoke_active);

    drop(prepared_list);
    srv.shutdown().await;
}

#[tokio::test]
async fn approved_project_skills_4775_mixed_selection_isolation_and_exclusion_diagnostics() {
    use af_desk_server::agent_instructions::project_skill_trust::{
        PROJECT_APPROVED_CATALOG_SOURCE, ProjectSkillExposureSnapshot,
        persist_project_skill_exposures, resume_token_needs_project_skill_reseed,
    };
    use af_desk_server::agent_instructions::{
        ProjectSkillCatalogContext, resolve_worker_product_skill_catalog_for_project,
    };
    use af_desk_server::config::{Config, HostMode};
    use af_desk_server::server::spawn_server;
    use af_desk_server::session_runner::resolve_session_turn_instructions_with_receipts;
    use af_desk_server::skill_mcp::ProductSkillCatalogFileKind;
    use af_desk_server::skill_mcp::maybe_prepare_product_catalog_skill_mcp_with_af_bin_and_project_db;
    use af_skill_bundle::store::MAX_TEXT_FILE_BYTES;

    let tmp = TempDirGuard::new("af-project-skills-4775");
    let data_dir = tmp.root.join("data");
    let lock_dir = tmp.root.join("lock");
    let empty_home = tmp.root.join("empty-home");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&lock_dir).expect("lock dir");
    fs::create_dir_all(&empty_home).expect("empty home");

    let ws_a = create_rust_workspace(&tmp.root);
    let ws_b = tmp.root.join("other-project");
    fs::create_dir_all(ws_b.join("src")).expect("ws_b src");
    fs::write(
        ws_b.join("Cargo.toml"),
        "[package]\nname = \"other\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .expect("ws_b Cargo.toml");

    let form_body = "---\nname: a0-customer-form\ndescription: Customer writing form template\n---\nCUSTOMER_FORM_SECRET_4775\n";
    let form_ref = "CUSTOMER_FORM_REF_4775\n";
    let form_dir = ws_a.join(".agent-flow/skills/a0-customer-form");
    fs::create_dir_all(form_dir.join("references")).expect("form refs dir");
    fs::write(form_dir.join("SKILL.md"), form_body).expect("write form skill");
    fs::write(form_dir.join("references/template.md"), form_ref).expect("write form ref");

    let repro_body = "---\nname: a1-customer-repro\ndescription: Customer incident repro procedure\n---\nCUSTOMER_REPRO_SECRET_4775\n";
    let repro_ref = "CUSTOMER_REPRO_REF_4775\n";
    let repro_dir = ws_a.join(".claude/skills/a1-customer-repro");
    fs::create_dir_all(repro_dir.join("references")).expect("repro refs dir");
    fs::write(repro_dir.join("SKILL.md"), repro_body).expect("write repro skill");
    fs::write(repro_dir.join("references/steps.md"), repro_ref).expect("write repro ref");

    let shadow_dir = ws_a.join(".claude/skills/codebase-design");
    fs::create_dir_all(&shadow_dir).expect("shadow dir");
    fs::write(
        shadow_dir.join("SKILL.md"),
        "---\nname: codebase-design\ndescription: Local shadow\n---\nLOCAL_SHADOW_BODY_4775\n",
    )
    .expect("write shadow skill");

    let outside_secret = tmp.root.join("outside.md");
    fs::write(
        &outside_secret,
        "---\nname: evil-link\ndescription: Outside symlink\n---\nEVIL_LINK_SECRET_4775\n",
    )
    .expect("write outside secret");
    #[cfg(unix)]
    {
        let evil_dir = ws_a.join(".agents/skills/evil-link");
        fs::create_dir_all(&evil_dir).expect("evil dir");
        std::os::unix::fs::symlink(&outside_secret, evil_dir.join("SKILL.md"))
            .expect("symlink evil skill");
    }

    let cfg = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: E2E_TEST_TOKEN.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home: lock_dir,
        data_dir: Some(data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        version: "0.2.0-test".to_string(),
        instance_id: "project-skills-4775-e2e".to_string(),
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let srv = spawn_server(cfg, None).await.expect("spawn server");
    let port = srv.port();

    let (st, proj_a) = http_json_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "ProjA", "path": ws_a.display().to_string() })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{proj_a}");
    let pid_a = proj_a["project"]["id"].as_str().expect("pid_a").to_string();

    let (st, proj_b) = http_json_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "ProjB", "path": ws_b.display().to_string() })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{proj_b}");
    let pid_b = proj_b["project"]["id"].as_str().expect("pid_b").to_string();

    let (st, skills_resp) = http_json_req(
        port,
        Method::GET,
        &format!("/api/agent-config/skills?projectId={pid_a}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{skills_resp}");
    let skills_resp_str = skills_resp.to_string();
    assert!(!skills_resp_str.contains("CUSTOMER_FORM_SECRET_4775"));
    assert!(!skills_resp_str.contains("CUSTOMER_REPRO_SECRET_4775"));
    assert!(!skills_resp_str.contains("EVIL_LINK_SECRET_4775"));

    let candidates = skills_resp["projectTrust"]["candidates"]
        .as_array()
        .expect("candidates");
    assert!(
        !candidates
            .iter()
            .any(|c| c["approval"]["slug"] == "evil-link")
    );
    let form_approval = candidates
        .iter()
        .find(|c| c["approval"]["slug"] == "a0-customer-form")
        .expect("a0-customer-form candidate")["approval"]
        .clone();
    let repro_approval = candidates
        .iter()
        .find(|c| c["approval"]["slug"] == "a1-customer-repro")
        .expect("a1-customer-repro candidate")["approval"]
        .clone();
    assert_eq!(form_approval["source"], json!(".agent-flow/skills"));
    assert_eq!(repro_approval["source"], json!(".claude/skills"));

    let (st, patch_resp) = http_json_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "projects": {
                (&pid_a): {
                    "approvedSkills": [form_approval, repro_approval],
                    "approvedSkillsVersion": 0
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{patch_resp}");
    assert_eq!(
        patch_resp["projects"][&pid_a]["approvedSkillsVersion"],
        json!(1)
    );

    let persisted_settings: Value =
        serde_json::from_slice(&fs::read(data_dir.join("settings.json")).expect("read settings"))
            .expect("parse settings");
    let persisted_pins = persisted_settings["projects"][&pid_a]
        [af_desk_db::settings::PROJECT_APPROVED_SKILLS_PINS_KEY]["pins"]
        .as_array()
        .expect("persisted approvedSkillsPins");
    assert_eq!(persisted_pins.len(), 2);
    for pin in persisted_pins {
        assert!(!pin["description"].as_str().expect("pin desc").is_empty());
        assert_eq!(pin["skillMdSha256"].as_str().expect("pin md sha").len(), 64);
        assert_eq!(pin["treeSha256"].as_str().expect("pin tree sha").len(), 64);
        let files = pin["files"].as_array().expect("pin files");
        assert_eq!(files.len(), 1);
        assert_eq!(files[0]["sha256"].as_str().expect("file sha").len(), 64);
        assert!(files[0]["bytes"].as_u64().expect("file bytes") > 0);
    }

    let proj_a_ctx = ProjectSkillCatalogContext {
        data_dir: data_dir.clone(),
        project_id: pid_a.clone(),
        project_root: ws_a.clone(),
    };
    let proj_b_ctx = ProjectSkillCatalogContext {
        data_dir: data_dir.clone(),
        project_id: pid_b.clone(),
        project_root: ws_b.clone(),
    };
    let policy = AutoSkillsPolicy::default();
    let mut baseline_entries = None;
    for provider in SupportedProvider::ALL {
        let snap = resolve_worker_product_skill_catalog_for_project(
            "project:a|session:s1|turn:t1",
            Some(provider),
            &policy,
            false,
            Some(&proj_a_ctx),
        );
        if provider.skill_transport() == SkillTransport::Host {
            assert!(snap.is_none(), "host transport must return None");
            continue;
        }
        let snap = snap.expect("catalog for non-host provider");
        assert!(
            snap.entries
                .iter()
                .any(|e| e.id == "a0-customer-form" && e.source == PROJECT_APPROVED_CATALOG_SOURCE)
        );
        assert!(
            snap.entries
                .iter()
                .any(|e| e.id == "a1-customer-repro" && e.source == PROJECT_APPROVED_CATALOG_SOURCE)
        );
        assert!(
            snap.entries
                .iter()
                .any(|e| e.id == "write-for-work" && e.source == EMBEDDED_REVIEWED_CATALOG_SOURCE)
        );
        assert!(
            snap.entries
                .iter()
                .any(|e| e.id == "diagnosing-bugs" && e.source == EMBEDDED_REVIEWED_CATALOG_SOURCE)
        );
        assert!(!snap.entries.iter().any(|e| e.id == "evil-link"));
        if let Some(ref expected) = baseline_entries {
            assert_eq!(&snap.entries, expected, "provider={provider:?} diverged");
        } else {
            baseline_entries = Some(snap.entries);
        }
    }

    let proj_b_snap = resolve_worker_product_skill_catalog_for_project(
        "project:b|session:sb|turn:tb",
        Some(SupportedProvider::Claude),
        &policy,
        false,
        Some(&proj_b_ctx),
    )
    .expect("proj b catalog");
    assert!(
        !proj_b_snap
            .entries
            .iter()
            .any(|e| e.source == PROJECT_APPROVED_CATALOG_SOURCE)
    );

    let db = Arc::new(
        DeskDb::open(
            &data_dir.join("agentflow.db"),
            Some(&af_desk_db::test_support::migrations_dir()),
        )
        .expect("open server db"),
    );
    let (everyday_sess, _) = db
        .create_session(
            &json!({
                "projectId": null,
                "role": "agent",
                "title": "everyday-4775",
                "provider": "claude",
                "cwd": empty_home.display().to_string(),
                "startMeta": {
                    "sessionMode": "general",
                    "pinnedSkills": ["a0-customer-form", "write-for-work"]
                }
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create everyday session");
    let v3_af = create_v3_fake_af_bin(&tmp.root);
    let perm = ResolvedPermission::from_parts(
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::Supervised,
        false,
    );
    let opts = SkillMcpSessionOptions {
        permission: perm,
        af_bin_override: Some(v3_af.clone()),
        afdesk_b_off: false,
        af_b_off: false,
    };
    let everyday_prep = prepare_session_turn_context_with_skill_mcp_options(
        &db,
        &data_dir,
        &everyday_sess,
        &ws_a.display().to_string(),
        "오늘 일정 정리 도와줘",
        opts.clone(),
    )
    .await;
    assert!(everyday_prep.worker_skill_catalog.is_none());
    assert!(everyday_prep.skill_mcp.is_none());
    assert!(everyday_prep.loaded_receipt.is_empty());
    assert!(
        !everyday_prep
            .effective_prompt
            .contains("CUSTOMER_FORM_SECRET_4775")
    );
    assert!(
        !everyday_prep
            .instructions
            .as_deref()
            .unwrap_or_default()
            .contains("CUSTOMER_FORM_SECRET_4775")
    );

    let (pinned_sess, _) = db
        .create_session(
            &json!({
                "projectId": pid_a,
                "role": "worker",
                "title": "pinned-4775",
                "provider": "codex",
                "cwd": ws_a.display().to_string(),
                "startMeta": {
                    "pinnedSkills": ["write-for-work", "codebase-design", "write-for-work"]
                }
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create pinned session");
    let (pinned_inst, pinned_receipts) = resolve_session_turn_instructions_with_receipts(
        &db,
        &data_dir,
        &pinned_sess,
        &ws_a.display().to_string(),
        Some("draft and design"),
    )
    .await;
    let pinned_slugs: Vec<&str> = pinned_receipts.iter().map(|r| r.slug.as_str()).collect();
    assert_eq!(pinned_slugs, vec!["write-for-work", "codebase-design"]);
    assert!(
        !pinned_inst
            .as_deref()
            .unwrap_or_default()
            .contains("LOCAL_SHADOW_BODY_4775")
    );

    let (worker_sess, _) = db
        .create_session(
            &json!({
                "projectId": pid_a,
                "role": "worker",
                "title": "mixed-4775",
                "provider": "claude",
                "cwd": ws_a.display().to_string(),
                "permissionMode": "supervised",
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create worker session");
    let prep_zero = prepare_session_turn_context_with_skill_mcp_options(
        &db,
        &data_dir,
        &worker_sess,
        &ws_a.display().to_string(),
        "작업을 도와줘",
        opts.clone(),
    )
    .await;
    let snap_a = prep_zero
        .worker_skill_catalog
        .as_ref()
        .expect("mixed catalog a");
    let zero_active = prep_zero.skill_mcp.as_ref().expect("zero active");
    let zero_dir = zero_active
        .manifest_path
        .parent()
        .expect("zero dir")
        .to_path_buf();
    assert_eq!(count_files_recursive(&zero_dir.join("skills")), 0);
    let (mut z_child, mut z_stdin, mut z_reader) = spawn_mcp_stdio(zero_active, &zero_dir);
    let (_, z_list) = mcp_rpc_line(
        &mut z_stdin,
        &mut z_reader,
        &json!({"jsonrpc":"2.0","id":1,"method":"skills/list","params":{}}),
    );
    assert!(z_list.get("error").is_none());
    assert_eq!(count_files_recursive(&zero_dir.join("skills")), 0);
    drop(z_stdin);
    assert!(z_child.wait().expect("wait zero").success());

    let one_active = maybe_prepare_product_catalog_skill_mcp_with_af_bin_and_project_db(
        &data_dir,
        &v3_af,
        SupportedProvider::Claude,
        snap_a,
        MAX_AUTO_SKILLS_PROMPT_BYTES as u64,
        &[],
        Arc::clone(&db),
    )
    .expect("one active");
    let one_dir = one_active
        .manifest_path
        .parent()
        .expect("one dir")
        .to_path_buf();
    let (mut o_child, mut o_stdin, mut o_reader) = spawn_mcp_stdio(&one_active, &one_dir);
    let (_, o_body) = mcp_rpc_line(
        &mut o_stdin,
        &mut o_reader,
        &json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"skills_get","arguments":{"id":"a0-customer-form"}}}),
    );
    assert_eq!(
        o_body["result"]["content"][0]["text"].as_str(),
        Some(form_body)
    );
    assert_eq!(count_files_recursive(&one_dir.join("skills")), 1);
    drop(o_stdin);
    assert!(o_child.wait().expect("wait one").success());
    drop(one_active);

    let two_active = maybe_prepare_product_catalog_skill_mcp_with_af_bin_and_project_db(
        &data_dir,
        &v3_af,
        SupportedProvider::Claude,
        snap_a,
        (MAX_AUTO_SKILLS_PROMPT_BYTES * 4) as u64,
        &[],
        Arc::clone(&db),
    )
    .expect("two active");
    let two_dir = two_active
        .manifest_path
        .parent()
        .expect("two dir")
        .to_path_buf();
    let (mut t_child, mut t_stdin, mut t_reader) = spawn_mcp_stdio(&two_active, &two_dir);
    for (id, skill_id, expected_source, expected_snippet) in [
        (
            1u64,
            "a0-customer-form",
            PROJECT_APPROVED_CATALOG_SOURCE,
            "CUSTOMER_FORM_SECRET_4775",
        ),
        (2, "write-for-work", EMBEDDED_REVIEWED_CATALOG_SOURCE, ""),
        (
            3,
            "a1-customer-repro",
            PROJECT_APPROVED_CATALOG_SOURCE,
            "CUSTOMER_REPRO_SECRET_4775",
        ),
        (4, "diagnosing-bugs", EMBEDDED_REVIEWED_CATALOG_SOURCE, ""),
    ] {
        let (_, resp) = mcp_rpc_line(
            &mut t_stdin,
            &mut t_reader,
            &json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":"skills_get","arguments":{"id":skill_id}}}),
        );
        assert!(resp.get("error").is_none(), "{skill_id}: {resp}");
        assert_eq!(
            resp["result"]["structuredContent"]["source"],
            json!(expected_source)
        );
        if !expected_snippet.is_empty() {
            assert!(
                resp["result"]["content"][0]["text"]
                    .as_str()
                    .expect("text")
                    .contains(expected_snippet)
            );
        }
    }
    assert_eq!(count_files_recursive(&two_dir.join("skills")), 4);
    drop(t_stdin);
    assert!(t_child.wait().expect("wait two").success());

    let two_scope = two_active.product_catalog_scope_key().expect("two scope");
    assert_eq!(
        two_active.list_product_catalog_page("project:wrong|session:x|turn:y", 20, None),
        Err(ProductSkillCatalogError::ScopeMismatch)
    );
    assert_eq!(
        two_active.read_product_catalog_file(
            "project:wrong|session:x|turn:y",
            PROJECT_APPROVED_CATALOG_SOURCE,
            "a0-customer-form",
            "SKILL.md",
        ),
        Err(ProductSkillCatalogError::ScopeMismatch)
    );

    let ref_path = form_dir.join("references/template.md");
    fs::write(&ref_path, "TAMPERED_REF_4775\n").expect("tamper ref");
    assert_eq!(
        two_active.read_product_catalog_file(
            two_scope,
            PROJECT_APPROVED_CATALOG_SOURCE,
            "a0-customer-form",
            "references/template.md",
        ),
        Err(ProductSkillCatalogError::IntegrityMismatch)
    );

    #[cfg(unix)]
    {
        fs::remove_file(&ref_path).expect("remove ref");
        std::os::unix::fs::symlink(&outside_secret, &ref_path).expect("symlink ref");
        assert_eq!(
            two_active.read_product_catalog_file(
                two_scope,
                PROJECT_APPROVED_CATALOG_SOURCE,
                "a0-customer-form",
                "references/template.md",
            ),
            Err(ProductSkillCatalogError::ExcludedSecurity)
        );
        fs::remove_file(&ref_path).expect("remove symlink ref");
    }

    let oversized = vec![b'x'; MAX_TEXT_FILE_BYTES as usize + 1];
    fs::write(&ref_path, &oversized).expect("write oversized ref");
    assert_eq!(
        two_active.read_product_catalog_file(
            two_scope,
            PROJECT_APPROVED_CATALOG_SOURCE,
            "a0-customer-form",
            "references/template.md",
        ),
        Err(ProductSkillCatalogError::ExcludedCapacity)
    );
    fs::write(&ref_path, form_ref).expect("restore ref");

    #[cfg(unix)]
    {
        let socket_active = maybe_prepare_product_catalog_skill_mcp_with_af_bin_and_project_db(
            &data_dir,
            &v3_af,
            SupportedProvider::Claude,
            snap_a,
            (MAX_AUTO_SKILLS_PROMPT_BYTES * 4) as u64,
            &[],
            Arc::clone(&db),
        )
        .expect("socket active");
        let manifest_raw = fs::read(&socket_active.manifest_path).expect("read socket manifest");
        let socket_grant = sha256_lower_hex(&manifest_raw);
        let manifest_json: Value =
            serde_json::from_slice(&manifest_raw).expect("parse socket manifest");
        let socket_host_key = manifest_json["host_key"].as_str().expect("socket host_key");

        assert_eq!(
            raw_skill_host_rpc(
                socket_host_key,
                &json!({"grant": socket_grant, "op": "read", "name": "a0-customer-form", "rel": "SKILL.md"}),
            )
            .expect("body read"),
            b"ok\n"
        );
        assert_eq!(
            raw_skill_host_rpc(
                socket_host_key,
                &json!({"grant": socket_grant, "op": "delivered", "name": "a0-customer-form", "rel": "SKILL.md"}),
            )
            .expect("body delivered"),
            b"ok\n"
        );

        fs::remove_file(&ref_path).expect("remove ref for socket read security");
        std::os::unix::fs::symlink(&outside_secret, &ref_path).expect("symlink ref for read");
        assert_eq!(
            raw_skill_host_rpc(
                socket_host_key,
                &json!({"grant": socket_grant, "op": "read", "name": "a0-customer-form", "rel": "references/template.md"}),
            )
            .expect("ref read security"),
            b"no\n"
        );
        fs::remove_file(&ref_path).expect("remove symlink ref after read");

        fs::write(&ref_path, &oversized).expect("oversized ref for read");
        assert_eq!(
            raw_skill_host_rpc(
                socket_host_key,
                &json!({"grant": socket_grant, "op": "read", "name": "a0-customer-form", "rel": "references/template.md"}),
            )
            .expect("ref read capacity"),
            b"no\n"
        );

        fs::write(&ref_path, form_ref).expect("restore ref before delivered security");
        assert_eq!(
            raw_skill_host_rpc(
                socket_host_key,
                &json!({"grant": socket_grant, "op": "read", "name": "a0-customer-form", "rel": "references/template.md"}),
            )
            .expect("ref read ok before security tamper"),
            b"ok\n"
        );
        fs::remove_file(&ref_path).expect("remove ref before delivered symlink");
        std::os::unix::fs::symlink(&outside_secret, &ref_path).expect("symlink ref for delivered");
        assert_eq!(
            raw_skill_host_rpc(
                socket_host_key,
                &json!({"grant": socket_grant, "op": "delivered", "name": "a0-customer-form", "rel": "references/template.md"}),
            )
            .expect("ref delivered security"),
            b"no\n"
        );
        fs::remove_file(&ref_path).expect("remove symlink ref after delivered");

        fs::write(&ref_path, form_ref).expect("restore ref before delivered capacity");
        assert_eq!(
            raw_skill_host_rpc(
                socket_host_key,
                &json!({"grant": socket_grant, "op": "read", "name": "a0-customer-form", "rel": "references/template.md"}),
            )
            .expect("ref read ok before capacity tamper"),
            b"ok\n"
        );
        fs::write(&ref_path, &oversized).expect("oversized ref for delivered");
        assert_eq!(
            raw_skill_host_rpc(
                socket_host_key,
                &json!({"grant": socket_grant, "op": "delivered", "name": "a0-customer-form", "rel": "references/template.md"}),
            )
            .expect("ref delivered capacity"),
            b"no\n"
        );
        fs::write(&ref_path, form_ref).expect("restore ref after delivered checks");

        let events = socket_active.product_catalog_events();
        for (op, reason) in [
            (ProductSkillCatalogOpKind::Read, "excluded_security"),
            (ProductSkillCatalogOpKind::Read, "excluded_capacity"),
            (ProductSkillCatalogOpKind::Delivered, "excluded_security"),
            (ProductSkillCatalogOpKind::Delivered, "excluded_capacity"),
        ] {
            assert!(
                events.iter().any(|e| {
                    e.op == op
                        && e.outcome == ProductSkillCatalogOutcome::Denied
                        && e.skill_id.as_deref() == Some("a0-customer-form")
                        && e.file_kind == Some(ProductSkillCatalogFileKind::Reference)
                        && e.reason == Some(reason)
                }),
                "missing event op={op:?} reason={reason}"
            );
        }
        let obs = socket_active
            .take_product_catalog_observation()
            .expect("socket observation");
        assert_eq!(obs.pending_read_count, 0);
        assert!(!obs.unobservable);
        assert!(obs.events.iter().any(|e| {
            e.op == "delivered" && e.outcome == "denied" && e.reason == Some("excluded_security")
        }));
        assert!(obs.events.iter().any(|e| {
            e.op == "delivered" && e.outcome == "denied" && e.reason == Some("excluded_capacity")
        }));
        drop(socket_active);
    }

    let over_cap_dir = tmp.root.join("over-cap-data");
    fs::create_dir_all(&over_cap_dir).expect("over cap dir");
    let over_cap_db = Arc::new(
        DeskDb::open(
            &over_cap_dir.join("agentflow.db"),
            Some(&af_desk_db::test_support::migrations_dir()),
        )
        .expect("open over cap db"),
    );
    let (over_cap_proj, _) = over_cap_db
        .create_project(&json!({ "name": "OverCap", "path": ws_a.display().to_string() }))
        .expect("over cap project");
    let (over_cap_sess, _) = over_cap_db
        .create_session(
            &json!({
                "projectId": over_cap_proj.id,
                "role": "worker",
                "title": "over-cap-4775",
                "provider": "claude",
                "cwd": ws_a.display().to_string(),
                "permissionMode": "supervised",
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("over cap session");
    let over_cap_approvals: Vec<Value> = (0..25)
        .map(|i| {
            json!({
                "slug": format!("cap-skill-{i:02}"),
                "source": ".agent-flow/skills",
                "sha256": format!("sha256:{}", "a".repeat(64)),
                "scope": "b".repeat(64)
            })
        })
        .collect();
    fs::write(
        over_cap_dir.join("settings.json"),
        serde_json::to_vec(&json!({
            "projects": {
                (&over_cap_proj.id): {
                    "approvedSkills": over_cap_approvals,
                    "approvedSkillsVersion": 1
                }
            }
        }))
        .expect("encode over cap settings"),
    )
    .expect("write over cap settings");
    let over_cap_prep = prepare_session_turn_context_with_skill_mcp_options(
        &over_cap_db,
        &over_cap_dir,
        &over_cap_sess,
        &ws_a.display().to_string(),
        "작업을 도와줘",
        opts.clone(),
    )
    .await;
    assert!(
        over_cap_prep
            .effective_prompt
            .contains("reason=project_skills_excluded_capacity"),
        "prompt={}",
        over_cap_prep.effective_prompt
    );
    assert!(
        over_cap_prep
            .effective_prompt
            .contains("approved project skills were excluded by size or count limits")
    );
    assert!(
        !over_cap_prep
            .effective_prompt
            .contains("CUSTOMER_FORM_SECRET_4775")
    );

    let proj_snap = snap_a.project_catalog.as_ref().expect("project catalog");
    let form_pin = proj_snap
        .pins
        .iter()
        .find(|p| p.approval.slug == "a0-customer-form")
        .expect("form pin");
    persist_project_skill_exposures(
        &data_dir,
        &worker_sess.id,
        "tok-4775",
        &[ProjectSkillExposureSnapshot {
            project_id: pid_a.clone(),
            approval_version: proj_snap.binding.approval_version,
            scope: proj_snap.binding.scope.clone(),
            root_dev: proj_snap.binding.root_dev,
            root_ino: proj_snap.binding.root_ino,
            pin_version: form_pin.version.clone(),
            tree_sha256: form_pin.tree_sha256.clone(),
        }],
    )
    .expect("persist exposure");
    assert!(!resume_token_needs_project_skill_reseed(
        &db,
        &data_dir,
        &worker_sess.id,
        Some(&pid_a),
        "tok-4775",
    ));

    let (st, revoke_resp) = http_json_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "projects": {
                (&pid_a): {
                    "approvedSkills": [],
                    "approvedSkillsVersion": 1
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{revoke_resp}");
    assert!(resume_token_needs_project_skill_reseed(
        &db,
        &data_dir,
        &worker_sess.id,
        Some(&pid_a),
        "tok-4775",
    ));
    assert_eq!(
        two_active.read_product_catalog_file(
            two_scope,
            PROJECT_APPROVED_CATALOG_SOURCE,
            "a0-customer-form",
            "SKILL.md",
        ),
        Err(ProductSkillCatalogError::Revoked)
    );

    drop(two_active);
    drop(prep_zero);
    srv.shutdown().await;
}
