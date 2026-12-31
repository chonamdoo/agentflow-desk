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
    ProductSkillCatalogError, SKILL_MCP_CATALOG_DEFAULT_PAGE_SIZE, SKILL_MCP_DESCRIPTION_MAX_BYTES,
    SKILL_MCP_INDEX_RULE, SKILL_MCP_PIN_MANIFEST_SCHEMA, SKILL_MCP_PIN_MANIFEST_SCHEMA_V2,
    SKILL_MCP_SERVER_NAME, SKILL_MCP_TOOLS, is_skill_mcp_class_b_off_values,
    maybe_prepare_bot_skill_mcp_with_af_bin, maybe_prepare_product_catalog_skill_mcp_with_af_bin,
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

    let (db, mut session) = open_test_db_with_session(&data_dir, &ws, "claude");
    session.start_meta = Some(json!({"pinnedSkills": [MANDATORY_CODING_PRINCIPLES_SKILL_ID]}));
    let perm = ResolvedPermission::from_parts(
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::Supervised,
        false,
    );
    let prompt = "Implement a Rust parser module with codebase-design and security-audit review";
    let prepared = prepare_session_turn_context_with_skill_mcp_options(
        &db,
        &data_dir,
        &session,
        &ws.display().to_string(),
        prompt,
        SkillMcpSessionOptions {
            permission: perm,
            af_bin_override: Some(fake_af.clone()),
            afdesk_b_off: false,
            af_b_off: false,
        },
    )
    .await;

    let active = prepared
        .skill_mcp
        .as_ref()
        .expect("skill_mcp session must attach when fake af supports --pin-manifest");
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
    let bytes = design["bytes"].as_u64().expect("codebase-design bytes");
    let receipt = prepared
        .loaded_receipt
        .iter()
        .find(|entry| entry.slug == "codebase-design")
        .expect("codebase-design receipt");
    let release = find_reviewed_release("codebase-design", &receipt.version)
        .expect("reviewed")
        .expect("codebase-design release");
    assert_eq!(receipt.sha256, release.release.tree.sha256);
    assert_ne!(receipt.sha256, sha);
    assert!(prepared.effective_prompt.contains(&receipt.pinned_ref));
    assert!(prepared.effective_prompt.contains(&format!(
        "<<<skill-mcp codebase-design {} {bytes}>>>",
        &sha[..12]
    )));
    assert_skill_rpc(active, "codebase-design", sha);

    assert!(prepared.effective_prompt.contains(SKILL_MCP_INDEX_RULE));
    assert!(prepared.effective_prompt.contains(&format!(
        "### Skill: {MANDATORY_CODING_PRINCIPLES_SKILL_ID}@"
    )));
    let non_mandatory = manifest_skills
        .iter()
        .find(|s| s["mandatory"] == json!(false))
        .expect("at least one non-mandatory skill");
    let non_mandatory_name = non_mandatory["name"].as_str().expect("name");
    assert!(
        prepared
            .effective_prompt
            .contains(&format!("<<<skill-mcp {non_mandatory_name} "))
    );
    assert!(
        !prepared
            .effective_prompt
            .contains(&format!("### Skill: {non_mandatory_name}@"))
    );

    assert_skill_rpc(
        active,
        non_mandatory_name,
        non_mandatory["sha256"].as_str().expect("expected sha"),
    );

    drop(prepared);
    assert!(
        !manifest_dir.exists(),
        "dropping ActiveSkillMcpSession must remove temporary pin manifest dir"
    );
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
    let old_af = create_old_af_bin(&tmp.root);
    assert!(!probe_af_supports_skill_mcp(&old_af));

    let (db, session) = open_test_db_with_session(&data_dir, &ws, "claude");
    let prompt = "Implement a Rust state machine with codebase-design and security-audit checks";
    let supervised = ResolvedPermission::from_parts(
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::Supervised,
        false,
    );

    let baseline_staged = prepare_session_turn_context_with_skill_mcp_options(
        &db,
        &data_dir,
        &session,
        &ws.display().to_string(),
        prompt,
        SkillMcpSessionOptions {
            permission: supervised,
            af_bin_override: Some(old_af.clone()),
            afdesk_b_off: false,
            af_b_off: false,
        },
    )
    .await;
    assert!(baseline_staged.skill_mcp.is_none());
    assert!(baseline_staged.staged_skills_dir.is_some());
    assert!(!baseline_staged.effective_prompt.contains("<<<skill-mcp "));
    assert!(
        baseline_staged
            .effective_prompt
            .contains(AUTO_SKILLS_SECTION_HEADER)
    );
    assert!(
        !baseline_staged
            .effective_prompt
            .contains("coding-and-review-principles@sha256:")
    );
    assert!(
        baseline_staged
            .effective_prompt
            .contains("codebase-design@sha256:")
    );

    let no_tools_perm =
        ResolvedPermission::from_parts(ToolProfile::NoTools, TurnPermissionPolicy::ReadOnly, false);
    let baseline_inline = prepare_session_turn_context_with_skill_mcp_options(
        &db,
        &data_dir,
        &session,
        &ws.display().to_string(),
        prompt,
        SkillMcpSessionOptions {
            permission: no_tools_perm,
            af_bin_override: Some(fake_af.clone()),
            afdesk_b_off: false,
            af_b_off: false,
        },
    )
    .await;
    assert!(baseline_inline.skill_mcp.is_none());
    assert!(baseline_inline.staged_skills_dir.is_none());
    assert!(baseline_inline.effective_prompt.contains("### Skill:"));

    let staged_cases: [(&str, ResolvedPermission, Option<PathBuf>, bool); 3] = [
        ("AF_B_OFF=1", supervised, Some(fake_af.clone()), true),
        ("old_af_without_skill_mcp", supervised, Some(old_af), false),
        (
            "missing_af",
            supervised,
            Some(tmp.root.join("nonexistent-af")),
            false,
        ),
    ];

    for (label, perm, af_bin, af_b_off) in staged_cases {
        let got = prepare_session_turn_context_with_skill_mcp_options(
            &db,
            &data_dir,
            &session,
            &ws.display().to_string(),
            prompt,
            SkillMcpSessionOptions {
                permission: perm,
                af_bin_override: af_bin,
                afdesk_b_off: false,
                af_b_off,
            },
        )
        .await;
        assert!(got.skill_mcp.is_none(), "{label} must not attach skill_mcp");
        assert_eq!(
            got.effective_prompt, baseline_staged.effective_prompt,
            "{label} must fall back to byte-identical staged-index injection"
        );
        assert_eq!(
            got.instructions, baseline_staged.instructions,
            "{label} instructions must remain byte-identical"
        );
    }

    let unattended = prepare_session_turn_context_with_skill_mcp_options(
        &db,
        &data_dir,
        &session,
        &ws.display().to_string(),
        prompt,
        SkillMcpSessionOptions {
            permission: ResolvedPermission::from_parts(
                ToolProfile::WriteWorker,
                TurnPermissionPolicy::UnattendedReject,
                true,
            ),
            af_bin_override: Some(fake_af.clone()),
            afdesk_b_off: false,
            af_b_off: false,
        },
    )
    .await;
    assert!(unattended.skill_mcp.is_none());
    assert!(unattended.staged_skills_dir.is_none());
    assert_eq!(
        unattended.effective_prompt, baseline_inline.effective_prompt,
        "UnattendedReject must fall back to byte-identical inline injection like NoTools"
    );
    assert_eq!(unattended.instructions, baseline_inline.instructions);

    let afdesk_off = prepare_session_turn_context_with_skill_mcp_options(
        &db,
        &data_dir,
        &session,
        &ws.display().to_string(),
        prompt,
        SkillMcpSessionOptions {
            permission: supervised,
            af_bin_override: Some(fake_af),
            afdesk_b_off: true,
            af_b_off: false,
        },
    )
    .await;
    assert!(
        afdesk_off.skill_mcp.is_none(),
        "AFDESK_B_OFF=1 must not attach skill_mcp"
    );
    assert!(
        !afdesk_off
            .effective_prompt
            .contains(AUTO_SKILLS_SECTION_HEADER)
            && !afdesk_off
                .effective_prompt
                .contains(AUTO_SKILLS_REMINDER_HEADER)
            && !afdesk_off.effective_prompt.contains("<<<skill-mcp "),
        "AFDESK_B_OFF=1 must also bypass Class B pre-turn auto-skills dump per #352 F2"
    );
    assert!(afdesk_off.loaded_receipt.is_empty());
    assert!(!afdesk_off.persist_loaded_receipt);
    assert_eq!(
        afdesk_off.instructions, baseline_staged.instructions,
        "AFDESK_B_OFF=1 must preserve Class A instructions byte-identically"
    );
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
            let TurnTransport::OneShotCli { spawn, .. } = transport else {
                panic!("expected CLI")
            };
            assert!(spawn.args.windows(2).any(|w| w == ["--deny", "MCPTool"]));
            assert!(
                !spawn
                    .args
                    .iter()
                    .any(|a| a == "--mcp-config" || a.contains("mcp_servers.af_skills"))
            );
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
    let fake_af = PathBuf::from(env!("CARGO_BIN_EXE_fake_af_skill_mcp"));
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
                        af_bin_override: Some(fake_af.clone()),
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
        let pct = (saved_bytes as f64 / total_bytes_full as f64) * 100.0;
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
            total_bytes_staged <= total_bytes_mcp && total_bytes_mcp < total_bytes_full,
            "provider={provider} 20-turn staged ({total_bytes_staged}) <= MCP compact ({total_bytes_mcp}) < inline full ({total_bytes_full})"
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
    let pin_af = PathBuf::from(env!("CARGO_BIN_EXE_fake_af_skill_mcp"));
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
    assert!(ref_prompt.contains(AUTO_SKILLS_SECTION_HEADER));
    assert!(!ref_prompt.contains("coding-and-review-principles@sha256:"));
    assert!(ref_prompt.contains("codebase-design@sha256:"));
    assert!(!ref_prompt.contains("<<<skill-mcp "));
    assert!(ref_inst.contains("CLASS_A_SHARED_SENTINEL_V1"));
    assert!(*ref_receipt, "old_af reference must persist skill receipts");

    let (pin_cap, pin_receipt) = &captures["pin_af_default"];
    let pin_prompt = pin_cap["prompt"].as_str().expect("pin prompt");
    assert!(
        pin_cap["mcpServers"].get(SKILL_MCP_SERVER_NAME).is_some(),
        "pin-aware af must attach af_skills MCP server"
    );
    assert!(pin_prompt.contains("<<<skill-mcp codebase-design "));
    assert!(!pin_prompt.contains("coding-and-review-principles@sha256:"));
    assert!(*pin_receipt);

    let (af_off_cap, af_off_receipt) = &captures["pin_af_af_b_off"];
    assert!(
        af_off_cap["mcpServers"]
            .get(SKILL_MCP_SERVER_NAME)
            .is_none(),
        "AF_B_OFF=1 must omit af_skills MCP server"
    );
    assert_eq!(
        af_off_cap["prompt"]
            .as_str()
            .expect("af_b_off prompt")
            .replace("/pin_af_af_b_off/", "/old_af_ref/"),
        ref_prompt,
        "AF_B_OFF=1 must match old_af staged-index reference byte for byte"
    );
    assert_eq!(
        af_off_cap["instructions"]
            .as_str()
            .expect("af_b_off instructions"),
        ref_inst,
        "AF_B_OFF=1 instructions must match reference byte for byte"
    );
    assert!(*af_off_receipt);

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
            && !desk_off_prompt.contains("<<<skill-mcp "),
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
        let (db, mut session) = open_test_db_with_session(&data_dir, &ws, provider);
        for (prompt, expected) in [
            ("이거 검증해줘", true),
            ("테스트해봐", true),
            ("테스트 코드 작성해줘", false),
            ("왜 검증해?", false),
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
                    af_bin_override: Some(PathBuf::from(env!("CARGO_BIN_EXE_fake_af_skill_mcp"))),
                    afdesk_b_off: false,
                    af_b_off: false,
                },
            )
            .await;
            assert!(prepared.skill_mcp.is_some(), "{provider}");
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
            assert_eq!(
                delivered.matches(body).count(),
                usize::from(expected),
                "{provider}: {prompt}"
            );
            assert_eq!(
                delivered.matches(reference).count(),
                usize::from(expected),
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
    let v2_af = create_v2_fake_af_bin(&tmp.root);

    assert!(probe_af_supports_skill_mcp_v2(&v2_af));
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
        af_bin_override: Some(v2_af.clone()),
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
        .expect("v2 catalog MCP must attach for coding prompt");
    let active_mail = prep_mail
        .skill_mcp
        .as_ref()
        .expect("v2 catalog MCP must attach for writing prompt");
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
    assert!(catalog_code.total_count > 6);
    assert_eq!(catalog_code.entries.len(), active_code.skill_count);

    let manifest_dir = active_code
        .manifest_path
        .parent()
        .expect("manifest parent")
        .to_path_buf();
    let manifest: Value =
        serde_json::from_slice(&fs::read(&active_code.manifest_path).expect("read manifest v2"))
            .expect("parse manifest v2");
    assert_eq!(manifest["schema"], json!(SKILL_MCP_PIN_MANIFEST_SCHEMA_V2));
    assert_eq!(
        manifest["read_budget_bytes"],
        json!(MAX_AUTO_SKILLS_PROMPT_BYTES as u64)
    );
    let manifest_skills = manifest["skills"].as_array().expect("manifest skills");
    assert_eq!(manifest_skills.len(), catalog_code.total_count);
    for skill in manifest_skills {
        assert!(skill.get("frontmatter").is_none());
        assert!(skill["bytes"].as_u64().is_some());
        assert!(!skill["description"].as_str().expect("desc").is_empty());
    }

    let skills_root = manifest_dir.join("skills");
    assert_eq!(
        count_files_recursive(&skills_root),
        0,
        "prepare must materialize 0 skill bodies or reference files"
    );

    let scope = active_code
        .product_catalog_scope_key()
        .expect("scope key")
        .to_string();
    let mut cursor: Option<String> = None;
    let mut paged_ids = Vec::new();
    let mut pages = 0usize;
    loop {
        let page = active_code
            .list_product_catalog_page(
                &scope,
                SKILL_MCP_CATALOG_DEFAULT_PAGE_SIZE,
                cursor.as_deref(),
            )
            .expect("list page");
        assert_eq!(page.scope_key, scope);
        assert_eq!(page.total_count, catalog_code.total_count);
        for entry in &page.entries {
            paged_ids.push(entry.id.clone());
        }
        pages += 1;
        match page.next_cursor {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    assert!(pages >= 2);
    let expected_ids: Vec<String> = catalog_code.entries.iter().map(|e| e.id.clone()).collect();
    assert_eq!(paged_ids, expected_ids);
    assert_eq!(
        count_files_recursive(&skills_root),
        0,
        "listing and paging must materialize 0 skill bodies or references"
    );

    assert_eq!(
        active_code.list_product_catalog_page(&scope, 0, None),
        Err(ProductSkillCatalogError::InvalidPageSize)
    );
    assert_eq!(
        active_code.list_product_catalog_page("project:other|session:other|turn:turn", 5, None),
        Err(ProductSkillCatalogError::ScopeMismatch)
    );
    assert_eq!(
        active_code.list_product_catalog_page(
            &scope,
            5,
            Some("0:0000000000000000000000000000000000000000000000000000000000000000")
        ),
        Err(ProductSkillCatalogError::ScopeMismatch)
    );
    assert_eq!(
        active_code.list_product_catalog_page(&scope, 5, Some("bad")),
        Err(ProductSkillCatalogError::InvalidCursor)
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

    assert_eq!(
        active_code.read_product_catalog_file(
            &scope,
            "local_project",
            &chosen_entry.id,
            "SKILL.md"
        ),
        Err(ProductSkillCatalogError::DisallowedSource)
    );
    assert_eq!(
        active_code.read_product_catalog_file(
            &scope,
            EMBEDDED_REVIEWED_CATALOG_SOURCE,
            &chosen_entry.id,
            "../SKILL.md"
        ),
        Err(ProductSkillCatalogError::UnknownFile)
    );
    assert_eq!(
        active_code.read_product_catalog_file(
            &scope,
            EMBEDDED_REVIEWED_CATALOG_SOURCE,
            &chosen_entry.id,
            &chosen_ref_rel
        ),
        Err(ProductSkillCatalogError::BodyNotYetRead)
    );
    assert_eq!(count_files_recursive(&skills_root), 0);

    let body_res = active_code
        .read_product_catalog_file(
            &scope,
            EMBEDDED_REVIEWED_CATALOG_SOURCE,
            &chosen_entry.id,
            "SKILL.md",
        )
        .expect("read chosen SKILL.md");
    assert_eq!(body_res.bytes, body_res.text.len() as u64);
    assert_eq!(sha256_lower_hex(body_res.text.as_bytes()), body_res.sha256);
    assert_eq!(
        count_files_recursive(&skills_root),
        1,
        "reading one SKILL.md must materialize only that single file"
    );

    let ref_res = active_code
        .read_product_catalog_file(
            &scope,
            EMBEDDED_REVIEWED_CATALOG_SOURCE,
            &chosen_entry.id,
            &chosen_ref_rel,
        )
        .expect("read chosen companion reference");
    assert_eq!(ref_res.bytes, ref_res.text.len() as u64);
    assert_eq!(sha256_lower_hex(ref_res.text.as_bytes()), ref_res.sha256);
    assert!(ref_res.remaining_budget_bytes < body_res.remaining_budget_bytes);
    assert_eq!(count_files_recursive(&skills_root), 2);

    let mut child = Command::new(&active_code.attachment.command)
        .args(&active_code.attachment.args)
        .current_dir(&manifest_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn v2 af skill mcp");
    let mut stdin = child.stdin.take().expect("stdin");
    let mut reader = BufReader::new(child.stdout.take().expect("stdout"));
    writeln!(
        stdin,
        "{}",
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "skills/list",
            "params": {"_meta": {"io.modelcontextprotocol/protocolVersion": "2026-07-28"}}
        })
    )
    .expect("write skills/list");
    stdin.flush().expect("flush");
    let mut line = String::new();
    reader.read_line(&mut line).expect("read skills/list");
    let list_resp: Value = serde_json::from_str(&line).expect("parse skills/list");
    assert_eq!(list_resp["result"]["ttlMs"], json!(0));
    assert_eq!(
        list_resp["result"]["skills"]
            .as_array()
            .expect("skills")
            .len(),
        catalog_code.total_count
    );
    assert!(!line.contains(&manifest_dir.display().to_string()));
    drop(stdin);
    assert!(child.wait().expect("wait v2 child").success());

    let manifest_backup = fs::read(&active_code.manifest_path).expect("backup manifest");
    active_code.revoke_product_catalog();
    fs::write(&active_code.manifest_path, &manifest_backup).expect("restore manifest bytes");
    assert_eq!(
        active_code.list_product_catalog_page(&scope, 5, None),
        Err(ProductSkillCatalogError::Revoked)
    );
    assert_eq!(
        active_code.read_product_catalog_file(
            &scope,
            EMBEDDED_REVIEWED_CATALOG_SOURCE,
            &chosen_entry.id,
            "SKILL.md"
        ),
        Err(ProductSkillCatalogError::Revoked)
    );

    let zero_budget_active = maybe_prepare_product_catalog_skill_mcp_with_af_bin(
        &data_dir,
        &v2_af,
        SupportedProvider::Claude,
        catalog_mail,
        0,
        &[],
        false,
    )
    .expect("zero budget session attaches metadata-only catalog");
    let zero_scope = zero_budget_active
        .product_catalog_scope_key()
        .expect("zero scope");
    assert!(
        zero_budget_active
            .list_product_catalog_page(zero_scope, 5, None)
            .is_ok()
    );
    assert!(matches!(
        zero_budget_active.read_product_catalog_file(
            zero_scope,
            EMBEDDED_REVIEWED_CATALOG_SOURCE,
            &chosen_entry.id,
            "SKILL.md"
        ),
        Err(ProductSkillCatalogError::BudgetExhausted { .. })
    ));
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
    let v2_af = create_v2_fake_af_bin(&tmp.root);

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
                af_bin_override: Some(v2_af.clone()),
                afdesk_b_off,
                af_b_off,
            },
        )
        .await;
        assert!(
            prepared.skill_mcp.is_none(),
            "{label} must block v2 catalog"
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
            af_bin_override: Some(v2_af.clone()),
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
            af_bin_override: Some(v2_af.clone()),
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
            &v2_af,
            provider,
            &valid_snapshot,
            MAX_AUTO_SKILLS_PROMPT_BYTES as u64,
            &[],
            false,
        );
        assert_eq!(
            attached.is_some(),
            provider.skill_transport() != SkillTransport::Host,
            "provider {provider:?} transport mismatch"
        );
    }

    let mut tampered = valid_snapshot.clone();
    tampered.snapshot_sha256 = "0".repeat(64);
    assert!(
        maybe_prepare_product_catalog_skill_mcp_with_af_bin(
            &data_dir,
            &v2_af,
            SupportedProvider::Claude,
            &tampered,
            MAX_AUTO_SKILLS_PROMPT_BYTES as u64,
            &[],
            false,
        )
        .is_none()
    );
}
