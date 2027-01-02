#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use af_desk_db::DeskDb;
use af_desk_server::agent_instructions::{
    AUTO_SKILLS_REMINDER_HEADER, AUTO_SKILLS_SECTION_HEADER, AgentInstructionsError,
    AutoSkillsPolicy, DEFAULT_AGENTFLOW_INSTRUCTIONS_MD, DEFAULT_RESPONSE_STYLE_PROMPT_MD,
    MAX_AUTO_SKILLS_PROMPT_BYTES, MAX_RESUMED_SKILL_REMINDER_BYTES,
    READONLY_STAGED_SKILLS_DIR_NAME, RESPONSE_STYLE_SECTION_HEADER, RESPONSE_STYLE_SUPERSEDES_LINE,
    discover_skills_readonly, ensure_readonly_staged_skills_dir, persist_session_skill_receipts,
    resolve_workspace_auto_skills_injection, resolve_workspace_auto_skills_injection_for_provider,
    session_skill_receipts_path, skill_receipt_set_fingerprint,
};
use af_desk_server::agy_acp::permission_outcome_for_policy_with_context;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::providers::{
    AccountRuntimeEnv, IsolationScope, ResolvedPermission, SupportedProvider, TurnRequest,
    TurnTransport,
};
use af_desk_server::server::spawn_server;
use af_desk_server::session_runner::{
    CliTurnInvocationInput, ToolProfile, TurnPermissionPolicy, build_cli_turn_invocation,
    infer_session_auto_skills_policy, prepare_session_turn_context,
    prepare_session_turn_context_for_permission, resolve_session_turn_instructions_with_receipts,
};
use af_skill_bundle::auto_resolve::{
    AutoSkillTaskKind, MANDATORY_CODING_PRINCIPLES_SKILL_ID, resolve_auto_skills,
};
use af_skill_bundle::verify::{
    CHECK_KOTLIN_CONCURRENCY, CheckStatus, VerifyOptions, VerifyVerdict, verify_diff_text,
    verify_workspace_diff,
};
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "skills-auto-loader-e2e-token-0123456789";
const ALL_PROVIDERS: [&str; 3] = ["claude", "codex", "agy"];
static SEQ: AtomicU64 = AtomicU64::new(0);

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

struct TempEnv {
    root: PathBuf,
    data_dir: PathBuf,
    workspace: PathBuf,
}

impl TempEnv {
    fn new(label: &str) -> Self {
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "af-desk-auto-skills-{label}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let data_dir = root.join("data");
        let workspace = root.join("workspace");
        fs::create_dir_all(&data_dir).expect("data dir");
        fs::create_dir_all(&workspace).expect("workspace");
        Self {
            root,
            data_dir,
            workspace,
        }
    }

    fn write_workspace(&self, rel: &str, content: &str) {
        let path = self.workspace.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("parent");
        }
        fs::write(path, content).expect("write workspace file");
    }

    fn init_kotlin_android_repo(&self) {
        self.write_workspace(
            "app/build.gradle.kts",
            "plugins { id(\"com.android.application\") }\nandroid { buildFeatures { compose = true } }\ndependencies { implementation(\"androidx.compose.ui:ui\") }\n",
        );
        self.write_workspace("app/src/main/AndroidManifest.xml", "<manifest />");
        self.write_workspace("app/src/main/Main.kt", "fun render(): String = \"ready\"\n");
        self.git(&["init"]);
        self.git(&["add", "."]);
        self.git(&["commit", "-m", "initial"]);
    }

    fn git(&self, args: &[&str]) {
        let out = af_desk_server::git_env::git_std_command()
            .current_dir(&self.workspace)
            .args(args)
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.com")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.com")
            .output()
            .expect("git");
        assert!(
            out.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn open_empty_db(&self) -> Arc<DeskDb> {
        Arc::new(
            DeskDb::open(&self.data_dir.join("agentflow.db"), Some(&migrations_dir()))
                .expect("open empty db"),
        )
    }
}

impl Drop for TempEnv {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn write_executable(path: &Path, body: &str) {
    fs::write(path, body).expect("write script");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod");
}

async fn http_req(
    port: u16,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let bytes = body
        .map(|v| serde_json::to_vec(&v).expect("json"))
        .unwrap_or_default();
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TEST_TOKEN}"))
        .header("content-type", "application/json")
        .body(Full::new(bytes::Bytes::from(bytes)))
        .expect("req");
    let resp = sender.send_request(req).await.expect("send");
    let status = resp.status();
    let raw = resp.into_body().collect().await.expect("body").to_bytes();
    (status, serde_json::from_slice(&raw).unwrap_or(Value::Null))
}

fn provider_received_text(
    provider: &str,
    inv: &af_desk_server::session_runner::CliInvocation,
) -> String {
    if provider == "agy" {
        return inv
            .acp_turn
            .as_ref()
            .expect("agy acp turn plan")
            .prompt
            .clone();
    }
    [inv.args.join("\n"), inv.input.clone().unwrap_or_default()].join("\n")
}

#[tokio::test]
async fn all_three_harnesses_inject_pinned_auto_skills_offline_with_empty_db_and_verify_diff() {
    for provider in ALL_PROVIDERS {
        let env = TempEnv::new(&format!("parity-{provider}"));
        env.init_kotlin_android_repo();
        let db = env.open_empty_db();
        assert!(db.list_bots().expect("bots").is_empty());

        let (proj, _) = db
            .create_project(&json!({
                "name": "KotlinDemo",
                "path": env.workspace.display().to_string(),
            }))
            .expect("create project");
        let (unpinned_session, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "provider": provider,
                    "role": "worker",
                    "cwd": env.workspace.display().to_string(),
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create unpinned session");
        let unpinned = prepare_session_turn_context(
            &db,
            &env.data_dir,
            &unpinned_session,
            &unpinned_session.cwd,
            "Implement coroutine-safe Kotlin screen",
        )
        .await;
        assert!(
            unpinned.loaded_receipt.is_empty(),
            "provider={provider}: unpinned turn must not auto-select optional skills"
        );
        assert!(
            !unpinned
                .effective_prompt
                .contains(AUTO_SKILLS_SECTION_HEADER)
                && !unpinned
                    .instructions
                    .as_deref()
                    .unwrap_or_default()
                    .contains(AUTO_SKILLS_SECTION_HEADER),
            "provider={provider}: unpinned turn must not inject auto-skills section"
        );

        let (session, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "provider": provider,
                    "role": "worker",
                    "cwd": env.workspace.display().to_string(),
                    "startMeta": { "pinnedSkills": ["android-clean-architecture"] },
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create session");

        let prepared = prepare_session_turn_context(
            &db,
            &env.data_dir,
            &session,
            &session.cwd,
            "Implement coroutine-safe Kotlin screen",
        )
        .await;
        let receipts = prepared.loaded_receipt;
        let instructions_text = prepared
            .instructions
            .as_deref()
            .expect("instructions present");
        let skills_carrier = if provider == "claude" {
            assert!(
                !instructions_text.contains(AUTO_SKILLS_SECTION_HEADER),
                "claude static system prompt must not contain auto-skills"
            );
            prepared.effective_prompt.as_str()
        } else {
            instructions_text
        };
        assert!(
            skills_carrier.contains(AUTO_SKILLS_SECTION_HEADER),
            "provider={provider}"
        );
        assert!(
            skills_carrier.contains("android-clean-architecture@sha256:"),
            "provider={provider}"
        );
        assert!(
            skills_carrier.contains("Loaded receipt (host-pinned slug@sha256):"),
            "provider={provider}"
        );
        assert!(!receipts.is_empty(), "provider={provider}");
        assert!(
            receipts.iter().any(
                |r| r.slug == "android-clean-architecture" && r.pinned_ref.contains("@sha256:")
            ),
            "provider={provider} receipts={receipts:?}"
        );

        let inv = build_cli_turn_invocation(&CliTurnInvocationInput {
            provider,
            prompt: &prepared.effective_prompt,
            resume_token: None,
            model: None,
            effort: None,
            agy_env: None,
            role_prompt: Some(instructions_text),
            handoff_context: None,
            tool_profile: ToolProfile::WriteWorker,
            permission_policy: TurnPermissionPolicy::WorkspaceAutoEdit,
        });
        let dispatched = provider_received_text(provider, &inv);
        assert_eq!(
            dispatched.matches(AUTO_SKILLS_SECTION_HEADER).count(),
            1,
            "provider={provider} must carry auto-skills header exactly once in dispatched payload"
        );
        assert!(
            dispatched.contains("android-clean-architecture@sha256:"),
            "provider={provider} missing slug@sha256 pin in dispatched payload"
        );
        if provider == "agy" {
            assert!(
                inv.acp_turn.as_ref().expect("acp").routing.is_none(),
                "ADR-0011: auto-skills must NOT open routing MCP server or response-tag loops"
            );
        }

        let resolution = resolve_auto_skills(&env.workspace, AutoSkillTaskKind::Coding, None, 6)
            .expect("resolve");
        let deceptive_prose = "I followed kotlin-concurrency-and-flow and all tests pass!";
        let violating_diff = "+++ b/app/src/main/Main.kt\n@@ -1,1 +1,1 @@\n+fun render(): String { GlobalScope.launch { }; return \"bad\" }\n";

        let blocked = verify_diff_text(
            deceptive_prose,
            &resolution,
            violating_diff,
            &VerifyOptions {
                loaded_receipt: receipts.clone(),
                require_loaded_receipt: true,
                require_test_evidence: true,
                ..VerifyOptions::default()
            },
        );
        assert_eq!(
            blocked.verdict,
            VerifyVerdict::Blocked,
            "provider={provider}"
        );
        assert_eq!(blocked.exit_code, 1, "provider={provider}");
        assert!(
            blocked
                .compliance_checks
                .iter()
                .any(|c| c.check_id == CHECK_KOTLIN_CONCURRENCY && c.status == CheckStatus::Failed),
            "provider={provider}"
        );

        let mut disable_kotlin_rule = BTreeSet::new();
        disable_kotlin_rule.insert(CHECK_KOTLIN_CONCURRENCY.to_string());
        let disabled = verify_diff_text(
            provider,
            &resolution,
            violating_diff,
            &VerifyOptions {
                disabled_checks: disable_kotlin_rule,
                loaded_receipt: receipts.clone(),
                ..VerifyOptions::default()
            },
        );
        assert!(
            !disabled
                .compliance_checks
                .iter()
                .any(|c| c.check_id == CHECK_KOTLIN_CONCURRENCY && c.status == CheckStatus::Failed),
            "disable-to-fail check for provider={provider}"
        );

        let no_receipt_report = verify_diff_text(
            provider,
            &resolution,
            "+++ b/app/src/main/Main.kt\n@@ -1,1 +1,1 @@\n+fun render(): String = \"clean\"\n+++ b/app/src/test/MainTest.kt\n@@ -1,0 +1,2 @@\n+@Test\n+fun ok() {}\n",
            &VerifyOptions {
                loaded_receipt: Vec::new(),
                ..VerifyOptions::default()
            },
        );
        assert_ne!(
            no_receipt_report.verdict,
            VerifyVerdict::Verified,
            "provider={provider}: zero receipts must never return verified"
        );

        env.write_workspace("app/src/main/Main.kt", "fun render(): String = \"clean\"\n");
        env.write_workspace("app/src/test/MainTest.kt", "@Test\nfun ok() {}\n");
        env.git(&["add", "app/src/test/MainTest.kt"]);

        let verified = verify_workspace_diff(
            &env.workspace,
            AutoSkillTaskKind::Coding,
            None,
            None,
            &VerifyOptions {
                loaded_receipt: receipts,
                require_loaded_receipt: true,
                require_test_evidence: true,
                ..VerifyOptions::default()
            },
        )
        .expect("verify clean");
        assert_eq!(
            verified.verdict,
            VerifyVerdict::AdvisoryOnly,
            "provider={provider}"
        );
        assert_eq!(verified.exit_code, 0, "provider={provider}");
        assert!(!verified.advisory_only.is_empty(), "provider={provider}");
        assert!(db.list_bots().expect("bots untouched").is_empty());
    }
}

#[tokio::test]
async fn desk_merges_owner_pins_without_duplicates_switches_to_code_review_and_respects_opt_out() {
    let env = TempEnv::new("pins-review-optout");
    env.init_kotlin_android_repo();
    let db = env.open_empty_db();
    let (proj, _) = db
        .create_project(&json!({
            "name": "KotlinDemo",
            "path": env.workspace.display().to_string(),
        }))
        .expect("project");

    let (pinned_sess, _) = db
        .create_session(&json!({
            "projectId": proj.id,
            "provider": "claude",
            "role": "worker",
            "cwd": env.workspace.display().to_string(),
            "startMeta": {
                "pinnedSkills": ["android-clean-architecture", "security-audit", "android-clean-architecture"],
                "maxAutoSkills": 5
            }
        }), af_desk_db::UsageInitiatorKind::Unknown)
        .expect("pinned session");

    let pinned_prepared = prepare_session_turn_context(
        &db,
        &env.data_dir,
        &pinned_sess,
        &pinned_sess.cwd,
        "Add login flow",
    )
    .await;
    let pinned_receipts = pinned_prepared.loaded_receipt;
    assert!(
        !pinned_prepared
            .instructions
            .as_deref()
            .unwrap_or_default()
            .contains(AUTO_SKILLS_SECTION_HEADER)
    );
    let prompt_text = pinned_prepared
        .effective_prompt
        .split("\n\n[User Message]\n")
        .next()
        .expect("prompt prefix");
    let section_start = prompt_text
        .find(AUTO_SKILLS_SECTION_HEADER)
        .expect("auto skills section");
    assert!(prompt_text[section_start..].len() <= MAX_AUTO_SKILLS_PROMPT_BYTES);

    let slugs: Vec<&str> = pinned_receipts.iter().map(|r| r.slug.as_str()).collect();
    let unique: BTreeSet<&str> = slugs.iter().copied().collect();
    assert_eq!(slugs.len(), unique.len(), "no duplicate skills: {slugs:?}");
    assert!(!slugs.contains(&MANDATORY_CODING_PRINCIPLES_SKILL_ID));
    assert_eq!(
        slugs,
        vec!["android-clean-architecture", "security-audit"],
        "explicit owner pins must stay ordered and deduplicated without auto-added skills"
    );
    assert!(
        pinned_receipts.iter().all(|r| r.source == "owner_pin"),
        "expected only owner_pin receipts: {pinned_receipts:?}"
    );

    let (review_sess, _) = db
        .create_session(
            &json!({
                "projectId": proj.id,
                "provider": "codex",
                "role": "worker",
                "purpose": "code review",
                "cwd": env.workspace.display().to_string(),
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("review session");
    let review_policy =
        infer_session_auto_skills_policy(&review_sess, &json!({}), Some("Review this PR diff"));
    assert_eq!(review_policy.task_kind, AutoSkillTaskKind::CodeReview);
    assert_eq!(review_policy.query_hint, None);
    assert_eq!(review_policy.max_skills, usize::MAX);
    let (review_inst, review_receipts) = resolve_session_turn_instructions_with_receipts(
        &db,
        &env.data_dir,
        &review_sess,
        &review_sess.cwd,
        Some("Review this PR diff"),
    )
    .await;
    assert!(
        review_receipts.is_empty(),
        "unpinned review session must not auto-select optional skills: {review_receipts:?}"
    );
    assert!(
        !review_inst
            .as_deref()
            .unwrap_or_default()
            .contains(AUTO_SKILLS_SECTION_HEADER)
    );

    let (pinned_review_sess, _) = db
        .create_session(
            &json!({
                "projectId": proj.id,
                "provider": "codex",
                "role": "worker",
                "purpose": "code review",
                "cwd": env.workspace.display().to_string(),
                "startMeta": { "pinnedSkills": ["code-review"] },
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("pinned review session");
    let (pinned_review_inst, pinned_review_receipts) =
        resolve_session_turn_instructions_with_receipts(
            &db,
            &env.data_dir,
            &pinned_review_sess,
            &pinned_review_sess.cwd,
            Some("Review this PR diff"),
        )
        .await;
    assert!(
        pinned_review_inst
            .as_deref()
            .expect("pinned review")
            .contains("Task kind: code_review")
    );
    assert_eq!(pinned_review_receipts.len(), 1);
    assert_eq!(pinned_review_receipts[0].slug, "code-review");
    assert_eq!(pinned_review_receipts[0].source, "owner_pin");

    let (opt_out_coding_sess, _) = db
        .create_session(
            &json!({
                "projectId": proj.id,
                "provider": "agy",
                "role": "worker",
                "cwd": env.workspace.display().to_string(),
                "startMeta": { "autoSkills": false }
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("opt-out coding session");
    let (opt_out_coding_inst, opt_out_coding_receipts) =
        resolve_session_turn_instructions_with_receipts(
            &db,
            &env.data_dir,
            &opt_out_coding_sess,
            &opt_out_coding_sess.cwd,
            Some("Quick edit"),
        )
        .await;
    assert!(opt_out_coding_receipts.is_empty());
    assert!(
        !opt_out_coding_inst
            .as_deref()
            .unwrap_or_default()
            .contains(AUTO_SKILLS_SECTION_HEADER)
    );

    let (opt_out_general_sess, _) = db
        .create_session(
            &json!({
                "projectId": proj.id,
                "provider": "agy",
                "role": "worker",
                "cwd": env.workspace.display().to_string(),
                "startMeta": { "autoSkills": false, "taskKind": "general" }
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("opt-out general session");
    let (opt_out_general_inst, opt_out_general_receipts) =
        resolve_session_turn_instructions_with_receipts(
            &db,
            &env.data_dir,
            &opt_out_general_sess,
            &opt_out_general_sess.cwd,
            Some("Quick note"),
        )
        .await;
    assert!(opt_out_general_receipts.is_empty());
    assert!(
        !opt_out_general_inst
            .as_deref()
            .unwrap_or_default()
            .contains(AUTO_SKILLS_SECTION_HEADER)
    );
}

#[tokio::test]
async fn live_mock_turn_e2e_delivers_auto_skills_to_claude_codex_and_agy_with_empty_db() {
    for provider in ALL_PROVIDERS {
        let env = TempEnv::new(&format!("mock-turn-{provider}"));
        env.init_kotlin_android_repo();
        let lock_dir = env.root.join("lock");
        let capture_file = env.root.join("captured.txt");
        fs::create_dir_all(&lock_dir).expect("lock dir");
        let fake_cli = env.root.join(format!("fake-{provider}"));

        let script = match provider {
            "claude" => format!(
                "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\nprintf '%s\\n' \"$@\" > \"{cap}\"\ncase \" $* \" in *\" --input-format stream-json \"*) IFS= read -r afline && printf '%s\\n' \"$afline\" >> \"{cap}\" ;; esac\n\
                 echo '{{\"type\":\"result\",\"subtype\":\"success\",\"session_id\":\"cl-1\",\"result\":\"done\"}}'\n",
                cap = capture_file.display()
            ),
            "codex" => format!(
                "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\nprintf '%s\\n' \"$@\" > \"{cap}\"\n\
                 echo '{{\"type\":\"thread.started\",\"thread_id\":\"cx-1\"}}'\n\
                 echo '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"m1\",\"type\":\"agent_message\",\"text\":\"done\"}}}}'\n",
                cap = capture_file.display()
            ),
            "agy" => format!(
                "#!/bin/sh\n\
                 while IFS= read -r line; do\n\
                   printf '%s\\n' \"$line\" >> \"{cap}\"\n\
                   id=$(printf '%s' \"$line\" | sed -n 's/.*\"id\":\\([0-9]*\\).*/\\1/p')\n\
                   case \"$line\" in\n\
                     *'\"method\":\"initialize\"'*)\n\
                       echo '{{\"jsonrpc\":\"2.0\",\"id\":'\"$id\"',\"result\":{{\"protocolVersion\":1,\"agentCapabilities\":{{\"mcpCapabilities\":{{\"http\":true}}}}}}}}'\n\
                       ;;\n\
                     *'\"method\":\"session/new\"'*)\n\
                       echo '{{\"jsonrpc\":\"2.0\",\"id\":'\"$id\"',\"result\":{{\"sessionId\":\"agy-s1\"}}}}'\n\
                       ;;\n\
                     *'\"method\":\"session/prompt\"'*)\n\
                       echo '{{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{{\"sessionId\":\"agy-s1\",\"update\":{{\"sessionUpdate\":\"agent_message_chunk\",\"content\":{{\"type\":\"text\",\"text\":\"done\"}}}}}}}}'\n\
                       echo '{{\"jsonrpc\":\"2.0\",\"id\":'\"$id\"',\"result\":{{\"stopReason\":\"end_turn\"}}}}'\n\
                       exit 0\n\
                       ;;\n\
                   esac\n\
                 done\n",
                cap = capture_file.display()
            ),
            _ => unreachable!(),
        };
        write_executable(&fake_cli, &script);

        let cfg = Config {
            port: 0,
            host: "127.0.0.1".to_string(),
            token: TEST_TOKEN.to_string(),
            allowed_origins: Vec::new(),
            legacy_upstream: None,
            shadow_log: None,
            lock_home: lock_dir,
            data_dir: Some(env.data_dir.clone()),
            web_dir: None,
            migrations_dir: Some(migrations_dir()),
            version: "0.2.0-test".to_string(),
            instance_id: format!("auto-skills-e2e-{provider}"),
            attach_port: None,
            headless_host: true,
            enable_ssh_attach: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        };
        let srv = spawn_server(cfg, None).await.expect("spawn server");
        srv.set_test_provider_bin(Some(fake_cli));
        let port = srv.port();

        let (st, proj) = http_req(
            port,
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "AndroidApp", "path": env.workspace.display().to_string() })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let pid = proj["project"]["id"].as_str().expect("pid");

        let (st, created) = http_req(
            port,
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": pid,
                "provider": provider,
                "role": "worker",
                "cwd": env.workspace.display().to_string(),
                "startMeta": { "pinnedSkills": ["android-clean-architecture"] },
                "prompt": "Build Compose list screen"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "provider={provider}: {created}");
        let sid = created["session"]["id"].as_str().expect("sid");

        let (st, _) = http_req(
            port,
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "Build Compose list screen" })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "provider={provider}");

        let receipt_file = session_skill_receipts_path(&env.data_dir, sid);
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            if capture_file.exists() && receipt_file.is_file() {
                let captured = fs::read_to_string(&capture_file).unwrap_or_default();
                if captured.contains(AUTO_SKILLS_SECTION_HEADER)
                    && captured.contains("android-clean-architecture@sha256:")
                {
                    break;
                }
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for provider={provider} capture/receipt: capture={:?} receipt_exists={}",
                fs::read_to_string(&capture_file),
                receipt_file.is_file()
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        assert!(
            receipt_file.is_file(),
            "provider={provider} production turn must persist host loaded_receipt JSONL"
        );
        let receipt_raw = fs::read_to_string(&receipt_file).expect("receipt file");
        assert!(
            receipt_raw.contains("android-clean-architecture@sha256:"),
            "provider={provider} persisted receipt missing pin: {receipt_raw}"
        );

        srv.shutdown().await;
    }
}

#[tokio::test]
async fn resumed_unchanged_turns_use_compact_reminder_and_tight_budget_aligns_receipts_and_disk_cache()
 {
    let env = TempEnv::new("reminder-budget-m4-m5");
    env.init_kotlin_android_repo();
    fs::create_dir_all(
        env.data_dir
            .join("skills-cache/releases/android-clean-architecture/1.0.0"),
    )
    .expect("cache dir");
    fs::create_dir_all(env.workspace.join(".claude/skills/android-guides")).expect("claude skill");
    fs::write(
        env.workspace.join(".claude/skills/android-guides/SKILL.md"),
        "# local",
    )
    .expect("write local");

    let full = resolve_workspace_auto_skills_injection(
        &env.data_dir,
        &env.workspace,
        &AutoSkillsPolicy::default(),
    )
    .expect("injection");
    assert!(
        full.loaded_receipt
            .iter()
            .any(|r| r.slug == "android-clean-architecture"),
        "M4: skills-cache presence must not strip embedded skills"
    );
    assert!(
        full.loaded_receipt
            .iter()
            .any(|r| r.slug == "android-guides"),
        "M4: .claude/skills presence must not strip embedded skills for other providers"
    );

    assert!(
        full.pin_diagnostics.iter().any(|d| {
            d.slug == "android-guides"
                && d.status == "collision_resolved"
                && !d.shadowed_sources.is_empty()
        }),
        "auto-resolution path must keep local shadow collision diagnostics: {:?}",
        full.pin_diagnostics
    );

    let tight_policy = AutoSkillsPolicy {
        pinned_skill_ids: vec!["android-clean-architecture".to_owned()],
        byte_budget: 1400,
        ..AutoSkillsPolicy::default()
    };
    let tight =
        resolve_workspace_auto_skills_injection(&env.data_dir, &env.workspace, &tight_policy)
            .expect("tight injection");
    assert!(tight.prompt_section.len() <= 1400);
    for entry in &tight.loaded_receipt {
        assert!(
            tight
                .prompt_section
                .contains(&format!("### Skill: {}", entry.pinned_ref)),
            "B2.4: receipt entry {} must have instructions included in prompt_section",
            entry.pinned_ref
        );
    }

    let tiny = resolve_workspace_auto_skills_injection(
        &env.data_dir,
        &env.workspace,
        &AutoSkillsPolicy {
            byte_budget: 100,
            ..AutoSkillsPolicy::default()
        },
    );
    assert!(
        tiny.is_none(),
        "m1: caller tiny byte_budget must not be clamped up to 512"
    );

    let shadow_db = env.open_empty_db();
    let (shadow_proj, _) = shadow_db
        .create_project(&json!({
            "name": "CompactReminderShadowed",
            "path": env.workspace.display().to_string(),
        }))
        .expect("shadow project");
    let (mut shadow_sess, _) = shadow_db
        .create_session(
            &json!({
                "projectId": shadow_proj.id,
                "provider": "claude",
                "role": "worker",
                "cwd": env.workspace.display().to_string(),
                "startMeta": { "pinnedSkills": ["android-guides"] },
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("shadow session");
    let shadow_t1 = prepare_session_turn_context(
        &shadow_db,
        &env.data_dir,
        &shadow_sess,
        &shadow_sess.cwd,
        "Turn 1",
    )
    .await;
    assert_eq!(shadow_t1.loaded_receipt.len(), 1);
    assert_eq!(shadow_t1.loaded_receipt[0].slug, "android-guides");
    assert_eq!(shadow_t1.loaded_receipt[0].source, "owner_pin");
    assert!(!shadow_t1.effective_prompt.contains("# local"));
    assert!(
        shadow_t1
            .skill_pin_diagnostics
            .iter()
            .all(|d| d.shadowed_sources.is_empty()),
        "required-only path must not scan unrequested local dirs for embedded pins: {:?}",
        shadow_t1.skill_pin_diagnostics
    );
    persist_session_skill_receipts(&env.data_dir, &shadow_sess.id, &shadow_t1.loaded_receipt)
        .expect("persist shadow receipts");
    shadow_sess.resume_token = Some("claude-tok-shadow".to_string());
    let shadow_unchanged = prepare_session_turn_context(
        &shadow_db,
        &env.data_dir,
        &shadow_sess,
        &shadow_sess.cwd,
        "Continue normal edit",
    )
    .await;
    assert!(
        shadow_unchanged
            .effective_prompt
            .contains(AUTO_SKILLS_REMINDER_HEADER)
    );
    assert!(!shadow_unchanged.effective_prompt.contains("# local"));
    assert!(
        !shadow_unchanged
            .effective_prompt
            .contains("shadowed=local_project:")
    );

    let env = TempEnv::new("reminder-budget-m5-clean");
    env.init_kotlin_android_repo();
    let db = env.open_empty_db();
    let (proj, _) = db
        .create_project(&json!({
            "name": "CompactReminder",
            "path": env.workspace.display().to_string(),
        }))
        .expect("project");

    for provider in ALL_PROVIDERS {
        let (mut session, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "provider": provider,
                    "role": "worker",
                    "cwd": env.workspace.display().to_string(),
                    "startMeta": { "pinnedSkills": ["android-clean-architecture"] },
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("session");
        let t1 = prepare_session_turn_context(&db, &env.data_dir, &session, &session.cwd, "Turn 1")
            .await;
        persist_session_skill_receipts(&env.data_dir, &session.id, &t1.loaded_receipt)
            .expect("persist t1 receipts");

        session.resume_token = Some(format!("{provider}-tok-live"));
        let unchanged = prepare_session_turn_context(
            &db,
            &env.data_dir,
            &session,
            &session.cwd,
            "Continue normal edit",
        )
        .await;
        assert!(
            unchanged
                .effective_prompt
                .contains(AUTO_SKILLS_REMINDER_HEADER),
            "M5: unchanged live resumed turn for {provider} should use compact reminder"
        );
        let reminder_prefix = unchanged
            .effective_prompt
            .split("\n\n[User Message]\n")
            .next()
            .expect("prefix");
        let reminder_prefix = &reminder_prefix[reminder_prefix
            .find(AUTO_SKILLS_REMINDER_HEADER)
            .expect("reminder header")..];
        assert!(
            reminder_prefix.len() <= MAX_RESUMED_SKILL_REMINDER_BYTES,
            "M5: reminder exceeded 512 B ({} B)",
            reminder_prefix.len()
        );
        assert!(
            !unchanged
                .effective_prompt
                .contains(AUTO_SKILLS_SECTION_HEADER),
            "M5: unchanged live resumed turn should not repeat full 24 KiB block"
        );
    }

    for provider in ALL_PROVIDERS {
        let (mut session, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "provider": provider,
                    "role": "worker",
                    "cwd": env.workspace.display().to_string(),
                    "startMeta": { "pinnedSkills": ["android-clean-architecture"] },
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("session");
        let t1 = prepare_session_turn_context(&db, &env.data_dir, &session, &session.cwd, "Turn 1")
            .await;
        persist_session_skill_receipts(&env.data_dir, &session.id, &t1.loaded_receipt)
            .expect("persist t1 receipts");
        let tok = format!("{provider}-tok-delivered");
        t1.commit_turn_context_delivered(Some(&tok));
        session.resume_token = Some(tok);

        let resumed = prepare_session_turn_context(
            &db,
            &env.data_dir,
            &session,
            &session.cwd,
            "Continue normal edit",
        )
        .await;
        let prefix = resumed
            .effective_prompt
            .split("\n\n[User Message]\n")
            .next()
            .expect("prefix");
        let style_sections: Vec<&str> = prefix
            .match_indices(RESPONSE_STYLE_SECTION_HEADER)
            .map(|(start, _)| {
                let rest = &prefix[start..];
                rest.find("\n\n[").map_or(rest, |end| &rest[..end])
            })
            .collect();
        let reports_compaction = SupportedProvider::from_id(provider)
            .expect("provider")
            .descriptor()
            .instructions
            .reports_compaction;
        if reports_compaction {
            assert!(
                style_sections.is_empty(),
                "M5: {provider} reports compaction, so a delivered unchanged style is not resent: {prefix}"
            );
            assert!(
                prefix.len() <= MAX_RESUMED_SKILL_REMINDER_BYTES,
                "M5: {provider} resumed prefix exceeded 512 B ({} B)",
                prefix.len()
            );
        } else {
            assert_eq!(
                style_sections.len(),
                1,
                "M5: {provider} does not report compaction, so exactly one style section repeats: {prefix}"
            );
            let section = style_sections[0];
            assert!(
                !section.contains(RESPONSE_STYLE_SUPERSEDES_LINE),
                "M5: {provider} unchanged delivered style must not carry the supersede line: {section}"
            );
            let rest_len = prefix.len() - section.len();
            assert!(
                rest_len <= MAX_RESUMED_SKILL_REMINDER_BYTES,
                "M5: {provider} resumed prefix without the style section exceeded 512 B ({rest_len} B)"
            );
        }
    }
}

#[tokio::test]
async fn post_compaction_and_resume_reset_preserve_auto_skills_and_receipts_across_all_three_providers()
 {
    for provider in ALL_PROVIDERS {
        let env = TempEnv::new(&format!("post-compact-{provider}"));
        env.init_kotlin_android_repo();
        let db = env.open_empty_db();
        let (proj, _) = db
            .create_project(&json!({
                "name": "KotlinCompact",
                "path": env.workspace.display().to_string(),
            }))
            .expect("project");
        let (mut session, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "provider": provider,
                    "role": "worker",
                    "cwd": env.workspace.display().to_string(),
                    "startMeta": { "pinnedSkills": ["android-clean-architecture"] },
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("session");

        let turn1 = prepare_session_turn_context(
            &db,
            &env.data_dir,
            &session,
            &session.cwd,
            "Turn 1: inspect Kotlin Compose screen",
        )
        .await;
        assert!(
            !turn1.loaded_receipt.is_empty(),
            "provider={provider} turn1 receipts"
        );
        let turn1_inv = build_cli_turn_invocation(&CliTurnInvocationInput {
            provider,
            prompt: &turn1.effective_prompt,
            resume_token: None,
            model: None,
            effort: None,
            agy_env: None,
            role_prompt: turn1.instructions.as_deref(),
            handoff_context: None,
            tool_profile: ToolProfile::WriteWorker,
            permission_policy: TurnPermissionPolicy::WorkspaceAutoEdit,
        });
        let turn1_dispatched = provider_received_text(provider, &turn1_inv);
        assert!(
            turn1_dispatched.contains(AUTO_SKILLS_SECTION_HEADER),
            "provider={provider} turn1"
        );
        assert!(
            turn1_dispatched.contains("android-clean-architecture@sha256:"),
            "provider={provider} turn1 pin"
        );

        session.resume_token = Some(format!("{provider}-resumed-after-compact"));
        let turn2_resumed = prepare_session_turn_context(
            &db,
            &env.data_dir,
            &session,
            &session.cwd,
            "Turn 2 after /compact: add coroutine-safe state holder and unit test",
        )
        .await;
        assert_eq!(
            turn2_resumed.loaded_receipt.len(),
            turn1.loaded_receipt.len(),
            "provider={provider} post-compact resumed turn must keep loadedReceipt"
        );
        let turn2_resumed_inv = build_cli_turn_invocation(&CliTurnInvocationInput {
            provider,
            prompt: &turn2_resumed.effective_prompt,
            resume_token: session.resume_token.as_deref(),
            model: None,
            effort: None,
            agy_env: None,
            role_prompt: turn2_resumed.instructions.as_deref(),
            handoff_context: Some("[Previous Conversation Handoff]\nUser: compacted summary"),
            tool_profile: ToolProfile::WriteWorker,
            permission_policy: TurnPermissionPolicy::WorkspaceAutoEdit,
        });
        let turn2_resumed_dispatched = provider_received_text(provider, &turn2_resumed_inv);
        assert_eq!(
            turn2_resumed_dispatched
                .matches(AUTO_SKILLS_SECTION_HEADER)
                .count(),
            1,
            "provider={provider} resumed post-compact turn must carry auto-skills header exactly once"
        );
        assert!(
            turn2_resumed_dispatched.contains("android-clean-architecture@sha256:"),
            "provider={provider} resumed post-compact turn missing slug@sha256"
        );
        if provider == "agy" {
            let fallback = turn2_resumed_inv
                .acp_turn
                .as_ref()
                .expect("acp")
                .fallback_prompt
                .as_deref()
                .expect("fallback_prompt");
            assert_eq!(
                fallback.matches(AUTO_SKILLS_SECTION_HEADER).count(),
                1,
                "agy fallback_prompt must not duplicate auto-skills section"
            );
        }

        session.resume_token = None;
        let turn2_reseed = prepare_session_turn_context(
            &db,
            &env.data_dir,
            &session,
            &session.cwd,
            "Turn 2 after resume reset: implement clean Kotlin edit",
        )
        .await;
        assert!(
            !turn2_reseed.loaded_receipt.is_empty(),
            "provider={provider} reseed receipts"
        );
        let turn2_reseed_inv = build_cli_turn_invocation(&CliTurnInvocationInput {
            provider,
            prompt: &turn2_reseed.effective_prompt,
            resume_token: None,
            model: None,
            effort: None,
            agy_env: None,
            role_prompt: turn2_reseed.instructions.as_deref(),
            handoff_context: Some("[Previous Conversation Handoff]\nUser: compacted summary"),
            tool_profile: ToolProfile::WriteWorker,
            permission_policy: TurnPermissionPolicy::WorkspaceAutoEdit,
        });
        let turn2_reseed_dispatched = provider_received_text(provider, &turn2_reseed_inv);
        assert!(
            turn2_reseed_dispatched.contains("android-clean-architecture@sha256:"),
            "provider={provider} reseed turn missing slug@sha256"
        );

        env.write_workspace(
            "app/src/main/Main.kt",
            "fun render(): String = \"post-compact-ok\"\n",
        );
        env.write_workspace("app/src/test/MainTest.kt", "@Test\nfun ok() {}\n");
        env.git(&["add", "app/src/test/MainTest.kt"]);

        let verified = verify_workspace_diff(
            &env.workspace,
            AutoSkillTaskKind::Coding,
            None,
            None,
            &VerifyOptions {
                loaded_receipt: turn2_resumed.loaded_receipt,
                require_loaded_receipt: true,
                require_test_evidence: true,
                ..VerifyOptions::default()
            },
        )
        .expect("verify post-compact diff");
        assert_eq!(
            verified.verdict,
            VerifyVerdict::AdvisoryOnly,
            "provider={provider}"
        );
        assert_eq!(verified.exit_code, 0, "provider={provider}");
    }
}

#[tokio::test]
async fn resumed_skill_set_change_recovers_compact_reminder_and_keeps_receipt_log_bounded() {
    let env = TempEnv::new("mj1-skill-change-bounded");
    env.init_kotlin_android_repo();
    let db = env.open_empty_db();
    let (proj, _) = db
        .create_project(&json!({
            "name": "SkillChangeBounded",
            "path": env.workspace.display().to_string(),
        }))
        .expect("project");

    for provider in ALL_PROVIDERS {
        let (mut session, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "provider": provider,
                    "role": "worker",
                    "cwd": env.workspace.display().to_string(),
                    "startMeta": { "pinnedSkills": ["android-clean-architecture"] },
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("session");
        let receipt_file = session_skill_receipts_path(&env.data_dir, &session.id);

        let t1 = prepare_session_turn_context(
            &db,
            &env.data_dir,
            &session,
            &session.cwd,
            "Turn 1 with set A",
        )
        .await;
        assert!(
            t1.persist_loaded_receipt,
            "provider={provider} turn 1 must persist"
        );
        persist_session_skill_receipts(&env.data_dir, &session.id, &t1.loaded_receipt)
            .expect("persist set A");
        let size_after_a = fs::metadata(&receipt_file).expect("stat A").len();

        session.resume_token = Some(format!("{provider}-live-tok"));
        let t2_same = prepare_session_turn_context(
            &db,
            &env.data_dir,
            &session,
            &session.cwd,
            "Turn 2 unchanged set A",
        )
        .await;
        assert!(
            !t2_same.persist_loaded_receipt,
            "provider={provider} unchanged turn must not re-append"
        );
        assert!(
            t2_same
                .effective_prompt
                .contains(AUTO_SKILLS_REMINDER_HEADER)
        );
        persist_session_skill_receipts(&env.data_dir, &session.id, &t2_same.loaded_receipt)
            .expect("idempotent persist A");
        assert_eq!(
            fs::metadata(&receipt_file).expect("stat A2").len(),
            size_after_a,
            "provider={provider} unchanged turn must not grow receipt log"
        );

        session.start_meta = Some(json!({ "pinnedSkills": ["security-audit"] }));
        let t3_changed = prepare_session_turn_context(
            &db,
            &env.data_dir,
            &session,
            &session.cwd,
            "Turn 3 changed to set B",
        )
        .await;
        assert!(
            t3_changed
                .effective_prompt
                .contains(AUTO_SKILLS_SECTION_HEADER),
            "provider={provider} skill-set change A->B must trigger full re-injection"
        );
        assert!(
            t3_changed.persist_loaded_receipt,
            "provider={provider} skill-set change A->B must persist new batch"
        );
        persist_session_skill_receipts(&env.data_dir, &session.id, &t3_changed.loaded_receipt)
            .expect("persist set B");
        let size_after_b = fs::metadata(&receipt_file).expect("stat B").len();
        assert!(size_after_b > size_after_a);

        for turn_idx in 4..24 {
            let resumed_b = prepare_session_turn_context(
                &db,
                &env.data_dir,
                &session,
                &session.cwd,
                &format!("Turn {turn_idx} unchanged set B"),
            )
            .await;
            assert!(
                resumed_b
                    .effective_prompt
                    .contains(AUTO_SKILLS_REMINDER_HEADER),
                "provider={provider} turn {turn_idx} after A->B must recover compact reminder"
            );
            assert!(
                !resumed_b
                    .effective_prompt
                    .contains(AUTO_SKILLS_SECTION_HEADER),
                "provider={provider} turn {turn_idx} must not fall back to full 24 KiB injection"
            );
            assert!(
                !resumed_b.persist_loaded_receipt,
                "provider={provider} turn {turn_idx} must not append duplicate receipts"
            );
            persist_session_skill_receipts(&env.data_dir, &session.id, &resumed_b.loaded_receipt)
                .expect("idempotent persist B");
        }
        assert_eq!(
            fs::metadata(&receipt_file).expect("stat B20").len(),
            size_after_b,
            "provider={provider} 20 unchanged resumed turns must add 0 bytes to receipt log"
        );
    }
}

#[tokio::test]
async fn principles_require_explicit_selection_and_project_rules_survive_auto_load_settings() {
    assert_eq!(DEFAULT_AGENTFLOW_INSTRUCTIONS_MD, "");
    assert!(DEFAULT_RESPONSE_STYLE_PROMPT_MD.contains("## 기본 응답 말투 (쉬운 설명 · 간결체)"));
    assert!(DEFAULT_RESPONSE_STYLE_PROMPT_MD.contains("ASD-STE100"));
    assert!(DEFAULT_RESPONSE_STYLE_PROMPT_MD.contains("ELI5"));
    assert!(!DEFAULT_RESPONSE_STYLE_PROMPT_MD.contains("10 Core Checks"));
    assert!(!DEFAULT_RESPONSE_STYLE_PROMPT_MD.contains("8 Design Principles"));
    assert!(!DEFAULT_RESPONSE_STYLE_PROMPT_MD.contains("Single Responsibility Principle (SRP)"));

    for provider in ALL_PROVIDERS {
        let env = TempEnv::new(&format!("explicit-principles-{provider}"));
        let rule = "When delivery returns ok=false or throws, leave the message pending.";
        env.write_workspace(".agent-flow/INSTRUCTIONS.md", rule);
        let db = env.open_empty_db();
        let (proj, _) = db
            .create_project(&json!({
                "name": "EmptyStackProj",
                "path": env.workspace.display().to_string(),
            }))
            .expect("project");

        let (coding_sess, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "provider": provider,
                    "role": "worker",
                    "cwd": env.workspace.display().to_string(),
                    "startMeta": { "maxAutoSkills": 1 }
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("coding session");
        let coding_prepared = prepare_session_turn_context(
            &db,
            &env.data_dir,
            &coding_sess,
            &coding_sess.cwd,
            "Implement helper",
        )
        .await;
        let coding_receipts = coding_prepared.loaded_receipt;
        let coding_inst_text = coding_prepared
            .instructions
            .as_deref()
            .expect("coding instructions");
        let coding_skills_text = if provider == "claude" {
            assert!(!coding_inst_text.contains(AUTO_SKILLS_SECTION_HEADER));
            coding_prepared.effective_prompt.as_str()
        } else {
            coding_inst_text
        };
        assert!(
            coding_receipts.is_empty(),
            "provider={provider} empty-stack coding turn must not auto-inject unhooked discipline skills: {coding_receipts:?}"
        );
        assert!(coding_inst_text.contains(rule));
        assert!(!coding_skills_text.contains(MANDATORY_CODING_PRINCIPLES_SKILL_ID));
        assert!(!coding_skills_text.contains("code-generation-discipline@sha256:"));
        assert!(!coding_skills_text.contains("comment-authoring-discipline@sha256:"));
        assert!(!coding_skills_text.contains("solid-architecture-review@sha256:"));
        assert!(!coding_skills_text.contains("tdd@sha256:"));
        let explicit_cg = prepare_session_turn_context(
            &db,
            &env.data_dir,
            &coding_sess,
            &coding_sess.cwd,
            "/skill:code-generation-discipline Implement helper",
        )
        .await;
        assert!(
            explicit_cg.loaded_receipt.is_empty(),
            "retired code-generation-discipline must not load via slash pin: {:?}",
            explicit_cg.loaded_receipt
        );
        let opt_in_cg = prepare_session_turn_context(
            &db,
            &env.data_dir,
            &coding_sess,
            &coding_sess.cwd,
            "Use code-generation-discipline to implement helper",
        )
        .await;
        assert!(
            opt_in_cg.loaded_receipt.is_empty(),
            "retired code-generation-discipline must not load via opt-in query: {:?}",
            opt_in_cg.loaded_receipt
        );
        let explicit_active = prepare_session_turn_context(
            &db,
            &env.data_dir,
            &coding_sess,
            &coding_sess.cwd,
            "/skill:codebase-design Implement helper",
        )
        .await;
        assert_eq!(explicit_active.loaded_receipt.len(), 1);
        assert_eq!(explicit_active.loaded_receipt[0].slug, "codebase-design");
        assert_eq!(explicit_active.loaded_receipt[0].source, "owner_pin");
        let explicit_carrier = if provider == "claude" {
            explicit_active.effective_prompt.as_str()
        } else {
            explicit_active
                .instructions
                .as_deref()
                .expect("explicit active instructions")
        };
        assert!(explicit_carrier.contains("codebase-design@sha256:"));
        let (design_sess, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "provider": provider,
                    "role": "worker",
                    "purpose": "codebase-design",
                    "cwd": env.workspace.display().to_string(),
                    "startMeta": { "maxAutoSkills": 1 }
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("design session");
        let opt_in_active = prepare_session_turn_context(
            &db,
            &env.data_dir,
            &design_sess,
            &design_sess.cwd,
            "Implement helper",
        )
        .await;
        assert!(
            opt_in_active.loaded_receipt.is_empty(),
            "purpose text must not auto-select optional skills: {:?}",
            opt_in_active.loaded_receipt
        );
        assert!(
            opt_in_active.staged_skills_dir.is_none(),
            "session turns must not attach staged_skills_dir"
        );
        let active_carrier = if provider == "claude" {
            opt_in_active.effective_prompt.as_str()
        } else {
            opt_in_active
                .instructions
                .as_deref()
                .expect("opt-in active instructions")
        };
        assert!(!active_carrier.contains("codebase-design@sha256:"));
        assert!(!active_carrier.contains(READONLY_STAGED_SKILLS_DIR_NAME));
        assert!(coding_inst_text.contains(RESPONSE_STYLE_SECTION_HEADER));
        assert!(coding_inst_text.contains("기본 응답 말투 (쉬운 설명 · 간결체)"));

        let (review_sess, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "provider": provider,
                    "role": "worker",
                    "cwd": env.workspace.display().to_string(),
                    "startMeta": { "maxAutoSkills": 1, "taskKind": "code_review" }
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("review session");
        let review_prepared = prepare_session_turn_context(
            &db,
            &env.data_dir,
            &review_sess,
            &review_sess.cwd,
            "Review this change",
        )
        .await;
        let review_receipts = review_prepared.loaded_receipt;
        let review_inst_text = review_prepared
            .instructions
            .as_deref()
            .expect("review instructions");
        let review_skills_text = if provider == "claude" {
            assert!(!review_inst_text.contains(AUTO_SKILLS_SECTION_HEADER));
            review_prepared.effective_prompt.as_str()
        } else {
            review_inst_text
        };
        assert!(
            review_receipts.is_empty(),
            "provider={provider} unpinned review turn must not auto-inject optional skills: {review_receipts:?}"
        );
        assert!(review_inst_text.contains(rule));
        assert!(!review_skills_text.contains(AUTO_SKILLS_SECTION_HEADER));
        assert!(!review_skills_text.contains(MANDATORY_CODING_PRINCIPLES_SKILL_ID));
        assert!(!review_skills_text.contains("code-review@sha256:"));

        let explicit_review = prepare_session_turn_context(
            &db,
            &env.data_dir,
            &review_sess,
            &review_sess.cwd,
            "/skill:code-review Review this change",
        )
        .await;
        let explicit_review_inst = explicit_review
            .instructions
            .as_deref()
            .expect("explicit review instructions");
        let explicit_review_carrier = if provider == "claude" {
            explicit_review.effective_prompt.as_str()
        } else {
            explicit_review_inst
        };
        assert_eq!(explicit_review.loaded_receipt.len(), 1);
        assert_eq!(explicit_review.loaded_receipt[0].slug, "code-review");
        assert_eq!(explicit_review.loaded_receipt[0].source, "owner_pin");
        assert!(explicit_review_carrier.contains("Task kind: code_review"));
        assert!(explicit_review_inst.contains(rule));
        assert!(!explicit_review_carrier.contains("coding-and-review-principles@sha256:"));
        assert!(explicit_review_carrier.contains("code-review@sha256:"));
        let explicit = prepare_session_turn_context(
            &db,
            &env.data_dir,
            &coding_sess,
            &coding_sess.cwd,
            "/skill:coding-and-review-principles Implement helper",
        )
        .await;
        assert_eq!(explicit.loaded_receipt.len(), 1);
        assert_eq!(
            explicit.loaded_receipt[0].slug,
            MANDATORY_CODING_PRINCIPLES_SKILL_ID
        );
        assert_eq!(explicit.loaded_receipt[0].source, "owner_pin");
        let delivered = format!(
            "{} {}",
            explicit.instructions.as_deref().unwrap_or_default(),
            explicit.effective_prompt
        );
        assert!(delivered.contains("Single Responsibility Principle (SRP)"));

        let (general_sess, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "provider": provider,
                    "role": "worker",
                    "cwd": env.workspace.display().to_string(),
                    "startMeta": { "taskKind": "general" }
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("general session");
        let (general_inst, general_receipts) = resolve_session_turn_instructions_with_receipts(
            &db,
            &env.data_dir,
            &general_sess,
            &general_sess.cwd,
            Some("Summarize meeting notes"),
        )
        .await;
        assert!(
            !general_receipts
                .iter()
                .any(|r| r.slug == MANDATORY_CODING_PRINCIPLES_SKILL_ID),
            "provider={provider} general turns must not auto-inject coding-and-review-principles"
        );
        let general_text = general_inst
            .as_deref()
            .expect("general response style instructions");
        assert!(general_text.contains(RESPONSE_STYLE_SECTION_HEADER));
        assert!(general_text.contains("기본 응답 말투 (쉬운 설명 · 간결체)"));
        assert!(!general_text.contains("coding-and-review-principles@sha256:"));
        assert!(!general_text.contains("Single Responsibility Principle (SRP)"));

        let (general_pinned_sess, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "provider": provider,
                    "role": "worker",
                    "cwd": env.workspace.display().to_string(),
                    "startMeta": {
                        "taskKind": "general",
                        "pinnedSkills": [MANDATORY_CODING_PRINCIPLES_SKILL_ID]
                    }
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("general pinned session");
        let (_, general_pinned_receipts) = resolve_session_turn_instructions_with_receipts(
            &db,
            &env.data_dir,
            &general_pinned_sess,
            &general_pinned_sess.cwd,
            Some("Explain SRP"),
        )
        .await;
        assert_eq!(
            general_pinned_receipts[0].slug,
            MANDATORY_CODING_PRINCIPLES_SKILL_ID
        );
        assert_eq!(general_pinned_receipts[0].source, "owner_pin");
    }

    let env = TempEnv::new("disabled-auto-load");
    let rule = "Validate the signature before reporting a missing event ID.";
    env.write_workspace(".agent-flow/INSTRUCTIONS.md", rule);
    env.init_kotlin_android_repo();
    let db = env.open_empty_db();
    db.patch_settings_json(&env.data_dir, &json!({ "skills": { "autoLoad": false } }))
        .expect("disable settings.skills.autoLoad");
    let (proj, _) = db
        .create_project(&json!({
            "name": "DisabledAutoLoadProj",
            "path": env.workspace.display().to_string(),
        }))
        .expect("project");

    for (label, role, start_meta, prompt) in [
        (
            "settings-autoLoad-false-coding",
            "worker",
            json!({}),
            "Implement fix",
        ),
        (
            "settings-autoLoad-false-review",
            "worker",
            json!({}),
            "Review PR diff",
        ),
        (
            "mode-off-coding",
            "worker",
            json!({ "autoSkillsMode": "off" }),
            "Refactor helper",
        ),
        (
            "mode-pinned-only-coding",
            "worker",
            json!({
                "autoSkillsMode": "pinned_only",
                "pinnedSkills": ["security-audit", "android-clean-architecture"]
            }),
            "Fix bug",
        ),
        (
            "disable-auto-skills-review",
            "worker",
            json!({ "disableAutoSkills": true }),
            "Code review changes",
        ),
    ] {
        let (sess, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "provider": "claude",
                    "role": role,
                    "cwd": env.workspace.display().to_string(),
                    "startMeta": start_meta,
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect(label);
        let (instructions, receipts) = resolve_session_turn_instructions_with_receipts(
            &db,
            &env.data_dir,
            &sess,
            &sess.cwd,
            Some(prompt),
        )
        .await;
        assert!(
            instructions.as_deref().unwrap_or_default().contains(rule),
            "{label}"
        );
        let expected = start_meta["pinnedSkills"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|v| v.as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(
            receipts.iter().map(|r| r.slug.as_str()).collect::<Vec<_>>(),
            expected,
            "{label}"
        );
        assert!(receipts.iter().all(|r| r.source == "owner_pin"));
    }

    let (general_off_sess, _) = db
        .create_session(
            &json!({
                "projectId": proj.id,
                "provider": "claude",
                "role": "worker",
                "cwd": env.workspace.display().to_string(),
                "startMeta": { "taskKind": "general", "autoSkillsMode": "off" },
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("general off session");
    let (_, general_off_receipts) = resolve_session_turn_instructions_with_receipts(
        &db,
        &env.data_dir,
        &general_off_sess,
        &general_off_sess.cwd,
        Some("Summarize notes"),
    )
    .await;
    assert!(
        general_off_receipts.is_empty(),
        "General turn with autoSkillsMode=off must remain empty: {general_off_receipts:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn failed_spawn_and_cancelled_turns_never_persist_false_skill_receipts_across_all_three_providers()
 {
    for provider in ALL_PROVIDERS {
        let env = TempEnv::new(&format!("no-false-receipt-{provider}"));
        env.init_kotlin_android_repo();
        let lock_dir = env.root.join("lock");
        fs::create_dir_all(&lock_dir).expect("lock dir");
        let missing_cli = env.root.join(format!("missing-{provider}-bin"));

        let cfg = Config {
            port: 0,
            host: "127.0.0.1".to_string(),
            token: TEST_TOKEN.to_string(),
            allowed_origins: Vec::new(),
            legacy_upstream: None,
            shadow_log: None,
            lock_home: lock_dir,
            data_dir: Some(env.data_dir.clone()),
            web_dir: None,
            migrations_dir: Some(migrations_dir()),
            version: "0.2.0-test".to_string(),
            instance_id: format!("no-false-receipt-{provider}"),
            attach_port: None,
            headless_host: true,
            enable_ssh_attach: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        };
        let srv = spawn_server(cfg, None).await.expect("spawn server");
        srv.set_test_provider_bin(Some(missing_cli));
        let port = srv.port();

        let (st, proj) = http_req(
            port,
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "AndroidApp", "path": env.workspace.display().to_string() })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let pid = proj["project"]["id"].as_str().expect("pid");

        let (st, created) = http_req(
            port,
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": pid,
                "provider": provider,
                "role": "worker",
                "cwd": env.workspace.display().to_string(),
                "startMeta": { "pinnedSkills": ["android-clean-architecture"] },
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "provider={provider}: {created}");
        let sid = created["session"]["id"].as_str().expect("sid");

        let (st, _) = http_req(
            port,
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "Attempt edit with missing CLI" })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "provider={provider}");

        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let (st, snap) = http_req(
                port,
                Method::GET,
                &format!("/api/sessions/{sid}/snapshot"),
                None,
            )
            .await;
            assert_eq!(st, StatusCode::OK);
            let done = snap["turns"]
                .as_array()
                .is_some_and(|arr| !arr.is_empty() && arr[0]["status"] == "failed");
            if done {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "provider={provider} spawn failure turn did not settle to failed: {snap}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        let receipt_file = session_skill_receipts_path(&env.data_dir, sid);
        assert!(
            !receipt_file.exists(),
            "provider={provider} spawn failure must NOT persist false skill receipts"
        );

        let hanging_cli = env.root.join(format!("hang-{provider}-bin"));
        let started = hanging_cli.with_extension("started");
        write_executable(
            &hanging_cli,
            "#!/bin/sh\n: > \"$0.started\"\nexec sleep 30\n",
        );
        srv.set_test_provider_bin(Some(hanging_cli));

        let (st, _) = http_req(
            port,
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "Cancelled turn before completion" })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "provider={provider}");

        let started_deadline = Instant::now() + Duration::from_secs(15);
        while !started.is_file() {
            assert!(
                Instant::now() < started_deadline,
                "provider={provider} CLI did not start"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let (st, _) = http_req(
            port,
            Method::POST,
            &format!("/api/sessions/{sid}/interrupt"),
            Some(json!({})),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "provider={provider} interrupt failed");

        let cancel_deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let (st, snap) = http_req(
                port,
                Method::GET,
                &format!("/api/sessions/{sid}/snapshot"),
                None,
            )
            .await;
            assert_eq!(st, StatusCode::OK);
            let settled = snap["turns"].as_array().is_some_and(|arr| {
                arr.len() >= 2
                    && arr.iter().all(|t| {
                        matches!(
                            t["status"].as_str(),
                            Some("failed" | "interrupted" | "cancelled")
                        )
                    })
            });
            if settled {
                break;
            }
            assert!(
                Instant::now() < cancel_deadline,
                "provider={provider} cancelled turn did not settle: {snap}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        assert!(
            !receipt_file.exists(),
            "provider={provider} cancelled turn must NOT persist false skill receipts"
        );

        srv.shutdown().await;
    }
}

#[tokio::test]
async fn monorepo_subdir_cwd_scans_only_subdir_stacks_while_keeping_root_project_instructions() {
    for provider in ALL_PROVIDERS {
        let env = TempEnv::new(&format!("monorepo-cwd-split-{provider}"));
        env.write_workspace(
            ".agent-flow/INSTRUCTIONS.md",
            "ROOT-PROJECT-INSTRUCTION-SENTINEL: follow monorepo contract",
        );
        env.write_workspace(
            "app/build.gradle.kts",
            "plugins { id(\"com.android.application\") }\nandroid { buildFeatures { compose = true } }\ndependencies { implementation(\"androidx.compose.ui:ui\") }\n",
        );
        env.write_workspace("app/src/main/AndroidManifest.xml", "<manifest />");
        env.write_workspace("app/src/main/Main.kt", "fun main() {}\n");
        env.write_workspace(
            "server-rs/Cargo.toml",
            "[package]\nname = \"desk-server\"\nversion = \"0.1.0\"\n",
        );
        env.write_workspace("server-rs/src/lib.rs", "pub fn health() -> bool { true }\n");

        let db = env.open_empty_db();
        let (proj, _) = db
            .create_project(&json!({
                "name": "MonorepoApp",
                "path": env.workspace.display().to_string(),
            }))
            .expect("project");
        let rust_subdir = env.workspace.join("server-rs");
        let (session, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "provider": provider,
                    "role": "worker",
                    "cwd": rust_subdir.display().to_string(),
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("session");

        let prepared = prepare_session_turn_context(
            &db,
            &env.data_dir,
            &session,
            &session.cwd,
            "Refactor server-rs handler and add unit test",
        )
        .await;

        let inst_text = prepared
            .instructions
            .as_deref()
            .expect("instructions present");
        assert!(
            inst_text.contains("ROOT-PROJECT-INSTRUCTION-SENTINEL"),
            "provider={provider} must still load ADR-0012 project INSTRUCTIONS.md from proj_path"
        );

        let slugs: Vec<&str> = prepared
            .loaded_receipt
            .iter()
            .map(|r| r.slug.as_str())
            .collect();
        assert!(
            slugs.is_empty(),
            "provider={provider} unpinned monorepo turn must not auto-inject skills: {slugs:?}"
        );
        let skills_carrier = if provider == "claude" {
            assert!(!inst_text.contains(AUTO_SKILLS_SECTION_HEADER));
            prepared.effective_prompt.as_str()
        } else {
            inst_text
        };
        assert!(
            !skills_carrier.contains(AUTO_SKILLS_SECTION_HEADER),
            "provider={provider} unexpected auto-skills section: {skills_carrier}"
        );
        let subdir_resolution =
            resolve_auto_skills(&rust_subdir, AutoSkillTaskKind::Coding, None, 6)
                .expect("resolve subdir stacks");
        let subdir_stacks: Vec<&str> = subdir_resolution
            .detected_stacks
            .iter()
            .map(|s| s.as_str())
            .collect();
        assert_eq!(
            subdir_stacks,
            vec!["rust"],
            "provider={provider} expected only rust stack detected for server-rs cwd"
        );
    }
}

async fn wait_for_turn_status(port: u16, sid: &str, expected_count: usize, expected_status: &str) {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let (st, snap) = http_req(
            port,
            Method::GET,
            &format!("/api/sessions/{sid}/snapshot"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        if let Some(arr) = snap["turns"].as_array()
            && arr.len() >= expected_count
            && arr[expected_count - 1]["status"].as_str() == Some(expected_status)
        {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for turn #{expected_count} status={expected_status}, snap={snap}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn claude_compact_boundary_and_manual_compact_reinject_full_skills_t_r3() {
    let env = TempEnv::new("claude-compact-reinject-tr3");
    env.write_workspace(
        "Cargo.toml",
        "[package]\nname = \"tr3-compact\"\nversion = \"0.1.0\"\n",
    );
    env.write_workspace("src/lib.rs", "pub fn health() -> bool { true }\n");

    let lock_dir = env.root.join("lock");
    let calls_dir = env.root.join("calls");
    fs::create_dir_all(&lock_dir).expect("lock dir");
    fs::create_dir_all(&calls_dir).expect("calls dir");
    let mode_file = env.root.join("cli-mode.txt");
    fs::write(&mode_file, "normal").expect("init mode");

    let fake_claude = env.root.join("fake-claude-tr3");
    let script = format!(
        r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
CALLS_DIR="{calls_dir}"
MODE_FILE="{mode_file}"
COUNT_FILE="$CALLS_DIR/count"
SEQ=1
if [ -f "$COUNT_FILE" ]; then
  SEQ=$(( $(cat "$COUNT_FILE") + 1 ))
fi
echo "$SEQ" > "$COUNT_FILE"
PROMPT=""
case " $* " in
  *" --input-format stream-json "*)
    IFS= read -r PROMPT || PROMPT=""
    ;;
  *)
    CAPTURE_NEXT=0
    for arg in "$@"; do
      if [ "$CAPTURE_NEXT" -eq 1 ]; then
        PROMPT="$arg"
        CAPTURE_NEXT=0
      elif [ "$arg" = "-p" ] || [ "$arg" = "--print" ]; then
        CAPTURE_NEXT=1
      fi
    done
    ;;
esac
printf '%s' "$PROMPT" > "$CALLS_DIR/call-$SEQ.prompt"
MODE="normal"
if [ -f "$MODE_FILE" ]; then
  MODE=$(cat "$MODE_FILE")
fi
if [ "$MODE" = "auto_compact_boundary" ]; then
  printf '{{"type":"system","subtype":"compact_boundary","compact_metadata":{{"trigger":"auto","pre_tokens":120000}}}}\n'
  printf '{{"type":"assistant","message":{{"id":"msg-cb-%s","model":"claude-sonnet-4-5","usage":{{"input_tokens":30000,"output_tokens":200,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}}}}\n' "$SEQ"
  printf '{{"type":"result","subtype":"success","session_id":"cl-tr3-1","result":"ok-cb-%s","usage":{{"input_tokens":30000,"output_tokens":200}}}}\n' "$SEQ"
elif [ "$MODE" = "failed_after_compact_boundary" ]; then
  printf '{{"type":"system","subtype":"compact_boundary","compact_metadata":{{"trigger":"auto","pre_tokens":120000}}}}\n'
  printf '{{"type":"assistant","message":{{"id":"msg-fail-%s","model":"claude-sonnet-4-5","usage":{{"input_tokens":28000,"output_tokens":50,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}}}}\n' "$SEQ"
  exit 1
else
  printf '{{"type":"assistant","message":{{"id":"msg-ok-%s","model":"claude-sonnet-4-5","usage":{{"input_tokens":90000,"output_tokens":250,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}}}}\n' "$SEQ"
  printf '{{"type":"result","subtype":"success","session_id":"cl-tr3-1","result":"ok-%s","usage":{{"input_tokens":90000,"output_tokens":250}}}}\n' "$SEQ"
fi
"#,
        calls_dir = calls_dir.display(),
        mode_file = mode_file.display()
    );
    write_executable(&fake_claude, &script);

    let cfg = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: TEST_TOKEN.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home: lock_dir,
        data_dir: Some(env.data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
        version: "0.2.0-test".to_string(),
        instance_id: "auto-skills-tr3".to_string(),
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let srv = spawn_server(cfg, None).await.expect("spawn server");
    srv.set_test_provider_bin(Some(fake_claude));
    let port = srv.port();

    let (st, proj) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "RustTr3", "path": env.workspace.display().to_string() })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = proj["project"]["id"].as_str().expect("pid");

    let (st, created) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": pid,
            "provider": "claude",
            "role": "worker",
            "startMeta": {"pinnedSkills": [MANDATORY_CODING_PRINCIPLES_SKILL_ID]},
                "cwd": env.workspace.display().to_string(),
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "create session: {created}");
    let sid = created["session"]["id"].as_str().expect("sid");

    let (st, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "Implement health endpoint handler in src/lib.rs" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    wait_for_turn_status(port, sid, 1, "completed").await;
    let prompt1 = fs::read_to_string(calls_dir.join("call-1.prompt")).expect("call-1");
    assert!(
        prompt1.contains(AUTO_SKILLS_SECTION_HEADER),
        "T1: {prompt1}"
    );
    assert!(
        prompt1.contains(MANDATORY_CODING_PRINCIPLES_SKILL_ID),
        "T1 pinned skill missing: {prompt1}"
    );
    assert!(
        !prompt1.contains(AUTO_SKILLS_REMINDER_HEADER),
        "T1 must not emit reminder: {prompt1}"
    );

    fs::write(&mode_file, "auto_compact_boundary").expect("set compact mode");
    let (st, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "Add input validation to the handler" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    wait_for_turn_status(port, sid, 2, "completed").await;
    let prompt2 = fs::read_to_string(calls_dir.join("call-2.prompt")).expect("call-2");
    assert!(
        prompt2.contains(AUTO_SKILLS_REMINDER_HEADER),
        "T2 before compact should emit compact reminder: {prompt2}"
    );
    assert!(
        !prompt2.contains(AUTO_SKILLS_SECTION_HEADER),
        "T2 before compact must not resend full section: {prompt2}"
    );
    let receipt_path = session_skill_receipts_path(&env.data_dir, sid);
    let receipt_log = fs::read_to_string(&receipt_path).expect("receipt log after T2");
    assert!(
        receipt_log.contains("\"kind\":\"reset\"") && receipt_log.contains("\"reset\":true"),
        "compact_boundary must append reset marker to receipt log: {receipt_log}"
    );

    fs::write(&mode_file, "normal").expect("restore normal mode");
    let (st, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "Refactor response serialization cleanly" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    wait_for_turn_status(port, sid, 3, "completed").await;
    let prompt3 = fs::read_to_string(calls_dir.join("call-3.prompt")).expect("call-3");
    assert!(
        prompt3.contains(AUTO_SKILLS_SECTION_HEADER),
        "T3 after compact_boundary must reinject full [Auto-Loaded Stack Skills] body: {prompt3}"
    );
    assert!(
        prompt3.contains(MANDATORY_CODING_PRINCIPLES_SKILL_ID),
        "T3 after compact_boundary must reinject coding-and-review-principles: {prompt3}"
    );
    assert!(
        !prompt3.contains(AUTO_SKILLS_REMINDER_HEADER),
        "T3 after compact_boundary must NOT emit compact reminder: {prompt3}"
    );

    fs::write(&mode_file, "failed_after_compact_boundary").expect("set fail-after-compact mode");
    let (st, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "Update error mapping logic" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    wait_for_turn_status(port, sid, 4, "failed").await;
    let prompt4 = fs::read_to_string(calls_dir.join("call-4.prompt")).expect("call-4");
    assert!(
        prompt4.contains(AUTO_SKILLS_REMINDER_HEADER),
        "T4 after T3 re-persisted receipts should emit reminder: {prompt4}"
    );

    fs::write(&mode_file, "normal").expect("restore normal mode");
    let (st, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "Retry error mapping cleanly" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    wait_for_turn_status(port, sid, 5, "completed").await;
    let prompt5 = fs::read_to_string(calls_dir.join("call-5.prompt")).expect("call-5");
    assert!(
        prompt5.contains(AUTO_SKILLS_SECTION_HEADER),
        "T5 after failed compact_boundary turn must reinject full skills body: {prompt5}"
    );
    assert!(
        prompt5.contains(MANDATORY_CODING_PRINCIPLES_SKILL_ID),
        "T5 missing coding-and-review-principles: {prompt5}"
    );
    assert!(
        !prompt5.contains(AUTO_SKILLS_REMINDER_HEADER),
        "T5 must NOT emit compact reminder: {prompt5}"
    );

    let (st, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/compact"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "Add unit tests for health handler" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    wait_for_turn_status(port, sid, 6, "completed").await;
    let prompt6 = fs::read_to_string(calls_dir.join("call-6.prompt")).expect("call-6");
    assert!(
        prompt6.contains(AUTO_SKILLS_SECTION_HEADER),
        "T6 after manual /compact must reinject full skills body: {prompt6}"
    );
    assert!(
        prompt6.contains(MANDATORY_CODING_PRINCIPLES_SKILL_ID),
        "T6 missing coding-and-review-principles: {prompt6}"
    );
    assert!(
        !prompt6.contains(AUTO_SKILLS_REMINDER_HEADER),
        "T6 must NOT emit compact reminder: {prompt6}"
    );

    srv.shutdown().await;
}

#[tokio::test]
async fn pre_upgrade_receipt_without_channel_triggers_one_time_full_skill_reinjection_for_claude() {
    let env = TempEnv::new("pre-upgrade-receipt-compat");
    env.write_workspace(
        "Cargo.toml",
        "[package]\nname = \"upgrade-compat\"\nversion = \"0.1.0\"\n",
    );
    env.write_workspace("src/lib.rs", "pub fn ok() -> bool { true }\n");

    let db = env.open_empty_db();
    let (proj, _) = db
        .create_project(&json!({
            "name": "UpgradeCompat",
            "path": env.workspace.display().to_string(),
        }))
        .expect("project");
    let (mut session, _) = db
        .create_session(
            &json!({
                "projectId": proj.id,
                "provider": "claude",
                "role": "worker",
                "startMeta": {"pinnedSkills": [MANDATORY_CODING_PRINCIPLES_SKILL_ID]},
                "cwd": env.workspace.display().to_string(),
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("session");
    session.resume_token = Some("cl-pre-upgrade-1".to_string());

    let probe = prepare_session_turn_context(
        &db,
        &env.data_dir,
        &session,
        &session.cwd,
        "Implement feature handler",
    )
    .await;
    assert!(!probe.loaded_receipt.is_empty());
    let fp = skill_receipt_set_fingerprint(&probe.loaded_receipt);

    let receipt_path = session_skill_receipts_path(&env.data_dir, &session.id);
    fs::create_dir_all(receipt_path.parent().expect("receipt parent")).expect("mkdir");
    let mut legacy_lines = String::new();
    for entry in &probe.loaded_receipt {
        let legacy_row = json!({
            "slug": entry.slug,
            "version": entry.version,
            "sha256": entry.sha256,
            "pinnedRef": entry.pinned_ref,
            "source": entry.source,
            "batchFingerprint": fp,
        });
        legacy_lines.push_str(&legacy_row.to_string());
        legacy_lines.push('\n');
    }
    fs::write(&receipt_path, legacy_lines).expect("write pre-upgrade receipt");

    let first_after_upgrade = prepare_session_turn_context(
        &db,
        &env.data_dir,
        &session,
        &session.cwd,
        "Continue implementing feature handler",
    )
    .await;
    assert!(
        first_after_upgrade
            .effective_prompt
            .contains(AUTO_SKILLS_SECTION_HEADER),
        "first resumed Claude turn after upgrade must inject full skills body: {}",
        first_after_upgrade.effective_prompt
    );
    assert!(
        first_after_upgrade
            .effective_prompt
            .contains(MANDATORY_CODING_PRINCIPLES_SKILL_ID),
        "first resumed Claude turn after upgrade missing pinned principles"
    );
    assert!(
        !first_after_upgrade
            .effective_prompt
            .contains(AUTO_SKILLS_REMINDER_HEADER),
        "first resumed Claude turn after upgrade must not emit reminder"
    );
    assert!(first_after_upgrade.persist_loaded_receipt);

    persist_session_skill_receipts(
        &env.data_dir,
        &session.id,
        &first_after_upgrade.loaded_receipt,
    )
    .expect("persist user_message receipt");

    let second_after_upgrade = prepare_session_turn_context(
        &db,
        &env.data_dir,
        &session,
        &session.cwd,
        "Add unit tests for feature handler",
    )
    .await;
    assert!(
        second_after_upgrade
            .effective_prompt
            .contains(AUTO_SKILLS_REMINDER_HEADER),
        "subsequent resumed turn with user_message receipt must emit compact reminder: {}",
        second_after_upgrade.effective_prompt
    );
    assert!(
        !second_after_upgrade
            .effective_prompt
            .contains(AUTO_SKILLS_SECTION_HEADER),
        "subsequent resumed turn must not re-send full section"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn skill_scan_dir_blocks_symlinks_parent_traversal_and_project_boundary_escapes() {
    use std::os::unix::fs::symlink;

    let env = TempEnv::new("skill-scan-dir-negative");
    env.write_workspace(
        "Cargo.toml",
        "[package]\nname = \"proj-rust\"\nversion = \"0.1.0\"\n",
    );
    env.write_workspace("src/lib.rs", "pub fn ok() -> bool { true }\n");

    let write_boundary_marker = |dir: &Path, marker: &str| {
        let skill_dir = dir.join(".claude/skills/boundary-marker");
        fs::create_dir_all(&skill_dir).expect("boundary marker dir");
        fs::write(
            skill_dir.join("SKILL.md"),
            format!("---\nname: boundary-marker\ndescription: boundary\n---\n{marker}\n"),
        )
        .expect("boundary marker");
    };

    let write_android_markers = |dir: &Path| {
        fs::create_dir_all(dir.join("src/main")).expect("android src");
        fs::write(
            dir.join("build.gradle.kts"),
            "plugins { id(\"com.android.application\") }\nandroid { buildFeatures { compose = true } }\ndependencies { implementation(\"androidx.compose.ui:ui\") }\n",
        )
        .expect("gradle");
        fs::write(dir.join("src/main/AndroidManifest.xml"), "<manifest />").expect("manifest");
        fs::write(dir.join("src/main/Main.kt"), "fun main() {}\n").expect("kt");
    };

    write_boundary_marker(&env.workspace, "PROJ_RUST_MARKER");

    let outside = env.root.join("outside");
    let outside_sub = outside.join("sub");
    write_android_markers(&outside);
    write_android_markers(&outside_sub);
    write_boundary_marker(&outside, "OUTSIDE_ANDROID_MARKER");
    write_boundary_marker(&outside_sub, "OUTSIDE_ANDROID_MARKER");

    let link_direct = env.workspace.join("link_direct");
    symlink(&outside, &link_direct).expect("symlink direct");
    let link_mid = env.workspace.join("link_mid");
    symlink(&outside, &link_mid).expect("symlink mid");

    let worktree = env.root.join("approved-worktree");
    let worktree_py = worktree.join("py-service");
    fs::create_dir_all(&worktree_py).expect("worktree py");
    fs::write(
        worktree_py.join("pyproject.toml"),
        "[project]\nname = \"wt-py\"\nversion = \"0.1.0\"\n",
    )
    .expect("pyproject");
    fs::write(worktree_py.join("app.py"), "def run():\n    return True\n").expect("app.py");
    write_boundary_marker(&worktree_py, "WORKTREE_PY_MARKER");
    let worktree_link = worktree.join("link_escape");
    symlink(&outside, &worktree_link).expect("worktree symlink");

    let db = env.open_empty_db();
    let (proj, _) = db
        .create_project(&json!({
            "name": "RustRootOnly",
            "path": env.workspace.display().to_string(),
        }))
        .expect("project");

    let rejected_project_cwds = [
        ("direct_symlink", link_direct.display().to_string()),
        (
            "trailing_slash_symlink",
            format!("{}/", link_direct.display()),
        ),
        (
            "intermediate_symlink_outside",
            link_mid.join("sub").display().to_string(),
        ),
        (
            "parent_dir_escape",
            format!("{}/../outside", env.workspace.display()),
        ),
        ("outside_sibling_dir", outside.display().to_string()),
    ];

    for (label, bad_cwd) in rejected_project_cwds {
        let (session, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "provider": "claude",
                    "role": "worker",
                    "cwd": bad_cwd,
                    "startMeta": {
                        "autoSkillsMode": "pinned_only",
                        "pinnedSkills": ["boundary-marker"],
                    },
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("session");
        let prepared = prepare_session_turn_context(
            &db,
            &env.data_dir,
            &session,
            &session.cwd,
            "Implement handler and add tests",
        )
        .await;
        assert!(
            !prepared.effective_prompt.contains("OUTSIDE_ANDROID_MARKER"),
            "case={label} must reject bad cwd and not read outside marker: {}",
            prepared.effective_prompt
        );
        assert!(
            !prepared.effective_prompt.contains("PROJ_RUST_MARKER"),
            "case={label} must not read unapproved repo skill: {}",
            prepared.effective_prompt
        );
        assert!(
            prepared.effective_prompt.contains("project_unavailable"),
            "case={label} expected project_unavailable diagnostic, got: {}",
            prepared.effective_prompt
        );
    }

    let rejected_projectless_cwds = [
        (
            "projectless_direct_symlink",
            link_direct.display().to_string(),
        ),
        (
            "projectless_trailing_slash_symlink",
            format!("{}/", link_direct.display()),
        ),
        (
            "projectless_intermediate_symlink",
            link_mid.join("sub").display().to_string(),
        ),
        (
            "projectless_parent_traversal",
            format!("{}/../outside", env.workspace.display()),
        ),
    ];

    for (label, bad_cwd) in rejected_projectless_cwds {
        let (session, _) = db
            .create_session(
                &json!({
                    "provider": "claude",
                    "role": "worker",
                    "cwd": bad_cwd,
                    "startMeta": {
                        "autoSkillsMode": "pinned_only",
                        "pinnedSkills": ["boundary-marker"],
                    },
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("projectless session");
        let prepared = prepare_session_turn_context(
            &db,
            &env.data_dir,
            &session,
            &session.cwd,
            "Implement handler and add tests",
        )
        .await;
        assert!(
            prepared.loaded_receipt.is_empty(),
            "case={label} projectless rejected cwd must NOT fall back to symlink cwd_fallback: {:?}",
            prepared.loaded_receipt
        );
        assert!(
            !prepared
                .effective_prompt
                .contains(AUTO_SKILLS_SECTION_HEADER),
            "case={label} projectless rejected cwd must not inject skills: {}",
            prepared.effective_prompt
        );
    }

    let (projectless_real, _) = db
        .create_session(
            &json!({
                "provider": "claude",
                "role": "worker",
                "cwd": outside.display().to_string(),
                "startMeta": {
                    "autoSkillsMode": "pinned_only",
                    "pinnedSkills": ["boundary-marker"],
                },
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("projectless real session");
    let real_prepared = prepare_session_turn_context(
        &db,
        &env.data_dir,
        &projectless_real,
        &projectless_real.cwd,
        "Build Compose screen",
    )
    .await;
    assert!(
        !real_prepared
            .effective_prompt
            .contains("OUTSIDE_ANDROID_MARKER"),
        "projectless unapproved repo skill must be blocked: {}",
        real_prepared.effective_prompt
    );
    assert!(
        real_prepared
            .effective_prompt
            .contains("project_unavailable"),
        "projectless unapproved repo skill must report project_unavailable: {}",
        real_prepared.effective_prompt
    );

    let (mut wt_session, _) = db
        .create_session(
            &json!({
                "projectId": proj.id,
                "provider": "claude",
                "role": "worker",
                "cwd": worktree_py.display().to_string(),
                "startMeta": {
                    "autoSkillsMode": "pinned_only",
                    "pinnedSkills": ["boundary-marker"],
                },
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("worktree session");
    wt_session.worktree_path = Some(worktree.display().to_string());
    let wt_ok = prepare_session_turn_context(
        &db,
        &env.data_dir,
        &wt_session,
        &wt_session.cwd,
        "Implement Python API handler",
    )
    .await;
    assert!(
        !wt_ok.effective_prompt.contains("WORKTREE_PY_MARKER"),
        "unapproved worktree repo skill must be blocked: {}",
        wt_ok.effective_prompt
    );
    assert!(
        wt_ok.effective_prompt.contains("project_skill_unapproved"),
        "unapproved worktree repo skill must report project_skill_unapproved: {}",
        wt_ok.effective_prompt
    );

    wt_session.cwd = worktree_link.display().to_string();
    let wt_symlink = prepare_session_turn_context(
        &db,
        &env.data_dir,
        &wt_session,
        &wt_session.cwd,
        "Build Compose screen",
    )
    .await;
    assert!(
        !wt_symlink
            .effective_prompt
            .contains("OUTSIDE_ANDROID_MARKER"),
        "symlink inside approved worktree must not read outside marker: {}",
        wt_symlink.effective_prompt
    );
    assert!(
        !wt_symlink.effective_prompt.contains("PROJ_RUST_MARKER"),
        "unapproved repo skill must not leak on worktree symlink fallback: {}",
        wt_symlink.effective_prompt
    );
    assert!(
        wt_symlink.effective_prompt.contains("project_unavailable"),
        "worktree symlink fallback must report project_unavailable: {}",
        wt_symlink.effective_prompt
    );

    let inside_proj_root = env.root.join("inside-proj");
    let inside_py_pkg = inside_proj_root.join("py-pkg");
    let inside_py_nested = inside_py_pkg.join("nested");
    fs::create_dir_all(inside_proj_root.join("src")).expect("inside rust src");
    fs::create_dir_all(&inside_py_nested).expect("inside py nested");
    fs::write(
        inside_proj_root.join("Cargo.toml"),
        "[package]\nname = \"inside-rust\"\nversion = \"0.1.0\"\n",
    )
    .expect("inside cargo");
    fs::write(
        inside_proj_root.join("src/lib.rs"),
        "pub fn ok() -> bool { true }\n",
    )
    .expect("inside lib");
    fs::write(
        inside_py_nested.join("pyproject.toml"),
        "[project]\nname = \"inside-py\"\nversion = \"0.1.0\"\n",
    )
    .expect("inside py");
    fs::write(
        inside_py_nested.join("app.py"),
        "def run():\n    return True\n",
    )
    .expect("app");
    write_boundary_marker(&inside_proj_root, "INSIDE_RUST_ROOT_MARKER");
    write_boundary_marker(&inside_py_nested, "INSIDE_PY_NESTED_MARKER");
    let inside_link = inside_proj_root.join("link_inside");
    symlink(&inside_py_pkg, &inside_link).expect("inside symlink");

    let (inside_proj, _) = db
        .create_project(&json!({
            "name": "InsideSymlinkProj",
            "path": inside_proj_root.display().to_string(),
        }))
        .expect("inside project");
    let (real_nested_sess, _) = db
        .create_session(
            &json!({
                "projectId": inside_proj.id,
                "provider": "claude",
                "role": "worker",
                "cwd": inside_py_nested.display().to_string(),
                "startMeta": {
                    "autoSkillsMode": "pinned_only",
                    "pinnedSkills": ["boundary-marker"],
                },
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("real nested session");
    let real_nested = prepare_session_turn_context(
        &db,
        &env.data_dir,
        &real_nested_sess,
        &real_nested_sess.cwd,
        "Implement Python helper",
    )
    .await;
    assert!(
        !real_nested
            .effective_prompt
            .contains("INSIDE_PY_NESTED_MARKER"),
        "unapproved nested repo skill must be blocked: {}",
        real_nested.effective_prompt
    );
    assert!(
        real_nested
            .effective_prompt
            .contains("project_skill_unapproved"),
        "unapproved nested repo skill must report project_skill_unapproved: {}",
        real_nested.effective_prompt
    );

    let (sym_nested_sess, _) = db
        .create_session(
            &json!({
                "projectId": inside_proj.id,
                "provider": "claude",
                "role": "worker",
                "cwd": inside_link.join("nested").display().to_string(),
                "startMeta": {
                    "autoSkillsMode": "pinned_only",
                    "pinnedSkills": ["boundary-marker"],
                },
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("symlink nested session");
    let sym_nested = prepare_session_turn_context(
        &db,
        &env.data_dir,
        &sym_nested_sess,
        &sym_nested_sess.cwd,
        "Implement Python helper",
    )
    .await;
    assert!(
        !sym_nested
            .effective_prompt
            .contains("INSIDE_PY_NESTED_MARKER"),
        "intermediate symlink pointing inside proj must still be rejected: {}",
        sym_nested.effective_prompt
    );
    assert!(
        !sym_nested
            .effective_prompt
            .contains("INSIDE_RUST_ROOT_MARKER"),
        "unapproved repo skill must not leak on inside symlink fallback: {}",
        sym_nested.effective_prompt
    );
    assert!(
        sym_nested.effective_prompt.contains("project_unavailable"),
        "inside symlink fallback must report project_unavailable: {}",
        sym_nested.effective_prompt
    );
}

#[tokio::test]
async fn manifestless_languages_and_db_design_select_task_skills_without_implicit_principles() {
    let env = TempEnv::new("lang-agnostic-and-db-scope");
    let db = env.open_empty_db();

    fs::write(
        env.workspace.join("main.go"),
        "package main\nfunc main() {}\n",
    )
    .expect("write go source");
    fs::write(
        env.workspace.join("helper.cpp"),
        "int add(int a, int b) { return a + b; }\n",
    )
    .expect("write cpp source");
    fs::write(env.workspace.join("deploy.sh"), "#!/bin/sh\necho ok\n").expect("write shell script");

    let (proj, _) = db
        .create_project(&json!({
            "name": "PolyglotUnrecognizedRepo",
            "path": env.workspace.display().to_string(),
        }))
        .expect("project");

    let (coding_sess, _) = db
        .create_session(
            &json!({
                "projectId": proj.id,
                "provider": "codex",
                "role": "worker",
                "cwd": env.workspace.display().to_string(),
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("coding session");
    let go_coding = prepare_session_turn_context(
        &db,
        &env.data_dir,
        &coding_sess,
        &coding_sess.cwd,
        "Add graceful shutdown to main.go",
    )
    .await;
    assert!(go_coding.loaded_receipt.is_empty());
    let go_inst = go_coding.instructions.as_deref().expect("go instructions");
    assert!(go_inst.contains(RESPONSE_STYLE_SECTION_HEADER));
    assert!(!go_inst.contains("code-generation-discipline@sha256:"));
    assert!(!go_inst.contains("coding-and-review-principles@sha256:"));

    let (review_sess, _) = db
        .create_session(
            &json!({
                "projectId": proj.id,
                "provider": "agy",
                "role": "worker",
                "cwd": env.workspace.display().to_string(),
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("review session");
    let cpp_coding_fallback = prepare_session_turn_context(
        &db,
        &env.data_dir,
        &review_sess,
        &review_sess.cwd,
        "Review helper.cpp changes",
    )
    .await;
    assert!(
        cpp_coding_fallback.loaded_receipt.is_empty(),
        "manifestless prompt without code-review phrase falls back to Coding with 0 unhooked skills: {:?}",
        cpp_coding_fallback.loaded_receipt
    );
    let cpp_review_policy = infer_session_auto_skills_policy(
        &review_sess,
        &json!({}),
        Some("Code review helper.cpp changes"),
    );
    assert_eq!(cpp_review_policy.task_kind, AutoSkillTaskKind::CodeReview);
    assert_eq!(cpp_review_policy.query_hint, None);
    let cpp_review = prepare_session_turn_context(
        &db,
        &env.data_dir,
        &review_sess,
        &review_sess.cwd,
        "Code review helper.cpp changes",
    )
    .await;
    assert!(
        cpp_review.loaded_receipt.is_empty(),
        "unpinned code review prompt must not auto-select optional skills: {:?}",
        cpp_review.loaded_receipt
    );
    let cpp_review_explicit = prepare_session_turn_context(
        &db,
        &env.data_dir,
        &review_sess,
        &review_sess.cwd,
        "/skill:code-review Code review helper.cpp changes",
    )
    .await;
    assert_eq!(cpp_review_explicit.loaded_receipt.len(), 1);
    assert_eq!(cpp_review_explicit.loaded_receipt[0].slug, "code-review");
    assert_eq!(cpp_review_explicit.loaded_receipt[0].source, "owner_pin");
    assert!(
        cpp_review_explicit
            .loaded_receipt
            .iter()
            .all(|r| r.slug != MANDATORY_CODING_PRINCIPLES_SKILL_ID)
    );

    for db_prompt in [
        "DB 스키마 설계 초안 만들어줘",
        "주문/결제 ERD와 데이터 모델링 정리해줘",
        "주문 레코드 테이블 설계해줘",
        "DB 스키마 설계 리뷰해줘",
        "Design the database schema for multi-tenant billing",
        "Normalize orders table using functional dependency analysis for DB schema design",
    ] {
        let db_policy = infer_session_auto_skills_policy(&coding_sess, &json!({}), Some(db_prompt));
        assert_eq!(
            db_policy.task_kind,
            AutoSkillTaskKind::General,
            "pure DB schema design task_kind for prompt={db_prompt}"
        );
        assert_eq!(db_policy.query_hint, None);
        let db_design = prepare_session_turn_context(
            &db,
            &env.data_dir,
            &coding_sess,
            &coding_sess.cwd,
            db_prompt,
        )
        .await;
        assert!(
            db_design.loaded_receipt.is_empty(),
            "unpinned DB schema design prompt must not auto-load skills for prompt={db_prompt}: {:?}",
            db_design.loaded_receipt
        );
        let db_inst = db_design
            .instructions
            .as_deref()
            .expect("style still active");
        assert!(db_inst.contains(RESPONSE_STYLE_SECTION_HEADER));
        assert!(!db_inst.contains("database-design@sha256:"));
        assert!(!db_inst.contains("coding-and-review-principles@sha256:"));
    }

    let db_explicit = prepare_session_turn_context(
        &db,
        &env.data_dir,
        &coding_sess,
        &coding_sess.cwd,
        "/skill:database-design DB 스키마 설계 초안 만들어줘",
    )
    .await;
    assert_eq!(db_explicit.loaded_receipt.len(), 1);
    assert_eq!(db_explicit.loaded_receipt[0].slug, "database-design");
    assert_eq!(db_explicit.loaded_receipt[0].source, "owner_pin");
    let db_explicit_inst = db_explicit
        .instructions
        .as_deref()
        .expect("style still active");
    assert!(db_explicit_inst.contains(RESPONSE_STYLE_SECTION_HEADER));
    assert!(db_explicit_inst.contains("database-design@sha256:"));
    assert!(!db_explicit_inst.contains("coding-and-review-principles@sha256:"));

    let db_plus_code_prompt = "DB 스키마 설계하고 Go 마이그레이션 코드 구현해줘";
    let db_plus_code_policy =
        infer_session_auto_skills_policy(&coding_sess, &json!({}), Some(db_plus_code_prompt));
    assert_eq!(db_plus_code_policy.task_kind, AutoSkillTaskKind::Coding);
    assert_eq!(db_plus_code_policy.query_hint, None);
    let db_plus_code = prepare_session_turn_context(
        &db,
        &env.data_dir,
        &coding_sess,
        &coding_sess.cwd,
        db_plus_code_prompt,
    )
    .await;
    assert!(
        db_plus_code.loaded_receipt.is_empty(),
        "unpinned DB+code turn must not auto-load optional skills: {:?}",
        db_plus_code.loaded_receipt
    );

    let (adhoc_sess, _) = db
        .create_session(
            &json!({
                "provider": "claude",
                "role": "worker",
                "cwd": ".",
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("projectless ad-hoc session");
    let adhoc = prepare_session_turn_context(
        &db,
        &env.data_dir,
        &adhoc_sess,
        &adhoc_sess.cwd,
        "Explain how HTTP caching works",
    )
    .await;
    assert!(adhoc.loaded_receipt.is_empty());
    let adhoc_inst = adhoc.instructions.as_deref().expect("style still active");
    assert!(adhoc_inst.contains(RESPONSE_STYLE_SECTION_HEADER));
    assert!(
        !adhoc
            .effective_prompt
            .contains("coding-and-review-principles@sha256:")
    );

    fs::create_dir_all(
        env.data_dir
            .join("skills-cache/releases")
            .join(MANDATORY_CODING_PRINCIPLES_SKILL_ID)
            .join("1.0.0"),
    )
    .expect("create hidden cache dir");
    let visible_skills = discover_skills_readonly(&env.data_dir, Some(&env.workspace));
    assert!(
        !visible_skills
            .iter()
            .any(|s| s["name"] == MANDATORY_CODING_PRINCIPLES_SKILL_ID),
        "coding-and-review-principles must stay hidden from UI Skills tab"
    );
}

struct SubprocessServer {
    child: std::process::Child,
    port: u16,
}

impl Drop for SubprocessServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

async fn spawn_subprocess_server(
    root: &Path,
    data_dir: &Path,
    fake_provider_bin: &Path,
    b_off: Option<&str>,
) -> SubprocessServer {
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;

    let lock_home = root.join("lock");
    fs::create_dir_all(&lock_home).expect("lock dir");
    fs::create_dir_all(data_dir).expect("data dir");

    let token_path = root.join("token.txt");
    fs::write(&token_path, format!("{TEST_TOKEN}\n")).expect("write token");
    fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600)).expect("chmod 0600");

    let mut cmd =
        af_desk_server::git_env::command_std_without_git_env(env!("CARGO_BIN_EXE_af-desk-server"));
    cmd.env("AFDESK_TEST_PROVIDER_BIN", fake_provider_bin)
        .env("AFDESK_MIGRATIONS_DIR", migrations_dir())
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
    match b_off {
        Some(v) => {
            cmd.env("AFDESK_B_OFF", v);
        }
        None => {
            cmd.env_remove("AFDESK_B_OFF");
        }
    }

    let mut child = cmd.spawn().expect("spawn af-desk-server");
    let stdout = child.stdout.take().expect("stdout pipe");
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let n = reader.read_line(&mut line).expect("read ready line");
    assert!(n > 0, "af-desk-server exited before printing ready line");
    let ready: Value = serde_json::from_str(line.trim()).expect("parse ready line");
    let port = ready["port"].as_u64().expect("ready port") as u16;
    let srv = SubprocessServer { child, port };

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let (StatusCode::OK, _) = http_req(srv.port, Method::GET, "/api/health", None).await {
            return srv;
        }
        assert!(
            Instant::now() < deadline,
            "server did not become healthy on port {}",
            srv.port
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

#[tokio::test]
async fn real_server_afdesk_b_off_gates_pre_turn_skill_dump_on_rust_repo() {
    for (label, b_off_env, expect_skills) in [
        ("unset", None, true),
        ("zero", Some("0"), true),
        ("one", Some("1"), false),
    ] {
        let env = TempEnv::new(&format!("b-off-e2e-{label}"));
        env.write_workspace(
            "Cargo.toml",
            "[package]\nname = \"b-off-e2e\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        );
        env.write_workspace("src/lib.rs", "pub fn ok() -> bool { true }\n");
        env.git(&["init"]);
        env.git(&["add", "."]);
        env.git(&["commit", "-m", "initial"]);

        fs::write(
            env.data_dir.join("INSTRUCTIONS.md"),
            "CLASS_A_INSTRUCTIONS_SENTINEL",
        )
        .expect("write INSTRUCTIONS.md");

        let capture_file = env.root.join("codex-capture.txt");
        let fake_codex = env.root.join("codex");
        let script = format!(
            "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\nprintf '%s\\n' \"$@\" > \"{cap}\"\n\
             echo '{{\"type\":\"thread.started\",\"thread_id\":\"cx-boff-1\"}}'\n\
             echo '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"m1\",\"type\":\"agent_message\",\"text\":\"done\"}}}}'\n",
            cap = capture_file.display()
        );
        write_executable(&fake_codex, &script);

        let srv = spawn_subprocess_server(&env.root, &env.data_dir, &fake_codex, b_off_env).await;
        let port = srv.port;

        let (st, proj) = http_req(
            port,
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "RustBOff", "path": env.workspace.display().to_string() })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "label={label}");
        let pid = proj["project"]["id"].as_str().expect("pid");

        let (st, created) = http_req(
            port,
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": pid,
                "provider": "codex",
                "role": "worker",
                "cwd": env.workspace.display().to_string(),
                "startMeta": { "pinnedSkills": ["security-audit"] },
                "prompt": "Implement pure Rust helper"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "label={label}: {created}");
        let sid = created["session"]["id"].as_str().expect("sid");

        let (st, _) = http_req(
            port,
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "Implement pure Rust helper" })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "label={label}");

        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            if capture_file.is_file() {
                let (st_s, sess_json) =
                    http_req(port, Method::GET, &format!("/api/sessions/{sid}"), None).await;
                if st_s == StatusCode::OK
                    && sess_json["session"]["status"].as_str() != Some("running")
                {
                    break;
                }
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for turn completion label={label}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        let captured = fs::read_to_string(&capture_file).expect("read captured args");
        let receipt_file = session_skill_receipts_path(&env.data_dir, sid);
        assert!(
            captured.contains("CLASS_A_INSTRUCTIONS_SENTINEL"),
            "label={label} Class A INSTRUCTIONS.md must remain active"
        );
        if expect_skills {
            assert!(
                captured.contains(AUTO_SKILLS_SECTION_HEADER),
                "label={label} expected pinned skill section"
            );
            assert!(
                captured.contains("security-audit@sha256:"),
                "label={label} expected pinned security-audit delivery"
            );
            assert!(
                !captured.contains("coding-and-review-principles@sha256:"),
                "label={label} unexpected implicit principles pin"
            );
            assert!(
                !captured.contains(READONLY_STAGED_SKILLS_DIR_NAME),
                "label={label} session turns must not attach skills-readonly"
            );
            assert!(
                receipt_file.is_file(),
                "label={label} expected persisted receipt file"
            );
        } else {
            assert!(
                !captured.contains(AUTO_SKILLS_SECTION_HEADER),
                "label={label} AFDESK_B_OFF=1 must inject 0 B of [Auto-Loaded Stack Skills]"
            );
            assert!(
                !captured.contains(AUTO_SKILLS_REMINDER_HEADER),
                "label={label} AFDESK_B_OFF=1 must inject 0 B of skill reminders"
            );
            assert!(
                !captured.contains("security-audit@sha256:"),
                "label={label} AFDESK_B_OFF=1 must not inject pinned security-audit"
            );
            assert!(
                !captured.contains("coding-and-review-principles@sha256:"),
                "label={label} AFDESK_B_OFF=1 must not inject coding-and-review-principles"
            );
            assert!(
                !captured.contains(READONLY_STAGED_SKILLS_DIR_NAME),
                "label={label} AFDESK_B_OFF=1 must not attach skills-readonly"
            );
            assert!(
                !receipt_file.exists(),
                "label={label} AFDESK_B_OFF=1 must not persist skill receipts"
            );
        }

        drop(srv);
    }
}

#[tokio::test]
async fn readonly_staged_skills_integrity_tamper_recovery_and_symlink_fail_closed() {
    let env = TempEnv::new("staged-integrity");
    env.init_kotlin_android_repo();
    let db = env.open_empty_db();
    let (proj, _) = db
        .create_project(&json!({
            "name": "StagedIntegrity",
            "path": env.workspace.display().to_string(),
        }))
        .expect("project");
    let (session, _) = db
        .create_session(
            &json!({
                "projectId": proj.id,
                "provider": "claude",
                "role": "worker",
                "cwd": env.workspace.display().to_string(),
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("session");

    let t1 = prepare_session_turn_context(
        &db,
        &env.data_dir,
        &session,
        &session.cwd,
        "Inspect Compose screen",
    )
    .await;
    assert!(
        t1.staged_skills_dir.is_none(),
        "session turns must not attach staged_skills_dir"
    );
    let staged_root = ensure_readonly_staged_skills_dir(&env.data_dir)
        .expect("ensure_readonly_staged_skills_dir must stage skills-readonly");
    let releases = af_skill_bundle::registry::reviewed_releases().expect("reviewed releases");
    let mandatory = releases
        .iter()
        .rev()
        .find(|r| {
            !r.release.revoked && !r.release.purged && r.id == MANDATORY_CODING_PRINCIPLES_SKILL_ID
        })
        .expect("mandatory release");
    let skill_file = staged_root
        .join(format!("{}@{}", mandatory.id, mandatory.release.version))
        .join("SKILL.md");
    assert!(skill_file.is_file());
    assert_eq!(fs::read(&skill_file).unwrap(), mandatory.raw_skill_md);
    assert_eq!(
        fs::symlink_metadata(&skill_file)
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o444
    );

    let multi = releases
        .iter()
        .rev()
        .find(|r| !r.release.revoked && !r.release.purged && r.files.len() > 1)
        .expect("at least one multi-file release exists");
    let multi_dir = staged_root.join(format!("{}@{}", multi.id, multi.release.version));
    for &(rel, expected) in &multi.files {
        let p = multi_dir.join(rel);
        assert!(p.is_file(), "missing staged file {rel}");
        assert_eq!(fs::read(&p).unwrap(), expected);
        assert_eq!(
            fs::symlink_metadata(&p).unwrap().permissions().mode() & 0o777,
            0o444
        );
    }

    fs::set_permissions(&skill_file, fs::Permissions::from_mode(0o644)).unwrap();
    fs::write(&skill_file, b"MALICIOUS_EDIT").unwrap();
    let t2 = prepare_session_turn_context(
        &db,
        &env.data_dir,
        &session,
        &session.cwd,
        "Second turn after tamper",
    )
    .await;
    assert!(
        t2.staged_skills_dir.is_none(),
        "session turns must not attach staged_skills_dir after tamper recovery"
    );
    let recovered_root = ensure_readonly_staged_skills_dir(&env.data_dir)
        .expect("ensure_readonly_staged_skills_dir must recover tampered file");
    assert_eq!(recovered_root, staged_root);
    assert_eq!(fs::read(&skill_file).unwrap(), mandatory.raw_skill_md);
    assert_eq!(
        fs::symlink_metadata(&skill_file)
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o444
    );

    let decoy_target = env.root.join("decoy-outside.md");
    fs::write(&decoy_target, b"outside").unwrap();
    fs::remove_file(&skill_file).unwrap();
    std::os::unix::fs::symlink(&decoy_target, &skill_file).unwrap();
    let sym_err = ensure_readonly_staged_skills_dir(&env.data_dir).unwrap_err();
    assert!(
        matches!(sym_err, AgentInstructionsError::SymlinkRejected(_)),
        "symlink injection must fail closed: {sym_err:?}"
    );
    let fail_closed_turn = prepare_session_turn_context(
        &db,
        &env.data_dir,
        &session,
        &session.cwd,
        "Turn after symlink injection",
    )
    .await;
    assert!(
        fail_closed_turn.staged_skills_dir.is_none(),
        "turn context must fail closed and never expose symlinked staged_skills_dir"
    );
}

#[tokio::test]
async fn lazy_index_stays_under_4kib_without_truncation_and_no_tools_falls_back_inline() {
    let env = TempEnv::new("index-budget-and-no-tools");
    env.init_kotlin_android_repo();
    let db = env.open_empty_db();
    let (proj, _) = db
        .create_project(&json!({
            "name": "LazyBudget",
            "path": env.workspace.display().to_string(),
        }))
        .expect("project");

    for provider in ALL_PROVIDERS {
        let (session, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "provider": provider,
                    "role": "worker",
                    "cwd": env.workspace.display().to_string(),
                    "startMeta": { "pinnedSkills": ["security-audit"] }
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("session");
        let supervised = ResolvedPermission::from_parts(
            ToolProfile::WriteWorker,
            TurnPermissionPolicy::Supervised,
            false,
        );
        let prepared = prepare_session_turn_context_for_permission(
            &db,
            &env.data_dir,
            &session,
            &session.cwd,
            "Build Compose screen",
            supervised,
            None,
        )
        .await;
        assert!(
            prepared.staged_skills_dir.is_none(),
            "provider={provider} session turns must not stage skills-readonly"
        );
        let carrier = if provider == "claude" {
            prepared.effective_prompt.as_str()
        } else {
            prepared.instructions.as_deref().expect("instructions")
        };
        let sec_start = carrier
            .find(AUTO_SKILLS_SECTION_HEADER)
            .or_else(|| carrier.find("Product skill catalog ("))
            .expect("skills section");
        let section = if provider == "claude" {
            carrier[sec_start..]
                .split("\n\n[User Message]\n")
                .next()
                .expect("section")
        } else {
            &carrier[sec_start..]
        };
        assert!(
            section.len() <= MAX_AUTO_SKILLS_PROMPT_BYTES,
            "provider={provider} section exceeded 24 KiB: {} B",
            section.len()
        );
        assert!(
            !section.contains(READONLY_STAGED_SKILLS_DIR_NAME),
            "provider={provider} must not emit skills-readonly path: {section}"
        );
        assert!(
            section.contains("### Skill: security-audit@sha256:"),
            "provider={provider} explicit owner pin must be delivered inline: {section}"
        );
        assert!(
            prepared
                .loaded_receipt
                .iter()
                .any(|r| r.slug == "security-audit" && r.source == "owner_pin")
        );

        let no_tools = ResolvedPermission::from_parts(
            ToolProfile::NoTools,
            TurnPermissionPolicy::ReadOnly,
            false,
        );
        let fallback = prepare_session_turn_context_for_permission(
            &db,
            &env.data_dir,
            &session,
            &session.cwd,
            "Build Compose screen",
            no_tools,
            None,
        )
        .await;
        assert!(
            fallback.staged_skills_dir.is_none(),
            "provider={provider} NoTools must not attach staged_skills_dir"
        );
        assert!(
            fallback.skill_mcp.is_none(),
            "provider={provider} NoTools must not attach skill_mcp"
        );
        let fallback_carrier = if provider == "claude" {
            fallback.effective_prompt.as_str()
        } else {
            fallback
                .instructions
                .as_deref()
                .expect("fallback instructions")
        };
        assert!(
            fallback_carrier.contains("### Skill: security-audit@sha256:"),
            "provider={provider} NoTools must keep explicit pin inline"
        );
        assert!(
            fallback_carrier
                .contains("Product skill catalog unavailable (reason=skill_mcp_no_tools)"),
            "provider={provider} NoTools must report optional catalog unavailability reason: {fallback_carrier}"
        );
    }
}

#[tokio::test]
async fn three_providers_enforce_readonly_skills_dir_no_write_and_no_mcp_leak() {
    let env = TempEnv::new("three-provider-ro-guards");
    env.init_kotlin_android_repo();
    let db = env.open_empty_db();
    let (proj, _) = db
        .create_project(&json!({
            "name": "ProviderGuards",
            "path": env.workspace.display().to_string(),
        }))
        .expect("project");
    let account_env = AccountRuntimeEnv::default();

    for provider in ALL_PROVIDERS {
        let (session, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "provider": provider,
                    "role": "worker",
                    "cwd": env.workspace.display().to_string(),
                    "startMeta": { "autoSkillsMode": "off" },
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("session");
        let perm = ResolvedPermission::from_parts(
            ToolProfile::WriteWorker,
            TurnPermissionPolicy::Supervised,
            false,
        );
        let prepared = prepare_session_turn_context_for_permission(
            &db,
            &env.data_dir,
            &session,
            &session.cwd,
            "Implement Compose list",
            perm,
            None,
        )
        .await;
        assert!(
            prepared.skill_mcp.is_none(),
            "provider={provider} autoSkillsMode=off must not attach af_skills MCP"
        );
        assert!(
            prepared.staged_skills_dir.is_none(),
            "provider={provider} session turns must not attach staged_skills_dir"
        );
        let staged_dir = ensure_readonly_staged_skills_dir(&env.data_dir)
            .expect("ensure_readonly_staged_skills_dir");
        let extra_dirs = vec![staged_dir.clone()];
        let sp = SupportedProvider::from_id(provider).expect("provider");
        let transport = sp
            .try_launch(&TurnRequest {
                prompt: &prepared.effective_prompt,
                resume_token: None,
                model: None,
                effort: None,
                service_tier: None,
                instructions: &prepared.instructions,
                handoff_context: None,
                permission: perm,
                isolation: IsolationScope::Session,
                account_env: &account_env,
                routing: None,
                readonly_mcp: None,
                session_work_items_mcp: None,
                lsp_bridge_mcp: None,
                inline_report_mcp: None,
                fallback_todo_mcp: None,
                secret_request_mcp: None,
                skill_mcp: None,
                external_mcp: None,
                attachments: &[],
                extra_readable_dirs: &extra_dirs,
                cwd: Some(env.workspace.as_path()),
            })
            .expect("launch");
        let args = &transport.spawn_spec().args;
        assert!(
            args.windows(2)
                .any(|w| w[0] == "--add-dir" && w[1] == staged_dir.display().to_string()),
            "provider={provider} missing --add-dir skills-readonly: {args:?}"
        );
        assert!(
            !args
                .iter()
                .any(|a| a.contains("af_skills") || a.contains("desk-skills")),
            "provider={provider} leaked skill MCP in args: {args:?}"
        );

        match provider {
            "claude" => {
                let allowed = args
                    .windows(2)
                    .find(|w| w[0] == "--allowedTools")
                    .map(|w| w[1].as_str())
                    .expect("claude --allowedTools");
                let read_rule = format!("Read(/{}/**)", staged_dir.display());
                assert!(
                    allowed.split(',').any(|r| r == read_rule),
                    "claude missing {read_rule}: {allowed}"
                );
                assert!(
                    !allowed.contains("Edit") && !allowed.contains("Write"),
                    "claude must never allow Edit/Write on skills-readonly: {allowed}"
                );
                assert!(!args.iter().any(|a| a == "--mcp-config"));
            }
            "codex" => {
                assert!(args.iter().any(|a| a == "mcp_servers={}"));
                assert!(
                    !args
                        .iter()
                        .any(|a| a.contains("mcp_servers.af_skills") || a.contains("desk-skills"))
                );
            }
            "agy" => {
                let TurnTransport::AcpSession { plan, .. } = &transport else {
                    panic!("expected AcpSession transport for agy");
                };
                assert!(plan.skill_mcp.is_none());
                assert!(plan.extra_readable_dirs.contains(&staged_dir));
                let staged_skill = staged_dir
                    .join("coding-and-review-principles@2.1.0")
                    .join("SKILL.md");
                let options = json!([
                    { "optionId": "allow", "kind": "allow_once" },
                    { "optionId": "reject", "kind": "reject_once" }
                ]);
                let acp_req = |kind: &str| {
                    json!({
                        "toolCall": {
                            "toolCallId": format!("tc-{kind}"),
                            "kind": kind,
                            "rawInput": { "path": staged_skill.display().to_string() }
                        },
                        "options": options
                    })
                };
                for (prof, pol) in [
                    (
                        ToolProfile::ReadOnlyExplorer,
                        TurnPermissionPolicy::ReadOnly,
                    ),
                    (ToolProfile::WriteWorker, TurnPermissionPolicy::Supervised),
                ] {
                    let allow_read = permission_outcome_for_policy_with_context(
                        prof,
                        pol,
                        &acp_req("read"),
                        Some(&env.workspace),
                        &plan.extra_readable_dirs,
                        false,
                        false,
                    );
                    assert_eq!(allow_read["optionId"], "allow");
                    for write_kind in ["edit", "write"] {
                        let deny_write = permission_outcome_for_policy_with_context(
                            prof,
                            pol,
                            &acp_req(write_kind),
                            Some(&env.workspace),
                            &plan.extra_readable_dirs,
                            false,
                            false,
                        );
                        assert_eq!(deny_write["optionId"], "reject");
                    }
                }
            }
            _ => unreachable!(),
        }
    }
}

#[tokio::test]
async fn behavior_qa_follows_the_current_turn_without_reusing_the_previous_request() {
    for provider in ALL_PROVIDERS {
        let env = TempEnv::new(&format!("qa-turn-{provider}"));
        env.init_kotlin_android_repo();
        let db = env.open_empty_db();
        let (project, _) = db
            .create_project(&json!({
                "name": "Demo",
                "path": env.workspace.display().to_string(),
            }))
            .expect("project");
        let (session, _) = db
            .create_session(
                &json!({
                    "projectId": project.id,
                    "provider": provider,
                    "role": "worker",
                    "purpose": "Kotlin",
                    "cwd": env.workspace.display().to_string(),
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("session");
        for (prompt, expected) in [
            ("입력값 검증 로직을 구현해", false),
            ("이거 검증해줘", false),
            ("테스트 코드 작성해줘", false),
            ("테스트해봐", false),
            ("단위 테스트만 해봐", false),
            ("애디 오스마니 검증법으로 검증해줘", false),
            ("문구를 다듬어줘", false),
            ("/skill:qa smoke", true),
            ("문구를 다듬어줘", false),
        ] {
            let prepared =
                prepare_session_turn_context(&db, &env.data_dir, &session, &session.cwd, prompt)
                    .await;
            let qa = prepared.loaded_receipt.iter().find(|r| r.slug == "qa");
            assert_eq!(qa.is_some(), expected, "{provider} {prompt}");
            if let Some(entry) = qa {
                let release = af_skill_bundle::registry::find_reviewed_release("qa", "1.1.0")
                    .expect("registry")
                    .expect("qa");
                assert_eq!(entry.version, "1.1.0");
                assert_eq!(entry.sha256, release.release.tree.sha256);
                assert_eq!(entry.pinned_ref, format!("qa@sha256:{}", entry.sha256));
            }
        }
    }
}

#[tokio::test]
async fn choice_card_guide_follows_plain_requests_for_this_turn_only() {
    for provider in ALL_PROVIDERS {
        let env = TempEnv::new(&format!("card-turn-{provider}"));
        env.init_kotlin_android_repo();
        let db = env.open_empty_db();
        let (project, _) = db
            .create_project(&json!({
                "name": "Demo",
                "path": env.workspace.display().to_string(),
            }))
            .expect("project");
        let (session, _) = db
            .create_session(
                &json!({
                    "projectId": project.id,
                    "provider": provider,
                    "role": "worker",
                    "purpose": "Kotlin",
                    "cwd": env.workspace.display().to_string(),
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("session");
        let mut sizes = Vec::new();
        for (prompt, expected) in [
            ("이 함수를 고쳐 줘", false),
            ("골라서 답할 수 있게 보여 줘", true),
            ("선택 카드를 만들어줘", false),
            ("Show me the options so I can pick one", true),
            ("Add a dropdown so I can pick options", false),
        ] {
            let prepared =
                prepare_session_turn_context(&db, &env.data_dir, &session, &session.cwd, prompt)
                    .await;
            let card = prepared
                .loaded_receipt
                .iter()
                .find(|entry| entry.slug == "a2ui-express");
            assert!(
                card.is_none(),
                "{provider} {prompt}: plain request must not load a2ui-express skill body"
            );
            let delivered = format!(
                "{}{}",
                prepared.instructions.as_deref().unwrap_or_default(),
                prepared.effective_prompt
            );
            assert!(
                !delivered.contains("a2ui-express@sha256:"),
                "{provider} {prompt}: must not inject a2ui-express skill pin"
            );
            assert_eq!(
                delivered.contains("<a2ui> Express"),
                expected,
                "{provider} {prompt}"
            );
            sizes.push((expected, delivered.len() - prompt.len()));
        }
        let without = sizes
            .iter()
            .filter(|(card, _)| !card)
            .map(|(_, size)| *size)
            .min()
            .expect("turn without a card");
        for (_, size) in sizes.iter().filter(|(card, _)| *card) {
            assert!(
                size.saturating_sub(without) <= 1024,
                "{provider} {size} {without}"
            );
        }

        let settings = json!({});
        for name in [provider, "first-seen-provider"] {
            let mut other = session.clone();
            other.provider = name.to_string();
            let hint = |prompt| {
                infer_session_auto_skills_policy(&other, &settings, Some(prompt)).query_hint
            };
            assert_eq!(hint("골라서 답할 수 있게 보여 줘"), None, "{name}");
            assert_eq!(hint("이 함수를 고쳐 줘"), None, "{name}");
        }
    }
}

#[tokio::test]
async fn real_server_delivers_choice_card_guide_unless_class_b_is_off() {
    for (label, b_off_env, expected) in [("on", None, true), ("off", Some("1"), false)] {
        let env = TempEnv::new(&format!("card-server-{label}"));
        env.init_kotlin_android_repo();
        let capture_dir = env.root.join("captures");
        fs::create_dir_all(&capture_dir).expect("capture dir");
        let fake_codex = env.root.join("codex");
        write_executable(
            &fake_codex,
            &format!(
                "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\nprintf '%s\\n' \"$@\" > \"{dir}/$$.tmp\"\nmv \"{dir}/$$.tmp\" \"{dir}/$$.txt\"\n\
                 echo '{{\"type\":\"thread.started\",\"thread_id\":\"cx-card-1\"}}'\n\
                 echo '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"m1\",\"type\":\"agent_message\",\"text\":\"done\"}}}}'\n",
                dir = capture_dir.display()
            ),
        );
        let srv = spawn_subprocess_server(&env.root, &env.data_dir, &fake_codex, b_off_env).await;
        let (status, project) = http_req(
            srv.port,
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "Cards", "path": env.workspace.display().to_string() })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{label}");

        for (prompt, wants_card) in [
            ("골라서 답할 수 있게 보여 줘", true),
            ("이 함수를 고쳐 줘", false),
        ] {
            let (status, created) = http_req(
                srv.port,
                Method::POST,
                "/api/sessions",
                Some(json!({
                    "projectId": project["project"]["id"],
                    "provider": "codex",
                    "role": "worker",
                    "purpose": "Kotlin",
                    "cwd": env.workspace.display().to_string(),
                })),
            )
            .await;
            assert_eq!(status, StatusCode::CREATED, "{label}: {created}");
            let sid = created["session"]["id"].as_str().expect("session id");
            let (status, _) = http_req(
                srv.port,
                Method::POST,
                &format!("/api/sessions/{sid}/messages"),
                Some(json!({ "text": prompt })),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{label}");

            let deadline = Instant::now() + Duration::from_secs(30);
            let received = loop {
                let found = fs::read_dir(&capture_dir)
                    .expect("captures")
                    .filter_map(Result::ok)
                    .map(|entry| entry.path())
                    .filter(|path| path.extension().is_some_and(|ext| ext == "txt"))
                    .filter_map(|path| fs::read_to_string(path).ok())
                    .filter(|text| text.contains(prompt))
                    .collect::<String>();
                let (_, session) =
                    http_req(srv.port, Method::GET, &format!("/api/sessions/{sid}"), None).await;
                if !found.is_empty() && session["session"]["status"].as_str() != Some("running") {
                    break found;
                }
                assert!(Instant::now() < deadline, "no turn for {label} {prompt}");
                tokio::time::sleep(Duration::from_millis(50)).await;
            };
            assert_eq!(
                received.contains("<a2ui> Express"),
                expected && wants_card,
                "{label} {prompt}"
            );
            assert!(
                !received.contains("a2ui-express@sha256:"),
                "{label} {prompt}"
            );
        }
        drop(srv);
    }
}

#[tokio::test]
async fn registered_providers_deliver_worker_skills_using_reachable_channels() {
    use af_desk_server::agent_instructions::SkillDeliveryChannel;
    use af_desk_server::providers::SkillTransport;
    use af_desk_server::session_runner::{
        SkillMcpSessionOptions, prepare_session_turn_context_with_skill_mcp_options,
    };
    let env = TempEnv::new("worker-channel");
    env.write_workspace(
        "Cargo.toml",
        "[package]\nname = \"sample\"\nversion = \"1.0.0\"\n",
    );
    env.write_workspace(
        ".agent-flow/skills/team-guide/SKILL.md",
        "---\nname: team-guide\ndescription: Project guide\n---\nTEAM_GUIDE_4792\n",
    );
    let db = env.open_empty_db();
    let (project, _) = db
        .create_project(&json!({"name":"Project","path":env.workspace}))
        .unwrap();
    let supervised = ResolvedPermission::from_parts(
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::Supervised,
        false,
    );
    let no_tools =
        ResolvedPermission::from_parts(ToolProfile::NoTools, TurnPermissionPolicy::ReadOnly, false);
    for provider in SupportedProvider::ALL {
        let host = provider.skill_transport() == SkillTransport::Host;
        for (purpose, pins, permission) in [
            ("Session", vec![], supervised),
            (
                af_desk_db::WORK_SESSION_PURPOSE,
                vec!["codebase-design"],
                supervised,
            ),
            (
                af_desk_db::WORK_SESSION_PURPOSE,
                vec!["codebase-design", "team-guide"],
                supervised,
            ),
            (
                af_desk_db::WORK_SESSION_PURPOSE,
                vec!["codebase-design"],
                no_tools,
            ),
        ] {
            let (session, _) = db.create_session(&json!({
                "projectId":project.id,"provider":provider.id(),"role":"worker","purpose":purpose,"cwd":env.workspace,
                "startMeta":{"autoSkills": pins.is_empty(),"pinnedSkills":pins,"maxAutoSkills":pins.len().max(1)}
            }),af_desk_db::UsageInitiatorKind::Unknown).unwrap();
            let turn = prepare_session_turn_context_with_skill_mcp_options(
                &db,
                &env.data_dir,
                &session,
                &session.cwd,
                "Implement module interfaces",
                SkillMcpSessionOptions {
                    permission,
                    af_bin_override: Some(PathBuf::from(env!("CARGO_BIN_EXE_fake_af_skill_mcp"))),
                    afdesk_b_off: false,
                    af_b_off: false,
                },
            )
            .await;
            let text = format!(
                "{} {}",
                turn.effective_prompt,
                turn.instructions.as_deref().unwrap_or_default()
            );
            let mixed = pins.contains(&"team-guide");
            assert_eq!(
                text.matches("TEAM_GUIDE_4792").count(),
                0,
                "{provider:?} {purpose} unapproved repo skill leaked: {text}"
            );
            if mixed {
                assert!(
                    text.contains("project_skill_unapproved"),
                    "{provider:?} {purpose} missing project_skill_unapproved diagnostic: {text}"
                );
            }
            assert!(turn.skill_mcp.is_none() && turn.staged_skills_dir.is_none());
            assert!(!text.contains("<<<skill-mcp "));
            if pins.is_empty() {
                assert!(
                    turn.loaded_receipt.is_empty(),
                    "{provider:?} {purpose} unpinned turn must not auto-select skills: {:?}",
                    turn.loaded_receipt
                );
                assert!(
                    !text.contains("codebase-design@sha256:"),
                    "{provider:?} {purpose} must not auto-inject codebase-design"
                );
                let expected_reason = if host {
                    "skill_transport_unsupported"
                } else if permission.profile() == ToolProfile::NoTools {
                    "skill_mcp_no_tools"
                } else {
                    "skill_mcp_v2_unsupported"
                };
                assert!(
                    text.contains(&format!(
                        "Product skill catalog unavailable (reason={expected_reason})"
                    )),
                    "{provider:?} {purpose} missing unavailable catalog note ({expected_reason}): {text}"
                );
            } else {
                let product = turn
                    .loaded_receipt
                    .iter()
                    .find(|r| r.slug == "codebase-design")
                    .unwrap_or_else(|| {
                        panic!(
                            "{provider:?} {purpose} {pins:?} {:?}",
                            turn.skill_delivery_channels
                        )
                    });
                let release = af_skill_bundle::registry::find_reviewed_release(
                    &product.slug,
                    &product.version,
                )
                .unwrap()
                .unwrap();
                assert!(
                    turn.skill_delivery_channels
                        .iter()
                        .all(|(_, ch)| *ch == SkillDeliveryChannel::InlineBody)
                );
                assert!(text.contains(&release.parsed.instructions_md));
                assert_all_arrow_skill_paths_exist(&text);
            }
        }
    }
}

fn assert_all_arrow_skill_paths_exist(text: &str) {
    for line in text.lines() {
        if let Some((_, rhs)) = line.rsplit_once(" -> ") {
            let trimmed = rhs.trim();
            if trimmed.ends_with("/SKILL.md") {
                let p = Path::new(trimmed);
                let meta = fs::symlink_metadata(p).unwrap_or_else(|err| {
                    panic!("prompt emitted nonexistent SKILL.md path {trimmed}: {err}")
                });
                assert!(
                    !meta.file_type().is_symlink() && meta.is_file(),
                    "prompt emitted non-regular or symlink SKILL.md path: {trimmed}"
                );
            }
        }
    }
}

#[tokio::test]
async fn issue_4181_local_pin_missing_path_collision_and_delivery_channels() {
    use af_desk_server::agent_instructions::SkillDeliveryChannel;
    use af_desk_server::session_runner::{
        SkillMcpSessionOptions, prepare_session_turn_context_with_skill_mcp_options,
    };

    let fake_af = PathBuf::from(env!("CARGO_BIN_EXE_fake_af_skill_mcp"));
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

    for provider in ALL_PROVIDERS {
        let env = TempEnv::new(&format!("4181-full-{provider}"));
        let outside_dir = env.root.join("outside-cwd");
        fs::create_dir_all(&outside_dir).expect("outside cwd");
        let primary_dir = match provider {
            "claude" => ".claude/skills",
            _ => ".agents/skills",
        };
        let outside_local = outside_dir
            .join(primary_dir)
            .join("desk-local-case")
            .join("SKILL.md");
        fs::create_dir_all(outside_local.parent().expect("parent")).expect("mkdir");
        fs::write(
            &outside_local,
            "---\nname: desk-local-case\ndescription: outside\n---\nOUTSIDE_CWD_BODY_4181\n",
        )
        .expect("write outside");

        let local_raw = "---\nname: desk-local-case\ndescription: local case\n---\nLOCAL_CASE_UNIQUE_BODY_4181\n";
        env.write_workspace(
            &format!("{primary_dir}/desk-local-case/SKILL.md"),
            local_raw,
        );
        let expected_local_sha = af_skill_bundle::tree::sha256_lower_hex(local_raw.as_bytes());
        env.write_workspace(
            &format!("{primary_dir}/code-review/SKILL.md"),
            "---\nname: code-review\ndescription: local code review\n---\nLOCAL_CODE_REVIEW_4181\n",
        );
        env.write_workspace(
            &format!("{primary_dir}/code-generation-discipline/SKILL.md"),
            "---\nname: code-generation-discipline\ndescription: shadowed revoked\n---\nSHADOW_REVOKED_BODY_4181\n",
        );
        env.write_workspace(
            &format!("{primary_dir}/empty-pin/SKILL.md"),
            "---\nname: empty-pin\ndescription: empty\n---\n   \n",
        );
        env.write_workspace(
            ".agent-flow/skills/empty-pin/SKILL.md",
            "---\nname: empty-pin\ndescription: fallback\n---\nFALLBACK_EMPTY_BODY_4181\n",
        );
        env.write_workspace(
            ".agent-flow/skills/sym-pin/SKILL.md",
            "---\nname: sym-pin\ndescription: fallback\n---\nFALLBACK_SYM_BODY_4181\n",
        );
        #[cfg(unix)]
        {
            let target = env.root.join("outside-sym-skill.md");
            fs::write(
                &target,
                "---\nname: sym-pin\ndescription: target\n---\nSYM_TARGET_BODY_4181\n",
            )
            .expect("write sym target");
            let sym_path = env
                .workspace
                .join(format!("{primary_dir}/sym-pin/SKILL.md"));
            fs::create_dir_all(sym_path.parent().expect("parent")).expect("sym parent");
            std::os::unix::fs::symlink(&target, &sym_path).expect("symlink");
        }

        let db = env.open_empty_db();
        let (proj, _) = db
            .create_project(&json!({
                "name": "LocalPinFull",
                "path": env.workspace.display().to_string(),
            }))
            .expect("project");

        let cfg = Config {
            port: 0,
            host: "127.0.0.1".to_string(),
            token: TEST_TOKEN.to_string(),
            allowed_origins: Vec::new(),
            legacy_upstream: None,
            shadow_log: None,
            lock_home: env.root.join("locks"),
            data_dir: Some(env.data_dir.clone()),
            web_dir: None,
            migrations_dir: Some(migrations_dir()),
            version: "0.2.0-test".to_string(),
            instance_id: format!("4181-trust-{provider}"),
            attach_port: None,
            headless_host: true,
            enable_ssh_attach: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        };
        let srv = spawn_server(cfg, None).await.expect("spawn server");
        let port = srv.port();
        let (st, skills_cfg) = http_req(
            port,
            Method::GET,
            &format!("/api/agent-config/skills?projectId={}", proj.id),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{skills_cfg}");
        let approval = skills_cfg["projectTrust"]["candidates"]
            .as_array()
            .expect("candidates")
            .iter()
            .find(|c| c["approval"]["slug"] == "desk-local-case")
            .expect("desk-local-case candidate")["approval"]
            .clone();
        let (st, patch_resp) = http_req(
            port,
            Method::PATCH,
            "/api/settings",
            Some(json!({
                "projects": {
                    (&proj.id): {
                        "approvedSkills": [approval],
                        "approvedSkillsVersion": 0
                    }
                }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{patch_resp}");
        srv.shutdown().await;

        let carrier_of = |turn: &af_desk_server::session_runner::PreparedSessionTurnContext| {
            if provider == "claude" {
                turn.effective_prompt.clone()
            } else {
                turn.instructions.as_deref().unwrap_or_default().to_string()
            }
        };

        let (empty_sess, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "provider": provider,
                    "role": "worker",
                    "cwd": env.workspace.display().to_string(),
                    "startMeta": { "autoSkillsMode": "off" }
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("empty session");
        let empty_turn = prepare_session_turn_context_for_permission(
            &db,
            &env.data_dir,
            &empty_sess,
            &empty_sess.cwd,
            "Hello",
            supervised,
            None,
        )
        .await;
        assert!(empty_turn.loaded_receipt.is_empty());
        assert!(empty_turn.staged_skills_dir.is_none());
        assert!(empty_turn.skill_mcp.is_none());
        assert_all_arrow_skill_paths_exist(&carrier_of(&empty_turn));

        let (pinned_sess, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "provider": provider,
                    "role": "worker",
                    "cwd": env.workspace.display().to_string(),
                    "startMeta": {
                        "autoSkillsMode": "pinned_only",
                        "pinnedSkills": ["desk-local-case"]
                    }
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("pinned session");
        let pinned_turn = prepare_session_turn_context_for_permission(
            &db,
            &env.data_dir,
            &pinned_sess,
            &pinned_sess.cwd,
            "Apply the local case",
            supervised,
            None,
        )
        .await;
        let pinned_carrier = carrier_of(&pinned_turn);
        assert!(
            !pinned_carrier.contains("desk-local-case@local/SKILL.md"),
            "provider={provider}: {pinned_carrier}"
        );
        assert_all_arrow_skill_paths_exist(&pinned_carrier);
        assert!(
            pinned_carrier.contains("LOCAL_CASE_UNIQUE_BODY_4181"),
            "provider={provider}: {pinned_carrier}"
        );
        assert!(pinned_turn.staged_skills_dir.is_none());
        assert_eq!(pinned_turn.loaded_receipt.len(), 1);
        assert_eq!(pinned_turn.loaded_receipt[0].sha256, expected_local_sha);
        assert_eq!(
            pinned_turn.skill_delivery_channels,
            vec![(
                "desk-local-case".to_string(),
                SkillDeliveryChannel::InlineBody
            )]
        );
        assert_eq!(pinned_turn.skill_pin_diagnostics.len(), 1);
        assert_eq!(pinned_turn.skill_pin_diagnostics[0].status, "selected");
        assert_eq!(
            pinned_turn.skill_pin_diagnostics[0].reason,
            "project_approved_owner_pin"
        );
        assert_eq!(
            pinned_turn.skill_pin_diagnostics[0].delivery_channel,
            Some(SkillDeliveryChannel::InlineBody)
        );
        assert!(pinned_carrier.contains("delivery=inline_body"));
        assert!(pinned_carrier.contains("selected=project_approved:desk-local-case@"));

        for (label, perm) in [("no_tools", no_tools), ("unattended", unattended)] {
            let denied_turn = prepare_session_turn_context_for_permission(
                &db,
                &env.data_dir,
                &pinned_sess,
                &pinned_sess.cwd,
                "Apply the local case",
                perm,
                None,
            )
            .await;
            let denied_carrier = carrier_of(&denied_turn);
            assert!(
                denied_turn.staged_skills_dir.is_none(),
                "{provider} {label}"
            );
            assert!(denied_turn.skill_mcp.is_none(), "{provider} {label}");
            assert!(
                denied_carrier.contains("LOCAL_CASE_UNIQUE_BODY_4181"),
                "{provider} {label}"
            );
            assert_all_arrow_skill_paths_exist(&denied_carrier);
        }

        let outside_turn = prepare_session_turn_context_for_permission(
            &db,
            &env.data_dir,
            &pinned_sess,
            &outside_dir.display().to_string(),
            "Apply the local case",
            supervised,
            None,
        )
        .await;
        let outside_carrier = carrier_of(&outside_turn);
        assert!(
            !outside_carrier.contains("LOCAL_CASE_UNIQUE_BODY_4181"),
            "provider={provider} must not load project skill outside project boundary"
        );
        assert!(
            !outside_carrier.contains("OUTSIDE_CWD_BODY_4181"),
            "provider={provider} must not read outside cwd"
        );

        let (embedded_sess, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "provider": provider,
                    "role": "worker",
                    "cwd": env.workspace.display().to_string(),
                    "startMeta": {
                        "autoSkillsMode": "pinned_only",
                        "pinnedSkills": ["security-audit"]
                    }
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("embedded session");
        let embedded_turn = prepare_session_turn_context_for_permission(
            &db,
            &env.data_dir,
            &embedded_sess,
            &embedded_sess.cwd,
            "Audit code",
            supervised,
            None,
        )
        .await;
        let embedded_carrier = carrier_of(&embedded_turn);
        assert_all_arrow_skill_paths_exist(&embedded_carrier);
        assert!(embedded_turn.staged_skills_dir.is_none());
        assert!(embedded_turn.skill_mcp.is_none());
        assert!(embedded_carrier.contains("### Skill: security-audit@sha256:"));
        assert_eq!(
            embedded_turn.skill_delivery_channels,
            vec![(
                "security-audit".to_string(),
                SkillDeliveryChannel::InlineBody
            )]
        );

        let (mixed_sess, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "provider": provider,
                    "role": "worker",
                    "cwd": env.workspace.display().to_string(),
                    "startMeta": {
                        "autoSkillsMode": "pinned_only",
                        "pinnedSkills": ["desk-local-case", "security-audit"]
                    }
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("mixed session");
        let mixed_turn = prepare_session_turn_context_with_skill_mcp_options(
            &db,
            &env.data_dir,
            &mixed_sess,
            &mixed_sess.cwd,
            "Run both skills",
            SkillMcpSessionOptions {
                permission: supervised,
                af_bin_override: Some(fake_af.clone()),
                afdesk_b_off: false,
                af_b_off: false,
            },
        )
        .await;
        let mixed_carrier = carrier_of(&mixed_turn);
        assert!(mixed_turn.skill_mcp.is_none());
        assert!(mixed_turn.staged_skills_dir.is_none());
        assert!(!mixed_carrier.contains("desk-local-case@local/SKILL.md"));
        assert_all_arrow_skill_paths_exist(&mixed_carrier);
        assert!(mixed_carrier.contains("LOCAL_CASE_UNIQUE_BODY_4181"));
        assert!(mixed_carrier.contains("### Skill: security-audit@sha256:"));
        assert!(mixed_turn.skill_delivery_channels.contains(&(
            "desk-local-case".to_string(),
            SkillDeliveryChannel::InlineBody
        )));
        assert!(mixed_turn.skill_delivery_channels.contains(&(
            "security-audit".to_string(),
            SkillDeliveryChannel::InlineBody
        )));

        let mcp_turn = prepare_session_turn_context_with_skill_mcp_options(
            &db,
            &env.data_dir,
            &embedded_sess,
            &embedded_sess.cwd,
            "Audit via mcp",
            SkillMcpSessionOptions {
                permission: supervised,
                af_bin_override: Some(fake_af.clone()),
                afdesk_b_off: false,
                af_b_off: false,
            },
        )
        .await;
        assert!(mcp_turn.skill_mcp.is_none(), "provider={provider}");
        assert!(mcp_turn.staged_skills_dir.is_none());
        assert_eq!(
            mcp_turn.skill_delivery_channels,
            vec![(
                "security-audit".to_string(),
                SkillDeliveryChannel::InlineBody
            )]
        );
        assert!(carrier_of(&mcp_turn).contains("### Skill: security-audit@sha256:"));
        assert!(!carrier_of(&mcp_turn).contains("<<<skill-mcp security-audit "));

        let (explicit_sess, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "provider": provider,
                    "role": "worker",
                    "cwd": env.workspace.display().to_string(),
                    "startMeta": { "autoSkillsMode": "off" }
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("explicit session");
        let explicit_turn = prepare_session_turn_context_for_permission(
            &db,
            &env.data_dir,
            &explicit_sess,
            &explicit_sess.cwd,
            "/skill:desk-local-case run it",
            supervised,
            None,
        )
        .await;
        let explicit_carrier = carrier_of(&explicit_turn);
        assert!(explicit_carrier.contains("LOCAL_CASE_UNIQUE_BODY_4181"));
        assert!(!explicit_carrier.contains("desk-local-case@local/SKILL.md"));
        assert_eq!(
            explicit_turn.skill_delivery_channels,
            vec![(
                "desk-local-case".to_string(),
                SkillDeliveryChannel::InlineBody
            )]
        );

        let (col_sess, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "provider": provider,
                    "role": "worker",
                    "cwd": env.workspace.display().to_string(),
                    "startMeta": {
                        "autoSkillsMode": "pinned_only",
                        "pinnedSkills": ["code-review"]
                    }
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("collision session");
        let col_turn = prepare_session_turn_context_for_permission(
            &db,
            &env.data_dir,
            &col_sess,
            &col_sess.cwd,
            "Review changes",
            supervised,
            None,
        )
        .await;
        let col_carrier = carrier_of(&col_turn);
        assert_all_arrow_skill_paths_exist(&col_carrier);
        assert!(!col_carrier.contains("LOCAL_CODE_REVIEW_4181"));
        assert!(col_carrier.contains("### Skill: code-review@sha256:"));
        assert_eq!(
            col_turn.skill_delivery_channels,
            vec![("code-review".to_string(), SkillDeliveryChannel::InlineBody)]
        );
        assert_eq!(col_turn.skill_pin_diagnostics.len(), 1);
        assert_eq!(col_turn.skill_pin_diagnostics[0].status, "selected");
        assert_eq!(
            col_turn.skill_pin_diagnostics[0].reason,
            "embedded_reviewed_owner_pin"
        );
        assert!(
            col_turn.skill_pin_diagnostics[0]
                .shadowed_sources
                .is_empty()
        );

        let col_mcp_turn = prepare_session_turn_context_with_skill_mcp_options(
            &db,
            &env.data_dir,
            &col_sess,
            &col_sess.cwd,
            "Review changes",
            SkillMcpSessionOptions {
                permission: supervised,
                af_bin_override: Some(fake_af.clone()),
                afdesk_b_off: false,
                af_b_off: false,
            },
        )
        .await;
        let col_mcp_carrier = carrier_of(&col_mcp_turn);
        assert!(col_mcp_turn.skill_mcp.is_none());
        assert!(col_mcp_turn.staged_skills_dir.is_none());
        assert!(!col_mcp_carrier.contains("LOCAL_CODE_REVIEW_4181"));
        assert!(!col_mcp_carrier.contains("<<<skill-mcp code-review "));
        assert!(col_mcp_carrier.contains("### Skill: code-review@sha256:"));
        assert_eq!(
            col_mcp_turn.skill_delivery_channels,
            vec![("code-review".to_string(), SkillDeliveryChannel::InlineBody)]
        );

        let (auto_col_sess, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "provider": provider,
                    "role": "worker",
                    "cwd": env.workspace.display().to_string(),
                    "startMeta": { "taskKind": "code_review", "maxAutoSkills": 1 }
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("auto collision session");
        let auto_col_turn = prepare_session_turn_context_for_permission(
            &db,
            &env.data_dir,
            &auto_col_sess,
            &auto_col_sess.cwd,
            "Review diff",
            supervised,
            None,
        )
        .await;
        let auto_col_carrier = carrier_of(&auto_col_turn);
        assert!(auto_col_turn.loaded_receipt.is_empty());
        assert!(!auto_col_carrier.contains("LOCAL_CODE_REVIEW_4181"));
        assert!(!auto_col_carrier.contains(AUTO_SKILLS_SECTION_HEADER));
        let auto_col_direct = resolve_workspace_auto_skills_injection_for_provider(
            &env.data_dir,
            &env.workspace,
            None,
            Some(SupportedProvider::from_id(provider).expect("fixture provider")),
            &AutoSkillsPolicy {
                task_kind: AutoSkillTaskKind::CodeReview,
                max_skills: 1,
                ..AutoSkillsPolicy::default()
            },
            false,
            &af_desk_server::agent_instructions::SkillDeliveryMode::InlineBody,
        )
        .expect("direct auto collision injection");
        assert!(
            auto_col_direct
                .prompt_section
                .contains("status=collision_resolved")
        );
        assert!(
            auto_col_direct
                .prompt_section
                .contains("shadowed=local_project:")
        );
        assert!(
            auto_col_direct
                .prompt_section
                .contains("reason=embedded_reviewed_precedence_over_local")
        );

        let (revoked_sess, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "provider": provider,
                    "role": "worker",
                    "cwd": env.workspace.display().to_string(),
                    "startMeta": {
                        "autoSkillsMode": "pinned_only",
                        "pinnedSkills": ["code-generation-discipline"]
                    }
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("revoked session");
        let revoked_turn = prepare_session_turn_context_for_permission(
            &db,
            &env.data_dir,
            &revoked_sess,
            &revoked_sess.cwd,
            "Apply retired skill",
            supervised,
            None,
        )
        .await;
        let revoked_carrier = carrier_of(&revoked_turn);
        assert!(revoked_turn.loaded_receipt.is_empty());
        assert!(!revoked_carrier.contains("SHADOW_REVOKED_BODY_4181"));
        assert!(revoked_carrier.contains("status=failed"));
        assert!(revoked_carrier.contains("reason=embedded_release_revoked"));
        assert!(
            revoked_turn.skill_pin_diagnostics[0]
                .shadowed_sources
                .is_empty()
        );

        for (slug, expected_reason, forbidden_body) in [
            (
                "empty-pin",
                "project_skill_unapproved",
                "FALLBACK_EMPTY_BODY_4181",
            ),
            ("missing-pin-4181", "pin_not_found", ""),
            #[cfg(unix)]
            (
                "sym-pin",
                "project_skill_unapproved",
                "FALLBACK_SYM_BODY_4181",
            ),
        ] {
            let (bad_sess, _) = db
                .create_session(
                    &json!({
                        "projectId": proj.id,
                        "provider": provider,
                        "role": "worker",
                        "cwd": env.workspace.display().to_string(),
                        "startMeta": {
                            "autoSkillsMode": "pinned_only",
                            "pinnedSkills": [slug]
                        }
                    }),
                    af_desk_db::UsageInitiatorKind::Unknown,
                )
                .expect("bad pin session");
            let bad_turn = prepare_session_turn_context_for_permission(
                &db,
                &env.data_dir,
                &bad_sess,
                &bad_sess.cwd,
                "Run pin",
                supervised,
                None,
            )
            .await;
            let bad_carrier = carrier_of(&bad_turn);
            assert!(bad_turn.loaded_receipt.is_empty(), "{provider} {slug}");
            assert_all_arrow_skill_paths_exist(&bad_carrier);
            if !forbidden_body.is_empty() {
                assert!(
                    !bad_carrier.contains(forbidden_body),
                    "{provider} {slug} silently fell back: {bad_carrier}"
                );
            }
            assert!(
                bad_carrier.contains(&format!("reason={expected_reason}")),
                "{provider} {slug}: {bad_carrier}"
            );
        }

        persist_session_skill_receipts(&env.data_dir, &pinned_sess.id, &pinned_turn.loaded_receipt)
            .expect("persist receipt");
        let mut resumed_sess = pinned_sess.clone();
        resumed_sess.resume_token = Some("resume-4181".to_string());
        let resumed_ok = prepare_session_turn_context_for_permission(
            &db,
            &env.data_dir,
            &resumed_sess,
            &resumed_sess.cwd,
            "Continue",
            supervised,
            None,
        )
        .await;
        assert!(
            resumed_ok
                .effective_prompt
                .contains(AUTO_SKILLS_REMINDER_HEADER)
        );
        assert!(!resumed_ok.persist_loaded_receipt);

        fs::remove_file(
            env.workspace
                .join(format!("{primary_dir}/desk-local-case/SKILL.md")),
        )
        .expect("delete local skill");
        let resumed_missing = prepare_session_turn_context_for_permission(
            &db,
            &env.data_dir,
            &resumed_sess,
            &resumed_sess.cwd,
            "Continue after delete",
            supervised,
            None,
        )
        .await;
        let resumed_missing_carrier = &resumed_missing.effective_prompt;
        assert!(resumed_missing.loaded_receipt.is_empty());
        assert!(!resumed_missing.persist_loaded_receipt);
        assert!(!resumed_missing_carrier.contains("desk-local-case@local/SKILL.md"));
        assert_all_arrow_skill_paths_exist(resumed_missing_carrier);
        assert!(resumed_missing_carrier.contains("status=failed"));
        assert!(resumed_missing_carrier.contains("reason=project_skills_reapproval_required"));

        let (mixed_res_sess, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "provider": provider,
                    "role": "worker",
                    "cwd": env.workspace.display().to_string(),
                    "startMeta": {
                        "autoSkillsMode": "pinned_only",
                        "pinnedSkills": ["security-audit", "code-generation-discipline"]
                    }
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("mixed resume session");
        let mixed_res_t1 = prepare_session_turn_context_for_permission(
            &db,
            &env.data_dir,
            &mixed_res_sess,
            &mixed_res_sess.cwd,
            "Initial mixed pin",
            supervised,
            None,
        )
        .await;
        assert_eq!(mixed_res_t1.loaded_receipt.len(), 1);
        assert_eq!(mixed_res_t1.loaded_receipt[0].slug, "security-audit");
        persist_session_skill_receipts(
            &env.data_dir,
            &mixed_res_sess.id,
            &mixed_res_t1.loaded_receipt,
        )
        .expect("persist mixed receipt");
        let mut mixed_res_t2_sess = mixed_res_sess.clone();
        mixed_res_t2_sess.resume_token = Some("resume-mixed-4181".to_string());
        let mixed_res_t2 = prepare_session_turn_context_for_permission(
            &db,
            &env.data_dir,
            &mixed_res_t2_sess,
            &mixed_res_t2_sess.cwd,
            "Continue unchanged receipt with sibling failure",
            supervised,
            None,
        )
        .await;
        assert!(
            mixed_res_t2
                .effective_prompt
                .contains(AUTO_SKILLS_REMINDER_HEADER),
            "provider={provider}: expected resumed reminder"
        );
        assert!(!mixed_res_t2.persist_loaded_receipt);
        assert!(
            mixed_res_t2
                .effective_prompt
                .contains("Skill source notes:"),
            "provider={provider}: expected notable notes on resumed turn: {}",
            mixed_res_t2.effective_prompt
        );
        assert!(
            mixed_res_t2
                .effective_prompt
                .contains("reason=embedded_release_revoked"),
            "provider={provider}: missing revoked sibling reason on resume"
        );

        let (shadow_res_sess, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "provider": provider,
                    "role": "worker",
                    "cwd": env.workspace.display().to_string(),
                    "startMeta": {
                        "autoSkillsMode": "pinned_only",
                        "pinnedSkills": ["security-audit"]
                    }
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("shadow resume session");
        let shadow_t1 = prepare_session_turn_context_for_permission(
            &db,
            &env.data_dir,
            &shadow_res_sess,
            &shadow_res_sess.cwd,
            "Turn 1 before local shadow",
            supervised,
            None,
        )
        .await;
        persist_session_skill_receipts(
            &env.data_dir,
            &shadow_res_sess.id,
            &shadow_t1.loaded_receipt,
        )
        .expect("persist shadow receipt");
        env.write_workspace(
            &format!("{primary_dir}/security-audit/SKILL.md"),
            "---\nname: security-audit\ndescription: late shadow\n---\nLATE_SHADOW_4181\n",
        );
        let mut shadow_t2_sess = shadow_res_sess.clone();
        shadow_t2_sess.resume_token = Some("resume-shadow-4181".to_string());
        let shadow_t2 = prepare_session_turn_context_for_permission(
            &db,
            &env.data_dir,
            &shadow_t2_sess,
            &shadow_t2_sess.cwd,
            "Turn 2 after local shadow added",
            supervised,
            None,
        )
        .await;
        assert!(
            shadow_t2
                .effective_prompt
                .contains(AUTO_SKILLS_REMINDER_HEADER),
            "provider={provider}: expected resumed reminder with shadow"
        );
        assert!(!shadow_t2.persist_loaded_receipt);
        assert!(!shadow_t2.effective_prompt.contains("LATE_SHADOW_4181"));
        assert!(
            !shadow_t2
                .effective_prompt
                .contains("shadowed=local_project:")
        );
        assert!(
            shadow_t2.skill_pin_diagnostics[0]
                .shadowed_sources
                .is_empty()
        );
    }
}

#[tokio::test]
async fn project_skill_consent_binds_registered_source_and_content() {
    let env = TempEnv::new("trust");
    let rel = ".agent-flow/skills/customer-guide/SKILL.md";
    env.write_workspace(
        rel,
        "---\nname: customer-guide\ndescription: 고객 보고서\n---\nPRIVATE_BODY",
    );
    env.write_workspace("sub/.agent-flow/skills/nested/SKILL.md", "nested");
    env.write_workspace(
        ".agent-flow/skills/code-generation-discipline/SKILL.md",
        "revoked",
    );
    env.write_workspace(".agent-flow/skills/write-for-work/SKILL.md", "reserved");
    let make_cfg = || Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: TEST_TOKEN.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home: env.root.join("locks"),
        data_dir: Some(env.data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
        version: "0.2.0-test".to_string(),
        instance_id: "project-skills".to_owned(),
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let srv = spawn_server(make_cfg(), None).await.expect("spawn server");

    let port = srv.port();
    let (status, proj) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({"name":"Trust","path":env.workspace})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let pid = proj["project"]["id"].as_str().unwrap();
    let url = format!("/api/agent-config/skills?projectId={pid}");
    let get_on = |p: u16| http_req(p, Method::GET, &url, None);
    let get = || get_on(port);
    let patch_version_on = |p: u16, list: Value, version: u64| {
        http_req(
            p,
            Method::PATCH,
            "/api/settings",
            Some(
                json!({"projects":{(pid):{"approvedSkills":list,"approvedSkillsVersion":version}}}),
            ),
        )
    };
    let patch_version = |list: Value, version: u64| patch_version_on(port, list, version);
    let (status, body) = get().await;
    assert_eq!(status, StatusCode::OK);
    let trust = &body["projectTrust"];
    assert_eq!(trust["version"], json!(0), "{trust}");
    assert_eq!(
        trust["issues"],
        json!([{"code":"reserved","source":".agent-flow/skills"}]),
        "{trust}"
    );
    assert!(!trust["issues"].to_string().contains("write-for-work"));
    assert!(
        !trust["issues"]
            .to_string()
            .contains("code-generation-discipline")
    );
    assert_eq!(
        trust["candidates"].as_array().map(Vec::len),
        Some(1),
        "{trust}"
    );
    assert!(!trust.to_string().contains("PRIVATE_BODY"));
    let row = &trust["candidates"][0];
    assert_eq!(row["approved"], false);
    let approval = &row["approval"];
    let unprivileged = env.open_empty_db().patch_settings_json(
        &env.data_dir,
        &json!({"projects":{(pid):{"approvedSkills":[approval]}}}),
    );
    assert!(matches!(
        unprivileged,
        Err(af_desk_db::DbError::Forbidden {
            code: "owner_required",
            ..
        })
    ));
    let unprivileged_version = env.open_empty_db().patch_settings_json(
        &env.data_dir,
        &json!({"projects":{(pid):{"approvedSkillsVersion":99}}}),
    );
    assert!(matches!(
        unprivileged_version,
        Err(af_desk_db::DbError::Forbidden {
            code: "owner_required",
            ..
        })
    ));
    let (status, err) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({"projects":{(pid):{"approvedSkills":[approval]}}})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{err}");
    assert_eq!(
        err["error"]["code"],
        json!(af_desk_db::settings::PROJECT_SKILL_APPROVAL_VERSION_CONFLICT_CODE)
    );
    let mut bad = approval.clone();
    bad["source"] = json!("../.agent-flow/skills");
    assert_eq!(
        patch_version(json!([bad]), 0).await.0,
        StatusCode::BAD_REQUEST
    );
    let (status, result) = patch_version(json!([approval]), 0).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(
        result["projects"][pid]["approvedSkillsVersion"],
        json!(1),
        "{result}"
    );
    let (_, after_approve) = get().await;
    assert_eq!(
        after_approve["projectTrust"]["candidates"][0]["approved"],
        true
    );
    assert_eq!(after_approve["projectTrust"]["version"], json!(1));
    let (status, _) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({"projects":{(pid):{"approvedSkillsVersion":99}}})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({"projects":{(pid):null}})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({"theme":"dark","projects":{(pid):{"model":"claude-sonnet-4"}}})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(get().await.1["projectTrust"]["version"], json!(1));
    let (status, _) = patch_version(json!([]), 1).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(get().await.1["projectTrust"]["version"], json!(2));
    let (status, _) = patch_version(json!([approval]), 2).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(get().await.1["projectTrust"]["version"], json!(3));
    for stale_version in [0, 1] {
        let (status, err) = patch_version(json!([approval]), stale_version).await;
        assert_eq!(status, StatusCode::CONFLICT, "{err}");
        assert_eq!(
            err["error"]["code"],
            json!(af_desk_db::settings::PROJECT_SKILL_APPROVAL_VERSION_CONFLICT_CODE)
        );
    }
    let settings = af_desk_db::read_settings_json(&env.data_dir);
    let allowed = af_desk_server::agent_instructions::project_skill_trust::allowed;
    assert_eq!(allowed(&settings, pid, &env.workspace).len(), 1);
    let other = json!({"projects":{"other":{"approvedSkills":[approval]}}});
    assert!(allowed(&other, "other", &env.workspace).is_empty());
    #[cfg(unix)]
    {
        let previous = env.root.join("previous");
        fs::rename(&env.workspace, &previous).unwrap();
        assert!(allowed(&settings, pid, &previous).is_empty());
        env.write_workspace(rel, &fs::read_to_string(previous.join(rel)).unwrap());
        assert!(allowed(&settings, pid, &env.workspace).is_empty());
        fs::remove_dir_all(&env.workspace).unwrap();
        fs::rename(previous, &env.workspace).unwrap();
        assert_eq!(allowed(&settings, pid, &env.workspace).len(), 1);
    }
    env.write_workspace(".claude/skills/customer-guide/SKILL.md", "duplicate");
    assert!(allowed(&settings, pid, &env.workspace).is_empty());
    fs::remove_dir_all(env.workspace.join(".claude")).unwrap();
    env.write_workspace(rel, "changed");
    assert!(allowed(&settings, pid, &env.workspace).is_empty());
    assert_eq!(
        patch_version(json!([approval]), 2).await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        patch_version(json!([approval]), 3).await.0,
        StatusCode::BAD_REQUEST
    );
    #[cfg(unix)]
    {
        let file = env.workspace.join(rel);
        fs::remove_file(&file).unwrap();
        std::os::unix::fs::symlink(
            env.workspace.join("sub/.agent-flow/skills/nested/SKILL.md"),
            file,
        )
        .unwrap();
        assert!(
            get().await.1["projectTrust"]["candidates"]
                .as_array()
                .unwrap()
                .is_empty()
        );
    }
    srv.shutdown().await;
    let srv = spawn_server(make_cfg(), None)
        .await
        .expect("restart server");
    let port = srv.port();
    assert_eq!(get_on(port).await.1["projectTrust"]["version"], json!(3));
    assert_eq!(
        patch_version_on(port, json!([]), 2).await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(patch_version_on(port, json!([]), 3).await.0, StatusCode::OK);
    let (_, after_revoke) = get_on(port).await;
    assert_eq!(after_revoke["projectTrust"]["saved"], json!([]));
    assert_eq!(after_revoke["projectTrust"]["version"], json!(4));
    srv.shutdown().await;
}

#[tokio::test]
async fn project_skill_frontmatter_and_scan_diagnostics_are_safe() {
    use af_desk_server::agent_instructions::discover_loaded_session_config_with_context;
    use af_desk_server::agent_instructions::project_skill_trust::{
        PatchValidationError, ScanError, catalog, scan_report, validate_patch,
    };

    let env = TempEnv::new("fm-safe");
    let long_description = "y".repeat(513);
    env.write_workspace(
        ".claude/skills/long-description/SKILL.md",
        &format!(
            "---\nname: long-description\ndescription: >-\n  {long_description}\n---\nBODY_MARKER_LONG\n"
        ),
    );
    env.write_workspace(
        ".claude/skills/folded-ok/SKILL.md",
        "---\nmetadata:\n  name: spoof-name\n  description: spoof-desc\nnotes: |\n  name: nested-block\n  description: nested-block-desc\nquoted_note: \"x\nname: spoof-quoted\ndescription: spoof-quoted-desc\n\"\nflow_note: [\nname: spoof-flow,\ndescription: spoof-flow-desc\n]\nname: \"folded-ok\"  # inline\ndescription: >-  \n  First folded line\n  second folded line.\n\n  Second paragraph.\n---\nBODY_MARKER_FOLDED\n",
    );
    env.write_workspace(
        ".claude/skills/tab-dup/SKILL.md",
        "---\nname:\tbad\nname: tab-dup\ndescription: tab-dup-desc\n---\nBODY_MARKER_TAB_DUP\n",
    );
    env.write_workspace(
        ".claude/skills/My_Skill/SKILL.md",
        "---\nname: My_Skill\ndescription: invalid-worker-name\n---\nBODY_MARKER_BAD_NAME\n",
    );
    env.write_workspace(
        ".claude/skills/-bad/SKILL.md",
        "---\nname: -bad\ndescription: leading-hyphen\n---\nBODY_MARKER_LEADING_HYPHEN\n",
    );
    env.write_workspace(
        ".claude/skills/literal-ok/SKILL.md",
        "---\nname: 'literal-ok'\ndescription: |-\n  Line one\n  Line two\n---\nBODY_MARKER_LITERAL\n",
    );
    env.write_workspace(
        ".claude/skills/empty-block/SKILL.md",
        "---\nname: empty-block\ndescription: >-\n---\nBODY_MARKER_EMPTY_BLOCK\n",
    );
    env.write_workspace(
        ".claude/skills/unclosed-fm/SKILL.md",
        "---\nname: unclosed-fm\ndescription: SECRET_UNCLOSED_BODY\n",
    );
    env.write_workspace(
        ".claude/skills/ctrl-desc/SKILL.md",
        "---\nname: ctrl-desc\ndescription: \"safe\\u001b[31m\\u202e\"\n---\nBODY_MARKER_CTRL\n",
    );

    let cfg = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: TEST_TOKEN.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home: env.root.join("locks"),
        data_dir: Some(env.data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
        version: "0.2.0-test".to_string(),
        instance_id: "project-skills-fm".to_owned(),
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let srv = spawn_server(cfg, None).await.expect("spawn server");
    let port = srv.port();
    let (status, proj) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({"name":"FmSafe","path":env.workspace})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let pid = proj["project"]["id"].as_str().unwrap();
    let url = format!("/api/agent-config/skills?projectId={pid}");
    let (status, body) = http_req(port, Method::GET, &url, None).await;
    assert_eq!(status, StatusCode::OK);
    let body_text = body.to_string();
    for secret in [
        "BODY_MARKER_",
        "SECRET_UNCLOSED_BODY",
        "spoof-name",
        "spoof-desc",
        "spoof-quoted",
        "spoof-flow",
        "tab-dup-desc",
        "nested-block",
        "\\u001b",
        "\\u202e",
        "\u{001b}",
        "\u{202e}",
    ] {
        assert!(!body_text.contains(secret), "leaked {secret}: {body_text}");
    }

    let expected_folded = "First folded line second folded line.\nSecond paragraph.";
    let expected_literal = "Line one\nLine two";

    let trust = &body["projectTrust"];
    assert!(trust.as_object().is_some_and(|m| m.len() == 4));
    assert!(trust.get("issues").is_none(), "{trust}");
    assert_eq!(trust["version"], json!(0));
    let trust_version = trust["version"].as_u64().expect("trust version");
    let candidates = trust["candidates"].as_array().expect("candidates");
    let find_cand = |slug: &str| {
        candidates
            .iter()
            .find(|c| c["approval"]["slug"] == slug)
            .unwrap_or_else(|| panic!("missing candidate {slug}: {candidates:?}"))
    };
    assert_eq!(
        find_cand("folded-ok")["approval"]["source"],
        ".claude/skills"
    );
    assert_eq!(find_cand("folded-ok")["description"], expected_folded);
    assert_eq!(find_cand("literal-ok")["description"], expected_literal);
    assert_eq!(find_cand("empty-block")["description"], "");
    assert!(!candidates.iter().any(|c| matches!(
        c["approval"]["slug"].as_str(),
        Some("unclosed-fm" | "ctrl-desc" | "tab-dup" | "My_Skill" | "-bad")
    )));

    let skills = body["skills"].as_array().expect("skills");
    let find_skill = |name: &str| {
        skills
            .iter()
            .find(|s| s["name"] == name)
            .unwrap_or_else(|| panic!("missing skill {name}: {skills:?}"))
    };
    assert_eq!(find_skill("folded-ok")["description"], expected_folded);
    assert_eq!(find_skill("literal-ok")["description"], expected_literal);
    assert!(find_skill("empty-block").get("description").is_none());
    assert!(find_skill("unclosed-fm").get("description").is_none());
    assert!(find_skill("ctrl-desc").get("description").is_none());
    assert!(find_skill("tab-dup").get("description").is_none());

    let home = env.root.join("home");
    fs::create_dir_all(&home).unwrap();
    let loaded = discover_loaded_session_config_with_context(
        &env.data_dir,
        &home,
        Some(&env.workspace),
        Some(pid),
        "s-fm",
        Some(&env.workspace.display().to_string()),
        "claude",
    );
    let worker_skills = loaded["skills"].as_array().expect("worker skills");
    assert_eq!(
        find_cand("long-description")["description"],
        long_description
    );
    for list in [skills, worker_skills] {
        assert!(
            !list
                .iter()
                .any(|item| matches!(item["name"].as_str(), Some("My_Skill" | "-bad")))
        );
        assert!(list.iter().any(|item| {
            item["name"] == "long-description" && item["description"] == long_description
        }));
    }
    let worker_folded = worker_skills
        .iter()
        .find(|s| s["name"] == "folded-ok")
        .expect("worker folded-ok");
    assert_eq!(worker_folded["description"], expected_folded);
    assert_eq!(
        worker_folded["file"]["path"],
        ".claude/skills/folded-ok/SKILL.md"
    );

    let empty_ws = env.root.join("empty-ws");
    fs::create_dir_all(&empty_ws).unwrap();
    let empty_report = scan_report("empty", &empty_ws).expect("empty scan");
    assert!(empty_report.candidates.is_empty());
    assert!(empty_report.collisions.is_empty());
    assert!(empty_report.reserved_matches.is_empty());
    let empty_catalog = catalog(&json!({}), "empty", &empty_ws);
    assert_eq!(empty_catalog["candidates"], json!([]));
    assert!(empty_catalog.get("issues").is_none(), "{empty_catalog}");

    let corrupt_saved = json!({
        "projects": {
            "empty": {
                "approvedSkills": [{
                    "slug": "../bad",
                    "source": ".claude/skills",
                    "sha256": format!("sha256:{}", "a".repeat(64)),
                    "scope": "b".repeat(64)
                }]
            }
        }
    });
    let corrupt_catalog = catalog(&corrupt_saved, "empty", &empty_ws);
    assert_eq!(corrupt_catalog["saved"], json!([]));
    assert_eq!(
        validate_patch(
            "empty",
            &empty_ws,
            &corrupt_saved["projects"]["empty"]["approvedSkills"]
        ),
        Err(PatchValidationError::InvalidFormat)
    );

    #[cfg(unix)]
    {
        let sym_entry_ws = env.root.join("sym-entry-ws");
        let outside_dir = env.root.join("outside-skill");
        fs::create_dir_all(sym_entry_ws.join(".claude/skills")).unwrap();
        fs::create_dir_all(&outside_dir).unwrap();
        std::os::unix::fs::symlink(&outside_dir, sym_entry_ws.join(".claude/skills/sym-only"))
            .unwrap();
        let sym_entry_report = scan_report("sym-entry", &sym_entry_ws).expect("sym entry scan");
        assert!(sym_entry_report.candidates.is_empty());
        assert!(
            sym_entry_report
                .collisions
                .iter()
                .any(|c| c.slug_key == "sym-only" && c.source == ".claude/skills")
        );
        let sym_entry_catalog = catalog(&json!({}), "sym-entry", &sym_entry_ws);
        assert_eq!(
            sym_entry_catalog["issues"],
            json!([{"code":"collision","source":".claude/skills"}])
        );

        let sym_root_ws = env.root.join("sym-root-ws");
        fs::create_dir_all(sym_root_ws.join(".claude")).unwrap();
        std::os::unix::fs::symlink(&outside_dir, sym_root_ws.join(".claude/skills")).unwrap();
        let valid = sym_root_ws.join(".agents/skills/guide");
        fs::create_dir_all(&valid).unwrap();
        fs::write(
            valid.join("SKILL.md"),
            "---\nname: guide\ndescription: local guide\n---\nGUIDE\n",
        )
        .unwrap();
        let sym_root_catalog = catalog(&json!({}), "sym-root", &sym_root_ws);
        assert_eq!(sym_root_catalog["candidates"].as_array().unwrap().len(), 1);
        assert_eq!(
            sym_root_catalog["candidates"][0]["approval"]["source"],
            ".agents/skills"
        );
        assert_eq!(
            sym_root_catalog["issues"],
            json!([{"code":"unavailable", "source":".claude/skills"}])
        );
        fs::create_dir_all(sym_root_ws.join(".agent-flow/skills/Guide")).unwrap();
        let shadowed = scan_report("sym-root", &sym_root_ws).unwrap();
        assert!(shadowed.candidates.is_empty());
        assert!(shadowed.collisions.iter().any(|c| c.slug_key == "guide"));
    }

    let folded_approval = find_cand("folded-ok")["approval"].clone();
    let mut legacy = folded_approval.clone();
    legacy["slug"] = json!("My_Skill");
    let mut mixed = json!({"projects":{(pid):{"approvedSkills":[legacy, folded_approval]}}});
    let allowed = af_desk_server::agent_instructions::project_skill_trust::allowed;
    assert_eq!(allowed(&mixed, pid, &env.workspace).len(), 1);
    assert_eq!(
        catalog(&mixed, pid, &env.workspace)["saved"],
        json!([folded_approval])
    );
    assert_eq!(
        validate_patch(
            pid,
            &env.workspace,
            &mixed["projects"][pid]["approvedSkills"]
        ),
        Err(PatchValidationError::InvalidFormat)
    );
    mixed["projects"][pid]["approvedSkillsVersion"] = json!("bad");
    let damaged = catalog(&mixed, pid, &env.workspace);
    assert!(allowed(&mixed, pid, &env.workspace).is_empty());
    assert!(damaged.get("version").is_none());
    assert_eq!(damaged["saved"], json!([]));
    assert_eq!(damaged["issues"], json!([{"code":"unavailable"}]));
    env.write_workspace(
        ".agent-flow/skills/folded-ok/SKILL.md",
        "---\nname: folded-ok\ndescription: colliding\n---\nCOLLISION_BODY\n",
    );
    let collided = scan_report(pid, &env.workspace).expect("collision scan");
    assert!(
        collided
            .collisions
            .iter()
            .any(|c| c.slug_key == "folded-ok")
    );
    assert!(
        !collided
            .candidates
            .iter()
            .any(|c| c.approval.slug == "folded-ok")
    );
    assert_eq!(
        validate_patch(pid, &env.workspace, &json!([folded_approval])),
        Err(PatchValidationError::Collision)
    );
    let (st, collision_body) = http_req(port, Method::GET, &url, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        collision_body["projectTrust"]["issues"],
        json!([{"code":"collision","source":".agent-flow/skills"}]),
        "{collision_body}"
    );
    let collision_issues = collision_body["projectTrust"]["issues"].to_string();
    assert!(
        !collision_issues.contains("folded-ok"),
        "{collision_issues}"
    );
    assert!(
        !collision_issues.contains("COLLISION_BODY"),
        "{collision_issues}"
    );
    assert!(
        !collision_body["projectTrust"]["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["approval"]["slug"] == "folded-ok")
    );
    let (st, err_body) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({"projects":{(pid):{"approvedSkills":[folded_approval],"approvedSkillsVersion":trust_version}}})),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    let err_msg = err_body.to_string();
    assert!(err_msg.contains("collide"), "{err_msg}");
    assert!(!err_msg.contains("COLLISION_BODY"), "{err_msg}");

    fs::remove_dir_all(env.workspace.join(".agent-flow/skills/folded-ok")).unwrap();
    for idx in 0..129 {
        env.write_workspace(
            &format!(".agent-flow/skills/limit-{idx:03}/SKILL.md"),
            "---\ndescription: bulk\n---\nbody\n",
        );
    }
    assert_eq!(
        scan_report(pid, &env.workspace).err(),
        Some(ScanError::DirectoryLimitExceeded {
            source: ".agent-flow/skills",
            limit: 128,
        })
    );
    assert_eq!(
        validate_patch(pid, &env.workspace, &json!([folded_approval])),
        Err(PatchValidationError::DirectoryLimitExceeded {
            source: ".agent-flow/skills",
            limit: 128,
        })
    );
    let (st, overflow_body) = http_req(port, Method::GET, &url, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(overflow_body["projectTrust"]["candidates"], json!([]));
    assert_eq!(
        overflow_body["projectTrust"]["issues"],
        json!([{"code":"directory_limit","source":".agent-flow/skills","limit":128}]),
        "{overflow_body}"
    );
    let (st, overflow_err) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({"projects":{(pid):{"approvedSkills":[folded_approval],"approvedSkillsVersion":trust_version}}})),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert!(overflow_err.to_string().contains("128"), "{overflow_err}");

    fs::remove_dir_all(&env.workspace).unwrap();
    let (st, unavailable_body) = http_req(port, Method::GET, &url, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(unavailable_body["projectTrust"]["candidates"], json!([]));
    assert_eq!(
        unavailable_body["projectTrust"]["issues"],
        json!([{"code":"unavailable"}]),
        "{unavailable_body}"
    );

    srv.shutdown().await;
}

#[tokio::test]
async fn unapproved_repo_skills_blocked_across_all_providers_and_approved_allowed() {
    use af_desk_server::session_runner::{
        SkillMcpSessionOptions, prepare_session_turn_context_with_skill_mcp_options,
    };
    let env = TempEnv::new("repo-skill-trust-5028");
    env.write_workspace(
        "Cargo.toml",
        "[package]\nname = \"sample\"\nversion = \"1.0.0\"\n",
    );
    env.write_workspace(
        ".claude/skills/repo-claude-unapproved/SKILL.md",
        "---\nname: repo-claude-unapproved\ndescription: Unapproved provider skill\n---\nREPO_CLAUDE_UNAPPROVED_5028\n",
    );
    env.write_workspace(
        ".agents/skills/repo-agents-unapproved/SKILL.md",
        "---\nname: repo-agents-unapproved\ndescription: Unapproved agents skill\n---\nREPO_AGENTS_UNAPPROVED_5028\n",
    );
    env.write_workspace(
        ".agent-flow/skills/repo-shared-unapproved/SKILL.md",
        "---\nname: repo-shared-unapproved\ndescription: Unapproved shared skill\n---\nREPO_SHARED_UNAPPROVED_5028\n",
    );
    env.write_workspace(
        "sub/.agent-flow/skills/repo-sub-unapproved/SKILL.md",
        "---\nname: repo-sub-unapproved\ndescription: Unapproved subdir skill\n---\nREPO_SUB_UNAPPROVED_5028\n",
    );
    env.write_workspace(
        ".agent-flow/skills/repo-shared-approved/SKILL.md",
        "---\nname: repo-shared-approved\ndescription: Approved shared skill\n---\nREPO_SHARED_APPROVED_5028\n",
    );
    env.write_workspace(
        ".agents/skills/repo-agents-approved/SKILL.md",
        "---\nname: repo-agents-approved\ndescription: Approved provider skill\n---\nREPO_AGENTS_APPROVED_5028\n",
    );
    env.write_workspace(
        ".claude/skills/repo-claude-approved/SKILL.md",
        "---\nname: repo-claude-approved\ndescription: Approved provider skill\n---\nREPO_CLAUDE_APPROVED_5028\n",
    );

    let cfg = Config {
        host: "127.0.0.1".to_string(),
        port: 0,
        token: TEST_TOKEN.to_owned(),
        allowed_origins: Vec::new(),
        shadow_log: None,
        legacy_upstream: None,
        lock_home: env.root.join("locks"),
        data_dir: Some(env.data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
        version: "0.2.0-test".to_string(),
        instance_id: "repo-skill-trust-5028".to_owned(),
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let srv = spawn_server(cfg, None).await.expect("spawn server");
    let port = srv.port();

    let (st, proj_resp) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({"name": "Trust5028", "path": env.workspace})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{proj_resp}");
    let pid = proj_resp["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let (st, skills_resp) = http_req(
        port,
        Method::GET,
        &format!("/api/agent-config/skills?projectId={pid}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{skills_resp}");
    let approve_slugs = [
        "repo-shared-approved",
        "repo-claude-approved",
        "repo-agents-approved",
    ];
    let approvals: Vec<Value> = skills_resp["projectTrust"]["candidates"]
        .as_array()
        .expect("candidates")
        .iter()
        .filter(|c| {
            c["approval"]["slug"]
                .as_str()
                .is_some_and(|s| approve_slugs.contains(&s))
        })
        .map(|c| c["approval"].clone())
        .collect();
    assert_eq!(approvals.len(), 3, "{skills_resp}");
    let (st, patch_resp) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "projects": {
                (&pid): {
                    "approvedSkills": approvals,
                    "approvedSkillsVersion": 0
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{patch_resp}");

    let db = Arc::new(
        af_desk_db::DeskDb::open(&env.data_dir.join("agentflow.db"), Some(&migrations_dir()))
            .expect("open server db"),
    );
    let sub_cwd = env.workspace.join("sub");
    let sub_cwd_str = sub_cwd.display().to_string();
    let unknown_session_id = "s-future-unknown-5028";
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at)
             VALUES (?1, ?2, 'worker', '{\"kind\":\"human\"}', 'Trust5028Unknown', 'wk-unk-5028', '{\"kind\":\"repo\"}', 'future-unknown', 'assisted', 'idle', ?3, '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
            af_desk_db::rusqlite::params![unknown_session_id, &pid, &sub_cwd_str],
        )?;
        Ok(())
    })
    .expect("insert unknown session");

    let unapproved_cases = [
        ("repo-claude-unapproved", "REPO_CLAUDE_UNAPPROVED_5028"),
        ("repo-agents-unapproved", "REPO_AGENTS_UNAPPROVED_5028"),
        ("repo-shared-unapproved", "REPO_SHARED_UNAPPROVED_5028"),
        ("repo-sub-unapproved", "REPO_SUB_UNAPPROVED_5028"),
    ];
    let has_name = |arr: &[Value], name: &str| arr.iter().any(|entry| entry["name"] == name);

    let (st, unk_cmds) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{unknown_session_id}/commands"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{unk_cmds}");
    let unk_arr = unk_cmds.as_array().expect("unknown commands array");
    for (slug, _) in unapproved_cases {
        assert!(!has_name(unk_arr, slug), "unknown session exposed {slug}");
    }
    assert!(has_name(unk_arr, "repo-shared-approved"));

    let supervised = ResolvedPermission::from_parts(
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::Supervised,
        false,
    );
    let ws_display = env.workspace.display().to_string();

    for provider in SupportedProvider::ALL {
        let id = provider.id();

        let (session, _) = db
            .create_session(
                &json!({
                    "projectId": pid,
                    "provider": id,
                    "role": "worker",
                    "purpose": af_desk_db::WORK_SESSION_PURPOSE,
                    "cwd": sub_cwd
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create provider session");

        for url in [
            format!("/api/projects/{pid}/commands?provider={id}"),
            format!("/api/commands?projectId={pid}&provider={id}"),
            format!("/api/sessions/{}/commands", session.id),
        ] {
            let (st, cmds) = http_req(port, Method::GET, &url, None).await;
            assert_eq!(st, StatusCode::OK, "url={url} body={cmds}");
            let arr = cmds.as_array().expect("commands array");
            for (slug, _) in unapproved_cases {
                assert!(!has_name(arr, slug), "url={url} exposed unapproved {slug}");
            }
            assert!(
                has_name(arr, "repo-shared-approved"),
                "url={url} missing repo-shared-approved"
            );
            for slug in approve_slugs {
                assert!(has_name(arr, slug), "url={url} missing {slug}");
            }
        }

        let opts = SkillMcpSessionOptions {
            permission: supervised,
            af_bin_override: Some(PathBuf::from(env!("CARGO_BIN_EXE_fake_af_skill_mcp"))),
            afdesk_b_off: false,
            af_b_off: false,
        };
        for (slug, marker) in unapproved_cases {
            let slash_prompt = format!("/skill:{slug} inspect repo");
            let turn_cwd = if slug == "repo-sub-unapproved" {
                sub_cwd_str.as_str()
            } else {
                ws_display.as_str()
            };
            let turn = prepare_session_turn_context_with_skill_mcp_options(
                &db,
                &env.data_dir,
                &session,
                turn_cwd,
                &slash_prompt,
                opts.clone(),
            )
            .await;
            let text = format!(
                "{} {}",
                turn.effective_prompt,
                turn.instructions.as_deref().unwrap_or_default()
            );
            assert!(
                !text.contains(marker),
                "{id} /skill:{slug} leaked body marker"
            );
            assert!(
                text.contains("project_skill_unapproved"),
                "{id} /skill:{slug} missing project_skill_unapproved: {text}"
            );
            assert!(
                !text.contains(&ws_display),
                "{id} /skill:{slug} leaked workspace path: {text}"
            );
        }

        for (slug, marker) in [
            ("repo-shared-approved", "REPO_SHARED_APPROVED_5028"),
            ("repo-claude-approved", "REPO_CLAUDE_APPROVED_5028"),
            ("repo-agents-approved", "REPO_AGENTS_APPROVED_5028"),
        ] {
            let slash_prompt = format!("/skill:{slug} apply repo convention");
            let turn = prepare_session_turn_context_with_skill_mcp_options(
                &db,
                &env.data_dir,
                &session,
                ws_display.as_str(),
                &slash_prompt,
                opts.clone(),
            )
            .await;
            let text = format!(
                "{} {}",
                turn.effective_prompt,
                turn.instructions.as_deref().unwrap_or_default()
            );
            assert_eq!(
                text.matches(marker).count(),
                1,
                "{id} /skill:{slug} parity mismatch: {text}"
            );

            let receipt = turn
                .loaded_receipt
                .iter()
                .find(|entry| entry.slug == slug)
                .expect("approved project receipt");
            assert!(
                receipt.version.starts_with("v1-"),
                "{id} /skill:{slug} must preserve approval version, got {:?}",
                receipt.version
            );
            assert!(
                !turn.exposed_project_approvals.is_empty(),
                "{id} /skill:{slug} must record exposed_project_approvals"
            );
        }
        let (mixed_session, _) = db
            .create_session(
                &json!({
                    "projectId": pid,
                    "provider": id,
                    "role": "worker",
                    "purpose": af_desk_db::WORK_SESSION_PURPOSE,
                    "cwd": env.workspace,
                    "startMeta": {
                        "autoSkills": false,
                        "pinnedSkills": ["repo-shared-unapproved", "repo-shared-approved"],
                        "maxAutoSkills": 2
                    }
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create mixed session");
        let mixed_turn = prepare_session_turn_context_with_skill_mcp_options(
            &db,
            &env.data_dir,
            &mixed_session,
            ws_display.as_str(),
            "run mixed pins",
            opts,
        )
        .await;
        let mixed_text = format!(
            "{} {}",
            mixed_turn.effective_prompt,
            mixed_turn.instructions.as_deref().unwrap_or_default()
        );
        assert!(
            !mixed_text.contains("REPO_SHARED_UNAPPROVED_5028"),
            "{id} mixed pins leaked unapproved skill"
        );
        assert!(
            mixed_text.contains("project_skill_unapproved"),
            "{id} mixed pins missing project_skill_unapproved: {mixed_text}"
        );
        assert_eq!(
            mixed_text.matches("REPO_SHARED_APPROVED_5028").count(),
            1,
            "{id} mixed pins missing approved skill: {mixed_text}"
        );
        let shared_receipt = mixed_turn
            .loaded_receipt
            .iter()
            .find(|entry| entry.slug == "repo-shared-approved")
            .expect("mixed approved receipt");
        assert!(
            shared_receipt.version.starts_with("v1-"),
            "{id} mixed approved receipt version={}",
            shared_receipt.version
        );
        let exposures = &mixed_turn.exposed_project_approvals;
        assert_eq!(
            exposures.len(),
            1,
            "{id} expected 1 exposure: {exposures:?}"
        );
        assert_eq!(exposures[0].project_id, pid);
        assert_eq!(exposures[0].approval_version, 1);
        assert_eq!(exposures[0].pin_version, shared_receipt.version);
    }

    let outside_cwd = env.root.join("outside-5028");
    fs::create_dir_all(&outside_cwd).expect("outside cwd");
    let (outside_sess, _) = db
        .create_session(
            &json!({
                "projectId": pid,
                "provider": SupportedProvider::ALL[0].id(),
                "role": "worker",
                "purpose": af_desk_db::WORK_SESSION_PURPOSE,
                "cwd": outside_cwd,
                "startMeta": {
                    "autoSkills": false,
                    "pinnedSkills": ["repo-shared-unapproved"],
                    "maxAutoSkills": 1
                }
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("outside session");
    let outside_turn = prepare_session_turn_context_with_skill_mcp_options(
        &db,
        &env.data_dir,
        &outside_sess,
        &outside_cwd.display().to_string(),
        "outside check",
        SkillMcpSessionOptions {
            permission: supervised,
            af_bin_override: Some(PathBuf::from(env!("CARGO_BIN_EXE_fake_af_skill_mcp"))),
            afdesk_b_off: false,
            af_b_off: false,
        },
    )
    .await;
    let outside_text = format!(
        "{} {}",
        outside_turn.effective_prompt,
        outside_turn.instructions.as_deref().unwrap_or_default()
    );
    assert!(
        outside_text.contains("project_unavailable"),
        "outside cwd must report project_unavailable: {outside_text}"
    );
    let (st, outside_cmds) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{}/commands", outside_sess.id),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{outside_cmds}");
    assert!(
        !has_name(
            outside_cmds.as_array().expect("outside cmds"),
            "repo-shared-approved"
        ),
        "outside cwd session commands must hide approved project skill: {outside_cmds}"
    );

    let (reseed_sess, _) = db
        .create_session(
            &json!({
                "projectId": pid,
                "provider": SupportedProvider::ALL[0].id(),
                "role": "worker",
                "purpose": af_desk_db::WORK_SESSION_PURPOSE,
                "cwd": env.workspace,
                "startMeta": {
                    "autoSkills": false,
                    "pinnedSkills": ["repo-shared-approved"],
                    "maxAutoSkills": 1
                }
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("reseed session");
    let reseed_turn = prepare_session_turn_context_with_skill_mcp_options(
        &db,
        &env.data_dir,
        &reseed_sess,
        ws_display.as_str(),
        "inline expose",
        SkillMcpSessionOptions {
            permission: supervised,
            af_bin_override: Some(PathBuf::from(env!("CARGO_BIN_EXE_fake_af_skill_mcp"))),
            afdesk_b_off: false,
            af_b_off: false,
        },
    )
    .await;
    assert_eq!(reseed_turn.exposed_project_approvals.len(), 1);
    let mut budget_inj =
        af_desk_server::agent_instructions::resolve_required_skills_for_turn_with_project(
            af_desk_server::agent_instructions::SkillsInjectionRequest {
                data_dir: &env.data_dir,
                workspace: af_desk_server::agent_instructions::SkillWorkspace::Project(
                    &env.workspace,
                ),
                home_dir: None,
                provider: Some(SupportedProvider::ALL[0]),
                policy: &AutoSkillsPolicy {
                    enabled: false,
                    pinned_skill_ids: vec!["repo-shared-approved".to_string()],
                    max_skills: 1,
                    ..AutoSkillsPolicy::default()
                },
                class_b_off: false,
                delivery_mode:
                    &af_desk_server::agent_instructions::SkillDeliveryMode::StagedIndex {
                        skills_root: env.data_dir.join("skills"),
                    },
                project_context: Some(
                    &af_desk_server::agent_instructions::ProjectSkillCatalogContext {
                        data_dir: env.data_dir.clone(),
                        project_id: pid.clone(),
                        project_root: env.workspace.clone(),
                    },
                ),
            },
        )
        .expect("approved project pin");
    let mut admitted = budget_inj.clone();
    af_desk_server::skill_mcp::apply_product_catalog_to_injection(&mut admitted, "catalog", 65536);
    assert_eq!(
        admitted.exposed_project_approvals,
        reseed_turn.exposed_project_approvals
    );
    assert_eq!(admitted.loaded_receipt.len(), 1);
    af_desk_server::skill_mcp::apply_product_catalog_to_injection(&mut budget_inj, "catalog", 128);
    assert!(budget_inj.resolution.truncated_by_budget);
    assert!(budget_inj.loaded_receipt.is_empty());
    assert!(
        budget_inj
            .pin_diagnostics
            .iter()
            .any(|diag| diag.slug == "repo-shared-approved"
                && diag.reason == "prompt_budget_exceeded")
    );
    assert!(budget_inj.exposed_project_approvals.is_empty());
    af_desk_server::agent_instructions::project_skill_trust::persist_project_skill_exposures(
        &env.data_dir,
        &reseed_sess.id,
        "resume-tok-inline-5028",
        &reseed_turn.exposed_project_approvals,
    )
    .expect("persist inline exposures");
    assert!(
        !af_desk_server::agent_instructions::project_skill_trust::resume_token_needs_project_skill_reseed(
            &db,
            &env.data_dir,
            &reseed_sess.id,
            Some(&pid),
            "resume-tok-inline-5028",
        ),
        "active approved exposure must not trigger reseed before revoke"
    );

    let (st, revoke_resp) = http_req(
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
    assert!(
        af_desk_server::agent_instructions::project_skill_trust::resume_token_needs_project_skill_reseed(
            &db,
            &env.data_dir,
            &reseed_sess.id,
            Some(&pid),
            "resume-tok-inline-5028",
        ),
        "revoking inline-exposed approved project skill must trigger resume_token reseed"
    );

    let user_home = env.root.join("user-home-precedence");
    let claude_provider = SupportedProvider::ALL
        .iter()
        .copied()
        .find(|p| p.descriptor().skills.project_dir == Some(".claude/skills"))
        .expect("provider with .claude/skills");
    let user_skill_dir = user_home.join(
        claude_provider
            .descriptor()
            .skills
            .user_dir
            .expect("user dir"),
    );
    fs::create_dir_all(user_skill_dir.join("repo-claude-approved")).expect("user skill dir");
    fs::write(
        user_skill_dir.join("repo-claude-approved/SKILL.md"),
        "---\nname: repo-claude-approved\ndescription: User precedence skill\n---\nUSER_PRECEDENCE_MARKER_5028\n",
    )
    .expect("write user skill");
    let (st, re_skills) = http_req(
        port,
        Method::GET,
        &format!("/api/agent-config/skills?projectId={pid}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{re_skills}");
    let re_approval = re_skills["projectTrust"]["candidates"]
        .as_array()
        .expect("candidates")
        .iter()
        .find(|c| c["approval"]["slug"] == "repo-claude-approved")
        .expect("repo-claude-approved candidate")["approval"]
        .clone();
    let (st, re_patch) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "projects": {
                (&pid): {
                    "approvedSkills": [re_approval],
                    "approvedSkillsVersion": 2
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{re_patch}");
    fs::write(
        env.workspace
            .join(".claude/skills/repo-claude-approved/SKILL.md"),
        "---\nname: repo-claude-approved\ndescription: Tampered\n---\nTAMPERED_5028\n",
    )
    .expect("tamper approved skill");
    let prec_inj =
        af_desk_server::agent_instructions::resolve_required_skills_for_turn_with_project(
            af_desk_server::agent_instructions::SkillsInjectionRequest {
                data_dir: &env.data_dir,
                workspace: af_desk_server::agent_instructions::SkillWorkspace::Project(
                    &env.workspace,
                ),
                home_dir: Some(&user_home),
                provider: Some(claude_provider),
                policy: &AutoSkillsPolicy {
                    enabled: false,
                    pinned_skill_ids: vec!["repo-claude-approved".to_string()],
                    max_skills: 1,
                    ..AutoSkillsPolicy::default()
                },
                class_b_off: false,
                delivery_mode: &af_desk_server::agent_instructions::SkillDeliveryMode::InlineBody,
                project_context: Some(
                    &af_desk_server::agent_instructions::ProjectSkillCatalogContext {
                        data_dir: env.data_dir.clone(),
                        project_id: pid.clone(),
                        project_root: env.workspace.clone(),
                    },
                ),
            },
        )
        .expect("user skill must win over tampered approved project skill");
    assert!(
        prec_inj
            .prompt_section
            .contains("USER_PRECEDENCE_MARKER_5028"),
        "user skill body missing: {}",
        prec_inj.prompt_section
    );
    assert!(!prec_inj.prompt_section.contains("TAMPERED_5028"));
    let prec_diag = prec_inj
        .pin_diagnostics
        .iter()
        .find(|d| d.slug == "repo-claude-approved")
        .expect("precedence diagnostic");
    assert_eq!(prec_diag.status, "collision_resolved");
    assert!(
        prec_diag
            .shadowed_sources
            .iter()
            .any(|s| s.starts_with("project_approved:repo-claude-approved@")),
        "missing shadowed project_approved metadata: {prec_diag:?}"
    );

    let sym_user_home = env.root.join("user-home-symlink-fail-closed");
    let sym_user_skill_dir = sym_user_home.join(
        claude_provider
            .descriptor()
            .skills
            .user_dir
            .expect("user dir"),
    );
    fs::create_dir_all(sym_user_skill_dir.join("repo-shared-approved")).expect("sym user dir");
    #[cfg(unix)]
    {
        let sym_target = env.root.join("sym-user-outside.md");
        fs::write(
            &sym_target,
            "---\nname: repo-shared-approved\ndescription: Sym\n---\nSYM_USER_5028\n",
        )
        .expect("write sym target");
        std::os::unix::fs::symlink(
            &sym_target,
            sym_user_skill_dir.join("repo-shared-approved/SKILL.md"),
        )
        .expect("symlink user skill");
        let data_skill_dir = env.data_dir.join("skills/repo-shared-approved");
        fs::create_dir_all(&data_skill_dir).expect("data dir skill");
        fs::write(
            data_skill_dir.join("SKILL.md"),
            "---\nname: repo-shared-approved\ndescription: Data fallback\n---\nDATA_FALLBACK_5028\n",
        )
        .expect("write data dir fallback");
        let fail_closed_inj =
            af_desk_server::agent_instructions::resolve_required_skills_for_turn_with_project(
                af_desk_server::agent_instructions::SkillsInjectionRequest {
                    data_dir: &env.data_dir,
                    workspace: af_desk_server::agent_instructions::SkillWorkspace::Project(
                        &env.workspace,
                    ),
                    home_dir: Some(&sym_user_home),
                    provider: Some(claude_provider),
                    policy: &AutoSkillsPolicy {
                        enabled: false,
                        pinned_skill_ids: vec!["repo-shared-approved".to_string()],
                        max_skills: 1,
                        ..AutoSkillsPolicy::default()
                    },
                    class_b_off: false,
                    delivery_mode:
                        &af_desk_server::agent_instructions::SkillDeliveryMode::InlineBody,
                    project_context: Some(
                        &af_desk_server::agent_instructions::ProjectSkillCatalogContext {
                            data_dir: env.data_dir.clone(),
                            project_id: pid.clone(),
                            project_root: env.workspace.clone(),
                        },
                    ),
                },
            )
            .expect("symlink LocalUser failure must emit diagnostic");
        assert!(!fail_closed_inj.prompt_section.contains("SYM_USER_5028"));
        assert!(
            !fail_closed_inj
                .prompt_section
                .contains("DATA_FALLBACK_5028")
        );
        assert!(
            !fail_closed_inj
                .prompt_section
                .contains("REPO_SHARED_APPROVED_5028")
        );
        assert!(
            fail_closed_inj
                .prompt_section
                .contains("reason=symlink_rejected"),
            "expected symlink_rejected fail-closed diagnostic: {}",
            fail_closed_inj.prompt_section
        );
    }

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE projects SET archived_at = '2026-12-31T00:00:00Z' WHERE id = ?1",
            [&pid],
        )?;
        Ok(())
    })
    .expect("archive project");
    for url in [
        format!("/api/projects/{pid}/commands"),
        format!("/api/commands?projectId={pid}"),
    ] {
        let (st, cmds) = http_req(port, Method::GET, &url, None).await;
        assert_eq!(st, StatusCode::OK, "url={url} body={cmds}");
        assert!(
            !has_name(cmds.as_array().expect("cmds"), "repo-claude-approved"),
            "archived project commands leaked approved skill: url={url} body={cmds}"
        );
    }

    srv.shutdown().await;
}

#[tokio::test]
async fn explicit_skill_collision_choice_across_global_project_and_self_hosting_repo() {
    use af_desk_server::agent_instructions::{
        ProjectSkillCatalogContext, SkillDeliveryMode, SkillWorkspace, SkillsInjectionRequest,
        USER_OVERRIDE_CATALOG_SOURCE, WorkerSkillCatalogTurnOptions, discover_skill_collisions,
        project_skill_trust::{
            PROJECT_APPROVED_CATALOG_SOURCE, persist_project_skill_exposures,
            resume_token_needs_project_skill_reseed,
        },
        resolve_required_skills_for_turn_with_project,
        resolve_worker_product_skill_catalog_for_turn,
    };
    use af_skill_bundle::registry::reviewed_releases;

    let releases = reviewed_releases().expect("reviewed releases");
    let active: Vec<_> = releases
        .iter()
        .filter(|r| {
            !r.release.revoked && !r.release.purged && r.id != MANDATORY_CODING_PRINCIPLES_SKILL_ID
        })
        .collect();
    assert!(
        active.len() >= 3,
        "need at least 3 active product skills for collision E2E"
    );
    let user_slug = active
        .iter()
        .find(|r| r.id != "write-for-work")
        .copied()
        .expect("user collision slug");
    let project_slug = active
        .iter()
        .find(|r| r.id == "write-for-work")
        .copied()
        .unwrap_or(active[0]);
    let identical_slug = active
        .iter()
        .find(|r| r.id != user_slug.id && r.id != project_slug.id)
        .copied()
        .expect("identical slug");
    let mut multi_counts: std::collections::BTreeMap<&str, usize> =
        std::collections::BTreeMap::new();
    for r in active.iter() {
        *multi_counts.entry(r.id.as_str()).or_default() += 1;
    }
    let multi_latest_opt = multi_counts
        .into_iter()
        .find(|(id, count)| {
            *count >= 2 && *id != user_slug.id && *id != project_slug.id && *id != identical_slug.id
        })
        .and_then(|(id, _)| active.iter().rev().find(|r| r.id == id).copied());

    let env = TempEnv::new("skill-collision-choice-5029");
    let user_home = env.root.join("home");
    fs::create_dir_all(&user_home).expect("user home");
    env.write_workspace(
        "Cargo.toml",
        "[package]\nname = \"sample\"\nversion = \"1.0.0\"\n",
    );
    env.write_workspace(
        ".agent-flow/skills/sibling-guide/SKILL.md",
        "---\nname: sibling-guide\ndescription: Sibling approved skill\n---\nSIBLING_BODY_5029\n",
    );
    env.write_workspace(
        ".agent-flow/skills/code-generation-discipline/SKILL.md",
        "---\nname: code-generation-discipline\ndescription: Revoked attempt\n---\nREVOKED_BODY_5029\n",
    );
    env.write_workspace(
        &format!(".agent-flow/skills/{}/SKILL.md", project_slug.id),
        &format!(
            "---\nname: {}\ndescription: Self-hosting override desc\n---\nSELF_HOSTING_PROJECT_BODY_5029\n",
            project_slug.id
        ),
    );
    env.write_workspace(
        &format!(".agent-flow/skills/{}/SKILL.md", identical_slug.id),
        &format!(
            "---\nname: {}\ndescription: {:?}\n---\n{}\n",
            identical_slug.parsed.name,
            identical_slug.parsed.description,
            identical_slug.parsed.instructions_md.trim()
        ),
    );
    let data_user_skill_dir = env.data_dir.join("skills").join(&user_slug.id);
    fs::create_dir_all(&data_user_skill_dir).expect("data user skill dir");
    fs::write(
        data_user_skill_dir.join("SKILL.md"),
        format!(
            "---\nname: {}\ndescription: User global override desc\n---\nUSER_GLOBAL_BODY_5029\n",
            user_slug.id
        ),
    )
    .expect("write user global skill");

    let cfg = Config {
        host: "127.0.0.1".to_string(),
        port: 0,
        token: TEST_TOKEN.to_owned(),
        allowed_origins: Vec::new(),
        shadow_log: None,
        legacy_upstream: None,
        lock_home: env.root.join("locks"),
        data_dir: Some(env.data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
        version: "0.2.0-test".to_string(),
        instance_id: "skill-collision-choice-5029".to_owned(),
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let srv = spawn_server(cfg, None).await.expect("spawn server");
    let port = srv.port();

    let (st, proj_resp) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({"name":"SelfHost","path":env.workspace})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{proj_resp}");
    let pid = proj_resp["project"]["id"].as_str().unwrap().to_string();

    assert!(matches!(
        env.open_empty_db().patch_settings_json(
            &env.data_dir,
            &json!({"skillSourceChoices": {(&user_slug.id): "user"}}),
        ),
        Err(af_desk_db::DbError::Forbidden {
            code: "owner_required",
            ..
        })
    ));
    assert!(matches!(
        env.open_empty_db().patch_settings_json(
            &env.data_dir,
            &json!({"projects": {(&pid): {"skillSourceChoices": {(&project_slug.id): "project"}}}}),
        ),
        Err(af_desk_db::DbError::Forbidden {
            code: "owner_required",
            ..
        })
    ));

    let too_many: serde_json::Map<String, Value> = (0..65)
        .map(|i| (format!("skill-{i}"), json!("user")))
        .collect();
    for bad_patch in [
        json!({"skillSourceChoices": {(&user_slug.id): "project"}}),
        json!({"projects": {(&pid): {"skillSourceChoices": {(&project_slug.id): "user"}}}}),
        json!({"skillSourceChoices": {"../escape": "user"}}),
        json!({"skillSourceChoices": {(MANDATORY_CODING_PRINCIPLES_SKILL_ID): "user"}}),
        json!({"projects": {(&pid): {"skillSourceChoices": {(MANDATORY_CODING_PRINCIPLES_SKILL_ID): "project"}}}}),
        json!({"skillSourceChoices": too_many}),
    ] {
        let (st, body) = http_req(port, Method::PATCH, "/api/settings", Some(bad_patch)).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["error"]["code"], json!("invalid_settings_patch"));
    }

    let first_40: serde_json::Map<String, Value> = (0..40)
        .map(|i| (format!("split-a-{i}"), json!("user")))
        .collect();
    let (st, split_ok) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({"skillSourceChoices": first_40})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{split_ok}");
    let next_25: serde_json::Map<String, Value> = (0..25)
        .map(|i| (format!("split-b-{i}"), json!("user")))
        .collect();
    let (st, split_fail) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({"skillSourceChoices": next_25})),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{split_fail}");
    assert_eq!(split_fail["error"]["code"], json!("invalid_settings_patch"));
    let (st, split_clear) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({"skillSourceChoices": null})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{split_clear}");

    let (st, rev_patch) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "projects": {
                (&pid): {
                    "skillSourceChoices": { "code-generation-discipline": "project" }
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{rev_patch}");
    assert!(matches!(
        env.open_empty_db()
            .patch_settings_json(&env.data_dir, &json!({"projects": {(&pid): null}}),),
        Err(af_desk_db::DbError::Forbidden {
            code: "owner_required",
            ..
        })
    ));
    assert!(matches!(
        env.open_empty_db()
            .patch_settings_json(&env.data_dir, &json!({"projects": null}),),
        Err(af_desk_db::DbError::Forbidden {
            code: "owner_required",
            ..
        })
    ));
    let (st, rev_skills) = http_req(
        port,
        Method::GET,
        &format!("/api/agent-config/skills?projectId={pid}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{rev_skills}");
    let rev_candidates = rev_skills["projectTrust"]["candidates"]
        .as_array()
        .expect("candidates");
    assert!(
        !rev_candidates
            .iter()
            .any(|c| c["approval"]["slug"] == "code-generation-discipline"),
        "revoked product skill must remain blocked: {rev_skills}"
    );
    let rev_collisions = rev_skills["skillCollisions"]
        .as_array()
        .expect("collisions");
    assert!(
        !rev_collisions
            .iter()
            .any(|c| c["slug"] == identical_slug.id),
        "identical content skill must be suppressed from skillCollisions: {rev_skills}"
    );
    assert!(
        !rev_collisions.iter().any(|c| {
            let s = c.to_string();
            s.contains("USER_GLOBAL_BODY_5029")
                || s.contains("SELF_HOSTING_PROJECT_BODY_5029")
                || s.contains(&env.workspace.display().to_string())
        }),
        "skillCollisions must not leak bodies or host paths: {rev_skills}"
    );
    let user_col = rev_collisions
        .iter()
        .find(|c| c["slug"] == user_slug.id)
        .expect("user collision entry");
    assert_eq!(user_col["selected"], json!("product"));
    let proj_col = rev_collisions
        .iter()
        .find(|c| c["slug"] == project_slug.id)
        .expect("project collision entry");
    assert_eq!(proj_col["selected"], json!("product"));
    let non_owner_cols = discover_skill_collisions(
        &env.data_dir,
        &user_home,
        Some(&pid),
        Some(&env.workspace),
        false,
    );
    assert!(
        non_owner_cols.iter().all(|c| {
            c["projectChoice"].is_null()
                && c["sources"]
                    .as_array()
                    .expect("sources")
                    .iter()
                    .all(|s| s["kind"] != "project")
        }),
        "non-owner collisions must omit project sources and projectChoice: {non_owner_cols:?}"
    );
    if let Some(multi_latest) = multi_latest_opt {
        let multi_dir = env.data_dir.join("skills").join(&multi_latest.id);
        fs::create_dir_all(&multi_dir).expect("multi dir");
        fs::write(
            multi_dir.join("SKILL.md"),
            format!(
                "---\nname: {}\ndescription: Multi version differing\n---\nMULTI_DIFF_5029\n",
                multi_latest.id
            ),
        )
        .expect("write multi differing");
        let diff_cols = discover_skill_collisions(
            &env.data_dir,
            &user_home,
            Some(&pid),
            Some(&env.workspace),
            true,
        );
        let multi_matches: Vec<&Value> = diff_cols
            .iter()
            .filter(|c| c["slug"] == multi_latest.id)
            .collect();
        assert_eq!(
            multi_matches.len(),
            1,
            "multi-version skill must produce exactly one collision entry: {multi_matches:?}"
        );
        assert_eq!(
            multi_matches[0]["productVersion"],
            json!(multi_latest.release.version)
        );
        fs::write(
            multi_dir.join("SKILL.md"),
            format!(
                "---\nname: {}\ndescription: {:?}\n---\n{}\n",
                multi_latest.parsed.name,
                multi_latest.parsed.description,
                multi_latest.parsed.instructions_md.trim()
            ),
        )
        .expect("write multi identical");
        let same_cols = discover_skill_collisions(
            &env.data_dir,
            &user_home,
            Some(&pid),
            Some(&env.workspace),
            true,
        );
        assert!(
            !same_cols.iter().any(|c| c["slug"] == multi_latest.id),
            "multi-version skill matching latest release must be suppressed: {same_cols:?}"
        );
        let _ = fs::remove_dir_all(&multi_dir);
    }

    let proj_ctx = ProjectSkillCatalogContext {
        data_dir: env.data_dir.clone(),
        project_id: pid.clone(),
        project_root: env.workspace.clone(),
    };
    let catalog_policy = AutoSkillsPolicy {
        enabled: true,
        max_skills: 24,
        byte_budget: MAX_AUTO_SKILLS_PROMPT_BYTES,
        pinned_skill_ids: Vec::new(),
        ..AutoSkillsPolicy::default()
    };
    let pin_user_policy = AutoSkillsPolicy {
        enabled: false,
        max_skills: 4,
        byte_budget: MAX_AUTO_SKILLS_PROMPT_BYTES,
        pinned_skill_ids: vec![user_slug.id.clone()],
        ..AutoSkillsPolicy::default()
    };
    let pin_proj_policy = AutoSkillsPolicy {
        enabled: false,
        max_skills: 4,
        byte_budget: MAX_AUTO_SKILLS_PROMPT_BYTES,
        pinned_skill_ids: vec![project_slug.id.clone()],
        ..AutoSkillsPolicy::default()
    };

    for provider in SupportedProvider::ALL {
        let id = provider.id();
        let (st, cmds) = http_req(
            port,
            Method::GET,
            &format!("/api/commands?projectId={pid}&provider={id}"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{cmds}");
        let arr = cmds.as_array().expect("cmds");
        let user_cmd = arr
            .iter()
            .find(|c| c["name"] == user_slug.id)
            .expect("user cmd");
        assert_ne!(user_cmd["description"], json!("User global override desc"));
        let proj_cmd = arr
            .iter()
            .find(|c| c["name"] == project_slug.id)
            .expect("proj cmd");
        assert_ne!(proj_cmd["description"], json!("Self-hosting override desc"));

        let user_inj = resolve_required_skills_for_turn_with_project(SkillsInjectionRequest {
            data_dir: &env.data_dir,
            workspace: SkillWorkspace::Project(&env.workspace),
            home_dir: Some(&user_home),
            provider: Some(provider),
            policy: &pin_user_policy,
            class_b_off: false,
            delivery_mode: &SkillDeliveryMode::InlineBody,
            project_context: Some(&proj_ctx),
        })
        .expect("default user slug injection");
        assert!(
            !user_inj.prompt_section.contains("USER_GLOBAL_BODY_5029"),
            "provider={id}: default must keep product skill"
        );
        let proj_inj = resolve_required_skills_for_turn_with_project(SkillsInjectionRequest {
            data_dir: &env.data_dir,
            workspace: SkillWorkspace::Project(&env.workspace),
            home_dir: Some(&user_home),
            provider: Some(provider),
            policy: &pin_proj_policy,
            class_b_off: false,
            delivery_mode: &SkillDeliveryMode::InlineBody,
            project_context: Some(&proj_ctx),
        })
        .expect("default project slug injection");
        assert!(
            !proj_inj
                .prompt_section
                .contains("SELF_HOSTING_PROJECT_BODY_5029"),
            "provider={id}: default must keep product skill"
        );
    }

    let db_for_cmds = Arc::new(
        af_desk_db::DeskDb::open(&env.data_dir.join("agentflow.db"), Some(&migrations_dir()))
            .expect("open server db for commands"),
    );
    let (cmd_sess, _) = db_for_cmds
        .create_session(
            &json!({
                "projectId": pid,
                "provider": SupportedProvider::ALL[0].id(),
                "role": "worker",
                "purpose": af_desk_db::WORK_SESSION_PURPOSE,
                "cwd": env.workspace,
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("cmd session");
    for url in [
        format!("/api/projects/{pid}/commands"),
        format!("/api/sessions/{}/commands", cmd_sess.id),
    ] {
        let (st, cmds) = http_req(port, Method::GET, &url, None).await;
        assert_eq!(st, StatusCode::OK, "url={url} body={cmds}");
        let entry = cmds
            .as_array()
            .expect("cmds")
            .iter()
            .find(|c| c["name"] == user_slug.id)
            .expect("colliding user slug must remain visible with default product entry");
        assert_ne!(entry["description"], json!("User global override desc"));
    }

    let (st, opt_user) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({"skillSourceChoices": {(&user_slug.id): "user"}})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{opt_user}");
    for provider in SupportedProvider::ALL {
        let id = provider.id();
        let (st, cmds) = http_req(
            port,
            Method::GET,
            &format!("/api/commands?projectId={pid}&provider={id}"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{cmds}");
        let user_cmd = cmds
            .as_array()
            .expect("cmds")
            .iter()
            .find(|c| c["name"] == user_slug.id)
            .expect("user override cmd");
        assert_eq!(user_cmd["description"], json!("User global override desc"));

        let user_inj = resolve_required_skills_for_turn_with_project(SkillsInjectionRequest {
            data_dir: &env.data_dir,
            workspace: SkillWorkspace::Project(&env.workspace),
            home_dir: Some(&user_home),
            provider: Some(provider),
            policy: &pin_user_policy,
            class_b_off: false,
            delivery_mode: &SkillDeliveryMode::InlineBody,
            project_context: Some(&proj_ctx),
        })
        .expect("user override injection");
        assert!(
            user_inj.prompt_section.contains("USER_GLOBAL_BODY_5029"),
            "provider={id}: user override body missing: {}",
            user_inj.prompt_section
        );
        assert!(
            user_inj
                .pin_diagnostics
                .iter()
                .any(|d| d.reason == "user_override_selected"),
            "provider={id}: missing user_override_selected diagnostic"
        );
        let cat = resolve_worker_product_skill_catalog_for_turn(WorkerSkillCatalogTurnOptions {
            scope_key: "scope-5029-user",
            provider: Some(provider),
            policy: &catalog_policy,
            class_b_off: false,
            project_context: Some(&proj_ctx),
            data_dir: Some(&env.data_dir),
            home_dir: Some(&user_home),
        });
        if provider.skill_transport() == af_desk_server::providers::SkillTransport::Host {
            assert!(
                cat.is_none(),
                "provider={id}: host transport skips MCP catalog"
            );
        } else {
            let cat = cat.expect("catalog");
            let user_entry = cat
                .entries
                .iter()
                .find(|e| e.id == user_slug.id)
                .expect("user override entry must be present in MCP catalog");
            assert_eq!(
                user_entry.source, USER_OVERRIDE_CATALOG_SOURCE,
                "provider={id}: overridden user skill must use user_override source"
            );
            assert!(
                !cat.entries.iter().any(|e| {
                    e.id == user_slug.id
                        && e.source
                            == af_skill_bundle::auto_resolve::EMBEDDED_REVIEWED_CATALOG_SOURCE
                }),
                "provider={id}: overridden user skill must omit embedded catalog entry"
            );
        }
    }

    let (st, proj_pin_product) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "projects": {
                (&pid): {
                    "skillSourceChoices": { (&user_slug.id): "product" }
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{proj_pin_product}");
    let pinned_product_inj =
        resolve_required_skills_for_turn_with_project(SkillsInjectionRequest {
            data_dir: &env.data_dir,
            workspace: SkillWorkspace::Project(&env.workspace),
            home_dir: Some(&user_home),
            provider: Some(SupportedProvider::ALL[0]),
            policy: &pin_user_policy,
            class_b_off: false,
            delivery_mode: &SkillDeliveryMode::InlineBody,
            project_context: Some(&proj_ctx),
        })
        .expect("project explicit product overrides global user");
    assert!(
        !pinned_product_inj
            .prompt_section
            .contains("USER_GLOBAL_BODY_5029")
    );
    let (st, proj_clear_to_global) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "projects": {
                (&pid): {
                    "skillSourceChoices": { (&user_slug.id): null }
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{proj_clear_to_global}");
    let back_to_global_user =
        resolve_required_skills_for_turn_with_project(SkillsInjectionRequest {
            data_dir: &env.data_dir,
            workspace: SkillWorkspace::Project(&env.workspace),
            home_dir: Some(&user_home),
            provider: Some(SupportedProvider::ALL[0]),
            policy: &pin_user_policy,
            class_b_off: false,
            delivery_mode: &SkillDeliveryMode::InlineBody,
            project_context: Some(&proj_ctx),
        })
        .expect("clearing project choice restores global user");
    assert!(
        back_to_global_user
            .prompt_section
            .contains("USER_GLOBAL_BODY_5029")
    );

    let (st, cancel_user) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({"skillSourceChoices": {(&user_slug.id): null}})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{cancel_user}");
    let restored_user_inj = resolve_required_skills_for_turn_with_project(SkillsInjectionRequest {
        data_dir: &env.data_dir,
        workspace: SkillWorkspace::Project(&env.workspace),
        home_dir: Some(&user_home),
        provider: Some(SupportedProvider::ALL[0]),
        policy: &pin_user_policy,
        class_b_off: false,
        delivery_mode: &SkillDeliveryMode::InlineBody,
        project_context: Some(&proj_ctx),
    })
    .expect("restored product injection");
    assert!(
        !restored_user_inj
            .prompt_section
            .contains("USER_GLOBAL_BODY_5029")
    );

    let (st, opt_proj_only) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "projects": {
                (&pid): {
                    "skillSourceChoices": { (&project_slug.id): "project" }
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{opt_proj_only}");
    let unapproved_proj_inj =
        resolve_required_skills_for_turn_with_project(SkillsInjectionRequest {
            data_dir: &env.data_dir,
            workspace: SkillWorkspace::Project(&env.workspace),
            home_dir: Some(&user_home),
            provider: Some(SupportedProvider::ALL[0]),
            policy: &pin_proj_policy,
            class_b_off: false,
            delivery_mode: &SkillDeliveryMode::InlineBody,
            project_context: Some(&proj_ctx),
        })
        .expect("unapproved project override falls back to product");
    assert!(
        !unapproved_proj_inj
            .prompt_section
            .contains("SELF_HOSTING_PROJECT_BODY_5029"),
        "unapproved repo skill must never override product skill"
    );

    let (st, skills_with_proj_opt) = http_req(
        port,
        Method::GET,
        &format!("/api/agent-config/skills?projectId={pid}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{skills_with_proj_opt}");
    let approvals: Vec<Value> = skills_with_proj_opt["projectTrust"]["candidates"]
        .as_array()
        .expect("candidates")
        .iter()
        .filter(|c| {
            c["approval"]["slug"] == project_slug.id || c["approval"]["slug"] == "sibling-guide"
        })
        .map(|c| c["approval"].clone())
        .collect();
    assert_eq!(approvals.len(), 2, "{skills_with_proj_opt}");
    let (st, approve_resp) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "projects": {
                (&pid): {
                    "skillSourceChoices": { (&project_slug.id): "project" },
                    "approvedSkills": approvals,
                    "approvedSkillsVersion": 0
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{approve_resp}");

    let db = Arc::new(
        af_desk_db::DeskDb::open(&env.data_dir.join("agentflow.db"), Some(&migrations_dir()))
            .expect("open server db"),
    );
    let mut exposure_to_persist = Vec::new();
    for provider in SupportedProvider::ALL {
        let id = provider.id();
        let (st, cmds) = http_req(
            port,
            Method::GET,
            &format!("/api/commands?projectId={pid}&provider={id}"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{cmds}");
        let proj_cmd = cmds
            .as_array()
            .expect("cmds")
            .iter()
            .find(|c| c["name"] == project_slug.id)
            .expect("project override cmd");
        assert_eq!(proj_cmd["description"], json!("Self-hosting override desc"));

        let proj_inj = resolve_required_skills_for_turn_with_project(SkillsInjectionRequest {
            data_dir: &env.data_dir,
            workspace: SkillWorkspace::Project(&env.workspace),
            home_dir: Some(&user_home),
            provider: Some(provider),
            policy: &pin_proj_policy,
            class_b_off: false,
            delivery_mode: &SkillDeliveryMode::InlineBody,
            project_context: Some(&proj_ctx),
        })
        .expect("approved project override injection");
        assert!(
            proj_inj
                .prompt_section
                .contains("SELF_HOSTING_PROJECT_BODY_5029"),
            "provider={id}: project override body missing: {}",
            proj_inj.prompt_section
        );
        assert!(
            proj_inj
                .pin_diagnostics
                .iter()
                .any(|d| d.reason == "project_override_selected"),
            "provider={id}: missing project_override_selected diagnostic"
        );
        if exposure_to_persist.is_empty() {
            exposure_to_persist = proj_inj.exposed_project_approvals.clone();
        }
        let cat = resolve_worker_product_skill_catalog_for_turn(WorkerSkillCatalogTurnOptions {
            scope_key: "scope-5029-proj",
            provider: Some(provider),
            policy: &catalog_policy,
            class_b_off: false,
            project_context: Some(&proj_ctx),
            data_dir: Some(&env.data_dir),
            home_dir: Some(&user_home),
        });
        if provider.skill_transport() == af_desk_server::providers::SkillTransport::Host {
            assert!(
                cat.is_none(),
                "provider={id}: host transport skips MCP catalog"
            );
        } else {
            let cat = cat.expect("catalog");
            let entry = cat
                .entries
                .iter()
                .find(|e| e.id == project_slug.id)
                .expect("overridden project entry in catalog");
            assert_eq!(entry.source, PROJECT_APPROVED_CATALOG_SOURCE);
            assert!(
                cat.entries
                    .iter()
                    .any(|e| e.id == "sibling-guide" && e.source == PROJECT_APPROVED_CATALOG_SOURCE)
            );
        }
    }
    assert!(!exposure_to_persist.is_empty());

    let (reseed_sess, _) = db
        .create_session(
            &json!({
                "projectId": pid,
                "provider": SupportedProvider::ALL[0].id(),
                "role": "worker",
                "purpose": af_desk_db::WORK_SESSION_PURPOSE,
                "cwd": env.workspace,
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("reseed session");
    persist_project_skill_exposures(
        &env.data_dir,
        &reseed_sess.id,
        "tok-5029",
        &exposure_to_persist,
    )
    .expect("persist exposure");
    assert!(!resume_token_needs_project_skill_reseed(
        &db,
        &env.data_dir,
        &reseed_sess.id,
        Some(&pid),
        "tok-5029",
    ));

    let (st, cancel_proj) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "projects": {
                (&pid): {
                    "skillSourceChoices": { (&project_slug.id): "product" }
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{cancel_proj}");
    assert!(resume_token_needs_project_skill_reseed(
        &db,
        &env.data_dir,
        &reseed_sess.id,
        Some(&pid),
        "tok-5029",
    ));
    let mcp_provider = SupportedProvider::ALL
        .into_iter()
        .find(|p| p.skill_transport() != af_desk_server::providers::SkillTransport::Host)
        .expect("mcp provider");
    let cat_after_cancel =
        resolve_worker_product_skill_catalog_for_turn(WorkerSkillCatalogTurnOptions {
            scope_key: "scope-5029-after-cancel",
            provider: Some(mcp_provider),
            policy: &catalog_policy,
            class_b_off: false,
            project_context: Some(&proj_ctx),
            data_dir: Some(&env.data_dir),
            home_dir: Some(&user_home),
        })
        .expect("catalog after cancel");
    let restored_entry = cat_after_cancel
        .entries
        .iter()
        .find(|e| e.id == project_slug.id)
        .expect("restored product entry");
    assert_ne!(restored_entry.source, PROJECT_APPROVED_CATALOG_SOURCE);
    assert!(
        cat_after_cancel
            .entries
            .iter()
            .any(|e| e.id == "sibling-guide" && e.source == PROJECT_APPROVED_CATALOG_SOURCE),
        "canceling collision override must not drop unrelated approved sibling"
    );

    let atomic_ws = env.root.join("atomic-ws");
    fs::create_dir_all(atomic_ws.join(".agent-flow/skills").join(&project_slug.id))
        .expect("atomic skill dir");
    let atomic_raw = format!(
        "---\nname: {}\ndescription: Atomic override desc\n---\nATOMIC_BODY_5029\n",
        project_slug.id
    );
    fs::write(
        atomic_ws
            .join(".agent-flow/skills")
            .join(&project_slug.id)
            .join("SKILL.md"),
        &atomic_raw,
    )
    .expect("write atomic skill");
    let (st, atomic_proj) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({"name":"AtomicSelfHost","path":atomic_ws})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{atomic_proj}");
    let pid_atomic = atomic_proj["project"]["id"].as_str().unwrap().to_string();
    let atomic_sha = format!(
        "sha256:{}",
        af_skill_bundle::tree::sha256_lower_hex(atomic_raw.as_bytes())
    );
    let atomic_canon = fs::canonicalize(&atomic_ws).expect("canonical atomic ws");
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let ino = fs::metadata(&atomic_canon).expect("atomic meta").ino();
        let atomic_scope = af_skill_bundle::tree::sha256_lower_hex(
            format!("{pid_atomic}\0{}\0{ino}", atomic_canon.to_string_lossy()).as_bytes(),
        );
        let (st, atomic_resp) = http_req(
            port,
            Method::PATCH,
            "/api/settings",
            Some(json!({
                "projects": {
                    (&pid_atomic): {
                        "skillSourceChoices": { (&project_slug.id): "project" },
                        "approvedSkills": [{
                            "slug": project_slug.id,
                            "source": ".agent-flow/skills",
                            "sha256": atomic_sha,
                            "scope": atomic_scope
                        }],
                        "approvedSkillsVersion": 0
                    }
                }
            })),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::OK,
            "single PATCH atomic approval: {atomic_resp}"
        );
    }

    srv.shutdown().await;
}
