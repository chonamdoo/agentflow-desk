#![forbid(unsafe_code)]

#[path = "../src/test_server_bin.rs"]
mod test_server_bin;

use std::io::BufRead;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

use desk_gpui::project_home_confirm::{
    PreSendReadiness, build_group_room_target_summary, build_home_target_summary,
    build_personal_bot_target_summary, build_project_target_summary, evaluate_pre_send_readiness,
};
use desk_gpui::project_home_starters::{
    Chat, ComposerAttachment, ComposerAttachmentKind, ComposerBuffer, DraftTargetKey,
    IsolatedComposerDraft, IsolatedDraftStore, Origin, PaneDraftChange, StarterModalResolveOutcome,
    StarterResolutionMode, StarterTapOutcome, classify_pane_draft_change, handle_starter_tap,
    home_starter_cards, project_neutral_starter_cards, resolve_pending_starter_slot,
    resolve_project_thread_target, resolve_thread_draft_owner, should_show_append_action,
    undo_last_starter_apply,
};
use desk_protocol::{
    CreateBotRequest, CreateRoomRequest, DeskClient, DeskConfig, StartSessionOutcome,
    StartSessionRequest,
};

struct TempServer {
    child: Child,
    home: PathBuf,
    url: String,
    token: String,
}

impl Drop for TempServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

fn spawn_real_server() -> TempServer {
    spawn_real_server_with_provider_stub(false)
}

fn write_turnless_claude_stub(home: &std::path::Path) -> PathBuf {
    let bin_dir = home.join("bin");
    std::fs::create_dir_all(&bin_dir).expect("create stub bin dir");
    let claude_bin = bin_dir.join("claude");
    let discovery = serde_json::json!({
        "type": "control_response",
        "response": {
            "subtype": "success", "request_id": "req_1",
            "response": { "models": [{ "value": "claude-stub-1197", "displayName": "Stub" }] }
        }
    });
    std::fs::write(
        &claude_bin,
        format!("#!/bin/sh\nread -r line\nprintf '%s\\n' '{discovery}'\n"),
    )
    .expect("write turnless claude stub");
    std::fs::set_permissions(&claude_bin, std::fs::Permissions::from_mode(0o755))
        .expect("chmod claude stub");
    claude_bin
}

fn spawn_real_server_with_provider_stub(provider_stub: bool) -> TempServer {
    let bin = test_server_bin::af_desk_server_bin();
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let home = std::env::temp_dir().join(format!(
        "af-1193-gpui-journey-{}-{seq}-{nanos}",
        std::process::id()
    ));
    let lock_dir = home.join("lock");
    let data_dir = home.join("data");
    let xdg_config = home.join(".config");
    let xdg_data = home.join(".local/share");
    let xdg_state = home.join(".local/state");
    let xdg_cache = home.join(".cache");
    let codeden_home = home.join(".codeden");
    for dir in [
        &lock_dir,
        &data_dir,
        &xdg_config,
        &xdg_data,
        &xdg_state,
        &xdg_cache,
        &codeden_home,
    ] {
        std::fs::create_dir_all(dir).expect("create isolated server dir");
    }
    let migrations_dir = test_server_bin::migrations_dir();
    assert!(
        migrations_dir.is_dir(),
        "migrations_dir missing: {}",
        migrations_dir.display()
    );
    let token = format!("af-1193-gpui-token-{seq}-{nanos}");
    let claude_stub = if provider_stub {
        write_turnless_claude_stub(&home)
    } else {
        home.join("absent-claude")
    };

    let child = Command::new(&bin)
        .env("AFDESK_TEST_PROVIDER_BIN", &claude_stub)
        .env("HOME", &home)
        .env("AFDESK_HOME", &home)
        .env("AF_DESK_HOME", &home)
        .env("XDG_CONFIG_HOME", &xdg_config)
        .env("XDG_DATA_HOME", &xdg_data)
        .env("XDG_STATE_HOME", &xdg_state)
        .env("XDG_CACHE_HOME", &xdg_cache)
        .env("CODEDEN_HOME", &codeden_home)
        .env(
            "AFDESK_TAILSCALE_BIN",
            "/nonexistent/af-privacy-guard-tailscale",
        )
        .env("AFDESK_TEST", "1")
        .env_remove("AF_BIN")
        .env("AGENT_FLOW_STATE_ROOT", &data_dir)
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
        .env("AFDESK_DISABLE_ROUTINE_SCHEDULER", "1")
        .env("AFDESK_DISABLE_STORAGE_MAINTENANCE", "1")
        .env("AFDESK_TEST_DISCOVERY_BIN_CLAUDE", &claude_stub)
        .env("AFDESK_TEST_DISCOVERY_BIN_CODEX", home.join("absent-codex"))
        .env("AFDESK_TEST_DISCOVERY_BIN_AGY", home.join("absent-agy"))
        .env("NO_PROXY", "127.0.0.1,localhost,::1")
        .env("no_proxy", "127.0.0.1,localhost,::1")
        .arg("--host")
        .arg("127.0.0.1")
        .arg("--port")
        .arg("0")
        .arg("--lock-home")
        .arg(&lock_dir)
        .arg("--data-dir")
        .arg(&data_dir)
        .arg("--migrations-dir")
        .arg(&migrations_dir)
        .env("AFDESK_TOKEN", &token)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn af-desk-server");

    let mut server = TempServer {
        child,
        home,
        url: String::new(),
        token,
    };
    let stdout = server.child.stdout.take().expect("server stdout");
    let mut reader = std::io::BufReader::new(stdout);
    let mut line = String::new();
    let mut bound_url = None;
    for _ in 0..40 {
        line.clear();
        let n = reader.read_line(&mut line).expect("read server ready line");
        if n == 0 {
            break;
        }
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(line.trim())
            && val.get("ready").and_then(serde_json::Value::as_bool) == Some(true)
            && let Some(u) = val.get("url").and_then(serde_json::Value::as_str)
        {
            bound_url = Some(u.to_string());
            break;
        }
    }
    server.url = bound_url.expect("af-desk-server did not emit ready JSON");
    server
}

#[tokio::test(flavor = "current_thread")]
async fn real_server_mac_only_the_selected_unlabelled_connector_is_removed() {
    let server = spawn_real_server();
    let config = DeskConfig::new(server.url.clone(), server.token.clone()).expect("desk config");
    let client = DeskClient::new(config).expect("desk client");

    let kind = desk_protocol::ExternalConnectorKind::Gmail;
    let ids = ["mac-connection-a", "mac-connection-b"];
    for id in ids {
        let created = client
            .upsert_unified_connector(&desk_protocol::UpsertConnectorRequest {
                id: id.to_owned(),
                kind,
                label: "수신함".into(),
                transport_mode: kind.default_transport(),
                account_label: None,
                allowlist: None,
                secrets: None,
            })
            .await
            .expect("create isolated connector");
        assert_eq!(created.id, id);
    }
    let before = client
        .list_unified_connectors()
        .await
        .expect("list connected accounts");
    let matching: Vec<_> = before
        .connectors
        .iter()
        .filter(|item| ids.contains(&item.id.as_str()))
        .collect();
    assert_eq!(matching.len(), 2);
    assert_eq!(matching[0].label, matching[1].label);
    assert!(matching.iter().all(|item| {
        item.account_label
            .as_deref()
            .is_none_or(|value| value.trim().is_empty())
    }));
    client
        .delete_unified_connector(ids[1])
        .await
        .expect("unlink selected account");
    let after = client
        .list_unified_connectors()
        .await
        .expect("reopen connections");
    assert!(after.connectors.iter().any(|item| item.id == ids[0]));
    assert!(!after.connectors.iter().any(|item| item.id == ids[1]));
}

fn sample_attachment(name: &str) -> ComposerAttachment {
    ComposerAttachment {
        path: PathBuf::from(format!("/tmp/{name}")),
        name: name.to_string(),
        size_bytes: 256,
        kind: ComposerAttachmentKind::File,
        media_type: "text/plain".to_string(),
    }
}

#[test]
fn real_server_phase_a_project_home_read_paths_create_zero_sessions() {
    let srv = spawn_real_server();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let config = DeskConfig::new(srv.url.clone(), srv.token.clone()).expect("desk config");
    let client = DeskClient::new(config).expect("desk client");

    let initial = rt
        .block_on(client.get_snapshot())
        .expect("GET /api/snapshot from real af-desk-server");
    assert_eq!(initial.sessions.len(), 0);

    let project_dir = srv.home.join("neutral-workspace");
    std::fs::create_dir_all(&project_dir).expect("create project_dir");
    let project_path = project_dir.to_str().expect("project path utf8");
    let create_body = serde_json::json!({
        "name": "중립 프로젝트",
        "source": {
            "type": "local",
            "path": project_path
        }
    })
    .to_string();
    let create_out = Command::new("curl")
        .args(["--disable", "--noproxy", "*"])
        .arg("-fsS")
        .arg("-X")
        .arg("POST")
        .arg("-H")
        .arg(format!("Authorization: Bearer {}", srv.token))
        .arg("-H")
        .arg("Content-Type: application/json")
        .arg("-d")
        .arg(&create_body)
        .arg(format!("{}/api/projects", srv.url))
        .output()
        .expect("POST /api/projects via curl");
    assert!(
        create_out.status.success(),
        "POST /api/projects failed: {}",
        String::from_utf8_lossy(&create_out.stderr)
    );
    let created: serde_json::Value =
        serde_json::from_slice(&create_out.stdout).expect("parse created project JSON");
    let added_id = created
        .get("project")
        .and_then(|p| p.get("id"))
        .or_else(|| created.get("id"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_string)
        .expect("created project id");

    let reviewer_bot = rt
        .block_on(client.create_bot(&CreateBotRequest {
            slug: "phase-a-reviewer".to_string(),
            display_name: "리뷰 도우미".to_string(),
            kind: "specialist".to_string(),
            role: "coding".to_string(),
            autonomy_level: 1,
            write_mode: Some("read_only".to_string()),
            exec_host_id: Some("local".to_string()),
            ..Default::default()
        }))
        .expect("POST /api/bots reviewer");
    let organizer_bot = rt
        .block_on(client.create_bot(&CreateBotRequest {
            slug: "phase-a-organizer".to_string(),
            display_name: "정리 도우미".to_string(),
            kind: "specialist".to_string(),
            role: "coding".to_string(),
            autonomy_level: 1,
            write_mode: Some("read_only".to_string()),
            exec_host_id: Some("local".to_string()),
            ..Default::default()
        }))
        .expect("POST /api/bots organizer");
    let created_room = rt
        .block_on(client.create_room(&CreateRoomRequest {
            room_id: None,
            name: "Phase A 협업 방".to_string(),
            mode: "pipeline".to_string(),
            coordinator_bot_id: Some(reviewer_bot.bot_id.clone()),
            member_bot_ids: vec![reviewer_bot.bot_id.clone(), organizer_bot.bot_id.clone()],
            max_hops: Some(4),
            starter_prompt: None,
        }))
        .expect("POST /api/bots/rooms group room");

    let bots = rt
        .block_on(client.list_bots())
        .expect("GET /api/bots from real af-desk-server");
    let rooms = rt
        .block_on(client.list_rooms(None))
        .expect("GET /api/bots/rooms from real af-desk-server");
    let snapshot = rt
        .block_on(client.get_snapshot())
        .expect("GET /api/snapshot after neutral project/bot/room creation");

    let live_project = snapshot
        .projects
        .iter()
        .find(|p| p.id == added_id)
        .expect("created non-GitHub project in live snapshot");
    assert!(!live_project.is_git_repo);

    let neutral_cards = project_neutral_starter_cards();
    assert_eq!(neutral_cards.len(), 3);
    for card in neutral_cards {
        assert!(!card.title.contains("PR"));
        assert!(!card.title.contains("코드"));
    }

    let home_summary = build_home_target_summary(None);
    assert_eq!(
        evaluate_pre_send_readiness(true, true, false, &home_summary),
        PreSendReadiness::Ready
    );
    assert_eq!(
        evaluate_pre_send_readiness(false, true, false, &home_summary),
        PreSendReadiness::BlockedOffline
    );
    assert_eq!(
        evaluate_pre_send_readiness(true, true, true, &home_summary),
        PreSendReadiness::BlockedEstop
    );

    let project_summary = build_project_target_summary(
        &live_project.id,
        &live_project.name,
        live_project.default_branch.as_deref(),
        false,
    );
    assert_eq!(project_summary.recipient_label, live_project.name);
    assert_eq!(
        evaluate_pre_send_readiness(true, true, false, &project_summary),
        PreSendReadiness::Ready
    );

    let live_reviewer = bots
        .iter()
        .find(|b| b.bot_id == reviewer_bot.bot_id)
        .expect("reviewer bot listed");
    let bot_summary = build_personal_bot_target_summary(
        &live_reviewer.bot_id,
        &live_reviewer.display_name,
        &live_reviewer.role,
    );
    assert_eq!(bot_summary.audience_label, "리뷰 도우미 (1:1 대화)");
    assert_eq!(bot_summary.replier_label, "답장: 리뷰 도우미");

    let live_room = rooms
        .iter()
        .find(|r| r.room_id == created_room.room_id)
        .expect("group room listed");
    let readers: Vec<String> = live_room
        .member_bot_ids()
        .into_iter()
        .map(|member_id| {
            bots.iter()
                .find(|b| b.bot_id == member_id)
                .map(|b| b.display_name.clone())
                .unwrap_or(member_id)
        })
        .collect();
    let replier_name = live_room
        .coordinator_bot_id
        .as_deref()
        .and_then(|cid| bots.iter().find(|b| b.bot_id == cid))
        .map(|b| b.display_name.clone())
        .unwrap_or_default();
    let group_summary =
        build_group_room_target_summary(&live_room.room_id, &live_room.name, readers, replier_name);
    assert_eq!(group_summary.recipient_label, "Phase A 협업 방");
    assert!(group_summary.audience_label.contains("리뷰 도우미"));
    assert!(group_summary.audience_label.contains("정리 도우미"));
    assert!(group_summary.audience_label.contains("모두에게 공개"));
    assert_eq!(group_summary.replier_label, "답장: 리뷰 도우미");

    let project_target = DraftTargetKey::Project(live_project.id.clone());
    let mut composer = ComposerBuffer::new();
    let mut attachments: Vec<ComposerAttachment> = Vec::new();
    let mut undo_slot = None;

    let direct = handle_starter_tap(
        project_target.clone(),
        &neutral_cards[0],
        &mut composer,
        &attachments,
        &mut undo_slot,
    );
    assert_eq!(direct, StarterTapOutcome::AppliedDirectly);
    assert!(!composer.text().is_empty());
    assert!(undo_last_starter_apply(
        &project_target,
        &mut composer,
        &attachments,
        &mut undo_slot,
    ));
    assert_eq!(composer.text(), "");

    composer.replace_text_in_range(None, "기존 메모");
    attachments.push(sample_attachment("memo.txt"));
    let confirm = handle_starter_tap(
        project_target.clone(),
        &home_starter_cards()[0],
        &mut composer,
        &attachments,
        &mut undo_slot,
    );
    let pending = match confirm {
        StarterTapOutcome::NeedsProtectionConfirm(p) => p,
        other => panic!("expected protection confirm, got {other:?}"),
    };
    assert!(should_show_append_action(&pending));

    let mut pending_slot = Some(pending.clone());
    let appended = resolve_pending_starter_slot(
        &mut pending_slot,
        &project_target,
        Some(StarterResolutionMode::Append),
        &mut composer,
        &attachments,
        &mut undo_slot,
    );
    assert_eq!(appended, StarterModalResolveOutcome::Applied);
    assert!(pending_slot.is_none());
    assert!(composer.text().starts_with("기존 메모\n"));
    assert_eq!(attachments.len(), 1);
    assert!(undo_last_starter_apply(
        &project_target,
        &mut composer,
        &attachments,
        &mut undo_slot,
    ));
    assert_eq!(composer.text(), "기존 메모");

    let mut overwrite_slot = Some(pending);
    assert_eq!(
        resolve_pending_starter_slot(
            &mut overwrite_slot,
            &project_target,
            Some(StarterResolutionMode::Overwrite),
            &mut composer,
            &attachments,
            &mut undo_slot,
        ),
        StarterModalResolveOutcome::Applied
    );
    composer.replace_text_in_range(None, " 사용자 추가 편집");
    let edited_after_starter = composer.text().to_string();
    assert!(!undo_last_starter_apply(
        &project_target,
        &mut composer,
        &attachments,
        &mut undo_slot,
    ));
    assert_eq!(composer.text(), edited_after_starter);

    let mut store = IsolatedDraftStore::new();
    let mut isolated_composer = ComposerBuffer::new();
    let mut isolated_attachments = vec![sample_attachment("home-initial.txt")];
    isolated_composer.replace_text_in_range(None, "초기 홈 초안");

    let session_a = resolve_project_thread_target(
        Some(live_project.id.as_str()),
        Some("session-a"),
        None,
        false,
    );
    let session_b = resolve_project_thread_target(
        Some(live_project.id.as_str()),
        Some("session-b"),
        None,
        false,
    );
    assert!(store.switch_target(
        project_target.clone(),
        &mut isolated_composer,
        &mut isolated_attachments,
    ));
    assert_eq!(isolated_composer.text(), "");
    isolated_composer.replace_text_in_range(None, "프로젝트 초안");

    assert!(store.switch_target(
        session_a.clone(),
        &mut isolated_composer,
        &mut isolated_attachments,
    ));
    isolated_composer.replace_text_in_range(None, "세션 A 초안");

    assert!(store.switch_target(
        session_b.clone(),
        &mut isolated_composer,
        &mut isolated_attachments,
    ));
    isolated_composer.replace_text_in_range(None, "세션 B 초안");

    assert!(store.switch_target(
        DraftTargetKey::Bot(live_reviewer.bot_id.clone()),
        &mut isolated_composer,
        &mut isolated_attachments,
    ));
    isolated_composer.replace_text_in_range(None, "개인 봇 초안");

    assert!(store.switch_target(
        DraftTargetKey::Room(live_room.room_id.clone()),
        &mut isolated_composer,
        &mut isolated_attachments,
    ));
    isolated_composer.replace_text_in_range(None, "그룹 방 초안");

    assert!(store.switch_target(
        DraftTargetKey::Home,
        &mut isolated_composer,
        &mut isolated_attachments,
    ));
    assert_eq!(isolated_composer.text(), "초기 홈 초안");
    assert_eq!(isolated_attachments.len(), 1);

    assert!(store.switch_target(
        project_target,
        &mut isolated_composer,
        &mut isolated_attachments,
    ));
    assert_eq!(isolated_composer.text(), "프로젝트 초안");

    assert!(store.switch_target(session_a, &mut isolated_composer, &mut isolated_attachments));
    assert_eq!(isolated_composer.text(), "세션 A 초안");

    assert!(store.switch_target(session_b, &mut isolated_composer, &mut isolated_attachments));
    assert_eq!(isolated_composer.text(), "세션 B 초안");

    assert!(store.switch_target(
        DraftTargetKey::Bot(live_reviewer.bot_id.clone()),
        &mut isolated_composer,
        &mut isolated_attachments,
    ));
    assert_eq!(isolated_composer.text(), "개인 봇 초안");

    assert!(store.switch_target(
        DraftTargetKey::Room(live_room.room_id.clone()),
        &mut isolated_composer,
        &mut isolated_attachments,
    ));
    assert_eq!(isolated_composer.text(), "그룹 방 초안");

    let final_snapshot = rt
        .block_on(client.get_snapshot())
        .expect("GET /api/snapshot final zero-session check");
    assert_eq!(final_snapshot.sessions.len(), 0);
}

#[tokio::test(flavor = "current_thread")]
async fn real_server_mac_only_the_confirmed_bot_pauses_and_resumes() {
    let server = spawn_real_server();
    let config = DeskConfig::new(server.url.clone(), server.token.clone()).expect("desk config");
    let client = DeskClient::new(config).expect("desk client");
    let request = |name: &str| CreateBotRequest {
        slug: name.to_owned(),
        display_name: name.to_owned(),
        kind: "specialist".into(),
        role: "coding".into(),
        autonomy_level: 1,
        write_mode: Some("read_only".into()),
        exec_host_id: Some("local".into()),
        ..Default::default()
    };
    let selected = client
        .create_bot(&request("mac-selected"))
        .await
        .expect("create target");
    let other = client
        .create_bot(&request("mac-other"))
        .await
        .expect("create control");
    for state in ["paused", "active"] {
        client
            .patch_bot(
                &selected.bot_id,
                &desk_protocol::BotPatchRequest {
                    state: Some(state.into()),
                    ..Default::default()
                },
            )
            .await
            .expect("toggle selected bot");
        let bots = client.list_bots().await.expect("reopen bots");
        let target = bots
            .iter()
            .find(|b| b.bot_id == selected.bot_id)
            .expect("selected");
        let control = bots
            .iter()
            .find(|b| b.bot_id == other.bot_id)
            .expect("other");
        assert_eq!(target.state, state);
        assert_eq!(control.state, other.state);
    }
}

fn create_local_project(srv: &TempServer, dir_name: &str, name: &str) -> String {
    let project_dir = srv.home.join(dir_name);
    std::fs::create_dir_all(&project_dir).expect("create project_dir");
    let body = serde_json::json!({
        "name": name,
        "source": { "type": "local", "path": project_dir.to_str().expect("project path utf8") }
    })
    .to_string();
    let out = Command::new("curl")
        .args(["--disable", "--noproxy", "*"])
        .arg("-fsS")
        .arg("-X")
        .arg("POST")
        .arg("-H")
        .arg(format!("Authorization: Bearer {}", srv.token))
        .arg("-H")
        .arg("Content-Type: application/json")
        .arg("-d")
        .arg(&body)
        .arg(format!("{}/api/projects", srv.url))
        .output()
        .expect("POST /api/projects via curl");
    assert!(
        out.status.success(),
        "POST /api/projects failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let created: serde_json::Value =
        serde_json::from_slice(&out.stdout).expect("parse created project JSON");
    created
        .get("project")
        .and_then(|p| p.get("id"))
        .or_else(|| created.get("id"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_string)
        .expect("created project id")
}

#[tokio::test(flavor = "current_thread")]
async fn real_server_mac_calendar_uses_the_requested_display_offset() {
    let server = spawn_real_server();
    let config = DeskConfig::new(server.url.clone(), server.token.clone()).expect("desk config");
    let client = DeskClient::new(config).expect("desk client");

    let start = 1_764_000_000_000_i64;
    let end = start + 86_400_000;
    for (minutes, zone) in [
        (540, "Asia/Seoul"),
        (-210, "UTC-03:30"),
        (345, "UTC+05:45"),
        (0, "UTC"),
    ] {
        let calendar = client
            .get_schedule_calendar(start, end, minutes, 20)
            .await
            .expect("load calendar");
        assert_eq!(calendar.timezone, zone);
        assert_eq!((calendar.start_ms, calendar.end_ms), (start, end));
    }
}

fn start_turnless_project_session(
    rt: &tokio::runtime::Runtime,
    client: &DeskClient,
    project_id: &str,
    title: &str,
) -> String {
    let outcome = rt
        .block_on(client.start_session(&StartSessionRequest {
            project_id: Some(project_id.to_string()),
            provider: Some("claude".to_string()),
            title: Some(title.to_string()),
            create_worktree: Some(false),
            ..Default::default()
        }))
        .expect("POST /api/sessions without a turn");
    let StartSessionOutcome::Started { session_id, .. } = outcome else {
        panic!("project session was not created: {outcome:?}");
    };
    session_id
}

#[test]
fn real_server_home_bot_home_and_same_project_session_switches_restore_owned_drafts() {
    let srv = spawn_real_server_with_provider_stub(true);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let config = DeskConfig::new(srv.url.clone(), srv.token.clone()).expect("desk config");
    let client = DeskClient::new(config).expect("desk client");

    let project_id = create_local_project(&srv, "draft-owner-workspace", "초안 소유 프로젝트");
    let create_draft_bot = |slug: &str, display_name: &str| {
        rt.block_on(client.create_bot(&CreateBotRequest {
            slug: slug.to_string(),
            display_name: display_name.to_string(),
            kind: "specialist".to_string(),
            role: "coding".to_string(),
            autonomy_level: 1,
            write_mode: Some("read_only".to_string()),
            exec_host_id: Some("local".to_string()),
            ..Default::default()
        }))
        .expect("POST /api/bots")
    };
    let bot = create_draft_bot("draft-owner-bot", "초안 확인 도우미");
    let other_bot = create_draft_bot("draft-owner-other", "다른 초안 도우미");
    assert_ne!(bot.bot_id, other_bot.bot_id);
    let session_a = start_turnless_project_session(&rt, &client, &project_id, "작업 A");
    let session_b = start_turnless_project_session(&rt, &client, &project_id, "작업 B");
    assert_ne!(session_a, session_b);

    let snapshot = rt
        .block_on(client.get_snapshot())
        .expect("GET /api/snapshot after turnless sessions");
    let live_ids: Vec<&str> = snapshot
        .sessions
        .iter()
        .filter(|s| s.project_id.as_deref() == Some(project_id.as_str()))
        .map(|s| s.id.as_str())
        .collect();
    assert!(live_ids.contains(&session_a.as_str()));
    assert!(live_ids.contains(&session_b.as_str()));
    let live_bots = rt.block_on(client.list_bots()).expect("GET /api/bots");
    let live_bot = live_bots
        .iter()
        .find(|b| b.bot_id == bot.bot_id)
        .expect("created bot listed");
    let orchestrator = snapshot
        .sessions
        .iter()
        .find(|s| s.project_id.is_none())
        .map(|s| s.id.clone());

    let mut thread = IsolatedDraftStore::new();
    let mut bots = IsolatedDraftStore::empty();
    let mut thread_composer = ComposerBuffer::new();
    let mut thread_attachments = vec![sample_attachment("home-first.txt")];
    let mut bot_composer = ComposerBuffer::new();
    let mut bot_attachments: Vec<ComposerAttachment> = Vec::new();
    let orch = orchestrator.as_deref();
    let bot_key = DraftTargetKey::Bot(live_bot.bot_id.clone());

    thread_composer.replace_text_in_range(None, "최초 홈 초안");
    let home_owner = resolve_thread_draft_owner(false, None, orch, orch, false);
    assert_eq!(home_owner, DraftTargetKey::Home);
    thread.save_current(home_owner, &thread_composer, &thread_attachments);
    assert!(bots.switch_target_from(
        None,
        bot_key.clone(),
        &mut bot_composer,
        &mut bot_attachments,
    ));
    bot_composer.replace_text_in_range(None, "봇에게 보낼 초안");
    bot_attachments.push(sample_attachment("first-bot.txt"));

    let thread_fallback = thread.active_target().cloned().expect("thread owner");
    thread.save_current(thread_fallback, &thread_composer, &thread_attachments);
    bots.save_current(bot_key.clone(), &bot_composer, &bot_attachments);
    assert!(thread.restore_target(
        DraftTargetKey::Home,
        &mut thread_composer,
        &mut thread_attachments,
    ));
    assert_eq!(thread_composer.text(), "최초 홈 초안");
    assert_eq!(thread_attachments.len(), 1);
    assert_eq!(thread_attachments[0].name, "home-first.txt");

    let owner_a = resolve_thread_draft_owner(
        true,
        Some(project_id.as_str()),
        Some(session_a.as_str()),
        orch,
        false,
    );
    let owner_b = resolve_thread_draft_owner(
        true,
        Some(project_id.as_str()),
        Some(session_b.as_str()),
        orch,
        false,
    );
    assert_eq!(owner_a, DraftTargetKey::Session(session_a.clone()));
    assert_eq!(owner_b, DraftTargetKey::Session(session_b.clone()));

    thread.save_current(
        resolve_thread_draft_owner(false, None, orch, orch, false),
        &thread_composer,
        &thread_attachments,
    );
    assert!(thread.restore_target(
        owner_a.clone(),
        &mut thread_composer,
        &mut thread_attachments,
    ));
    assert_eq!(thread_composer.text(), "");
    thread_composer.replace_text_in_range(None, "작업 A 초안");
    thread_attachments.push(sample_attachment("task-a.txt"));

    thread.save_current(owner_a.clone(), &thread_composer, &thread_attachments);
    assert!(thread.restore_target(
        owner_b.clone(),
        &mut thread_composer,
        &mut thread_attachments,
    ));
    assert_eq!(thread_composer.text(), "");
    assert!(thread_attachments.is_empty());
    thread_composer.replace_text_in_range(None, "작업 B 초안");

    thread.save_current(owner_b.clone(), &thread_composer, &thread_attachments);
    assert!(thread.restore_target(
        owner_a.clone(),
        &mut thread_composer,
        &mut thread_attachments,
    ));
    assert_eq!(thread_composer.text(), "작업 A 초안");
    assert_eq!(thread_attachments.len(), 1);
    assert_eq!(thread_attachments[0].name, "task-a.txt");

    let owner_after_home_shortcut = resolve_thread_draft_owner(
        false,
        Some(project_id.as_str()),
        Some(session_a.as_str()),
        orch,
        false,
    );
    assert_eq!(owner_after_home_shortcut, owner_a);
    thread.save_current(
        owner_after_home_shortcut,
        &thread_composer,
        &thread_attachments,
    );
    assert!(thread.restore_target(
        DraftTargetKey::Home,
        &mut thread_composer,
        &mut thread_attachments,
    ));
    assert_eq!(thread_composer.text(), "최초 홈 초안");
    assert_eq!(thread_attachments.len(), 1);
    assert_eq!(thread_attachments[0].name, "home-first.txt");

    thread.save_current(DraftTargetKey::Home, &thread_composer, &thread_attachments);
    assert!(thread.restore_target(owner_b, &mut thread_composer, &mut thread_attachments));
    assert_eq!(thread_composer.text(), "작업 B 초안");
    assert!(thread_attachments.is_empty());
    let other_key = DraftTargetKey::Bot(other_bot.bot_id.clone());
    assert!(bots.switch_target_from(
        Some(bot_key.clone()),
        other_key.clone(),
        &mut bot_composer,
        &mut bot_attachments,
    ));
    assert_eq!(bot_composer.text(), "");
    assert!(bot_attachments.is_empty());
    bot_composer.replace_text_in_range(None, "다른 봇의 초안");
    bot_attachments.push(sample_attachment("other-bot.txt"));
    assert!(bots.switch_target_from(
        Some(other_key),
        bot_key,
        &mut bot_composer,
        &mut bot_attachments,
    ));
    assert_eq!(bot_composer.text(), "봇에게 보낼 초안");
    assert_eq!(bot_attachments, vec![sample_attachment("first-bot.txt")]);

    let final_snapshot = rt
        .block_on(client.get_snapshot())
        .expect("GET /api/snapshot final");
    let final_ids: Vec<&str> = final_snapshot
        .sessions
        .iter()
        .filter(|s| s.project_id.as_deref() == Some(project_id.as_str()))
        .map(|s| s.id.as_str())
        .collect();
    assert_eq!(final_ids.len(), 2, "{final_ids:?}");
}

#[tokio::test(flavor = "current_thread")]
async fn real_server_mac_existing_avatar_presets_persist_without_role_changes() {
    let server = spawn_real_server();
    let config = DeskConfig::new(server.url.clone(), server.token.clone()).expect("desk config");
    let client = DeskClient::new(config).expect("desk client");
    let request = |name: &str| CreateBotRequest {
        slug: name.to_owned(),
        display_name: name.to_owned(),
        kind: "specialist".into(),
        role: "coding".into(),
        autonomy_level: 1,
        write_mode: Some("read_only".into()),
        exec_host_id: Some("local".into()),
        ..Default::default()
    };
    let bot = client
        .create_bot(&request("mac-profile"))
        .await
        .expect("create existing bot");
    for index in 0..16 {
        let seed = format!("preset:{index}");
        let updated = client
            .patch_bot(
                &bot.bot_id,
                &desk_protocol::BotPatchRequest {
                    avatar_seed: Some(seed.clone()),
                    ..Default::default()
                },
            )
            .await
            .expect("confirm avatar");
        assert_eq!(updated.avatar_seed.as_deref(), Some(seed.as_str()));
        let reopened = client
            .list_bots()
            .await
            .expect("reopen bots")
            .into_iter()
            .find(|row| row.bot_id == bot.bot_id)
            .expect("target");
        assert_eq!(reopened.avatar_seed.as_deref(), Some(seed.as_str()));
        assert_eq!(reopened.role, bot.role);
        assert_eq!(reopened.state, bot.state);
        assert_eq!(reopened.display_name, bot.display_name);
    }
}

fn pane_origin(server: &str, chat: Chat) -> Origin {
    Origin {
        server: std::sync::Arc::from(server),
        chat,
    }
}

fn outgoing_draft(
    composer: &ComposerBuffer,
    attachments: &[ComposerAttachment],
) -> IsolatedComposerDraft {
    IsolatedComposerDraft {
        text: composer.text().to_string(),
        cursor_utf8: composer.cursor_utf8(),
        attachments: attachments.to_vec(),
    }
}

#[test]
fn real_server_bypassed_owner_transitions_keep_drafts_with_their_owner() {
    let srv = spawn_real_server_with_provider_stub(true);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let config = DeskConfig::new(srv.url.clone(), srv.token.clone()).expect("desk config");
    let client = DeskClient::new(config).expect("desk client");

    let project_id = create_local_project(&srv, "bypass-owner-workspace", "우회 전환 프로젝트");
    let session_a = start_turnless_project_session(&rt, &client, &project_id, "보관될 작업");
    let session_n = start_turnless_project_session(&rt, &client, &project_id, "다음 작업");
    let home_session = start_turnless_project_session(&rt, &client, &project_id, "홈 대화 대역");
    let bot = rt
        .block_on(client.create_bot(&CreateBotRequest {
            slug: "bypass-owner-bot".to_string(),
            display_name: "우회 확인 도우미".to_string(),
            kind: "specialist".to_string(),
            role: "coding".to_string(),
            autonomy_level: 1,
            write_mode: Some("read_only".to_string()),
            exec_host_id: Some("local".to_string()),
            ..Default::default()
        }))
        .expect("POST /api/bots");
    let helper = rt
        .block_on(client.create_bot(&CreateBotRequest {
            slug: "bypass-owner-helper".to_string(),
            display_name: "우회 보조 도우미".to_string(),
            kind: "specialist".to_string(),
            role: "coding".to_string(),
            autonomy_level: 1,
            write_mode: Some("read_only".to_string()),
            exec_host_id: Some("local".to_string()),
            ..Default::default()
        }))
        .expect("POST /api/bots helper");
    let room = rt
        .block_on(client.create_room(&CreateRoomRequest {
            room_id: None,
            name: "우회 확인 방".to_string(),
            mode: "pipeline".to_string(),
            coordinator_bot_id: Some(bot.bot_id.clone()),
            member_bot_ids: vec![bot.bot_id.clone(), helper.bot_id.clone()],
            max_hops: Some(4),
            starter_prompt: None,
        }))
        .expect("POST /api/bots/rooms");

    let origin_a = pane_origin(&srv.url, Chat::Existing(session_a.as_str().into()));
    let origin_n = pane_origin(&srv.url, Chat::Existing(session_n.as_str().into()));
    let origin_home = pane_origin(&srv.url, Chat::Existing(home_session.as_str().into()));
    let fresh = pane_origin(&srv.url, Chat::New(1));
    let owner_a = DraftTargetKey::Session(session_a.clone());
    let owner_n = DraftTargetKey::Session(session_n.clone());

    let mut thread = IsolatedDraftStore::new();
    let mut composer = ComposerBuffer::new();
    let mut attachments: Vec<ComposerAttachment> = Vec::new();

    composer.replace_text_in_range(None, "연결 전 홈 초안");
    attachments.push(sample_attachment("home-late.txt"));
    let late_home_out = outgoing_draft(&composer, &attachments);
    composer.clear();
    attachments.clear();
    let home_owner = resolve_thread_draft_owner(
        false,
        None,
        Some(home_session.as_str()),
        Some(home_session.as_str()),
        false,
    );
    assert_eq!(home_owner, DraftTargetKey::Home);
    let change = classify_pane_draft_change(Some(&fresh), Some(&origin_home), |origin| {
        assert_eq!(origin, &fresh);
        Some(late_home_out)
    });
    assert!(matches!(change, PaneDraftChange::FromDraft(_)));
    assert!(thread.transfer_owner(home_owner, change, &mut composer, &mut attachments));
    assert_eq!(composer.text(), "연결 전 홈 초안");
    assert_eq!(attachments[0].name, "home-late.txt");

    let home_out = outgoing_draft(&composer, &attachments);
    composer.clear();
    attachments.clear();
    let change = classify_pane_draft_change(Some(&origin_home), Some(&origin_a), |origin| {
        assert_eq!(origin, &origin_home);
        Some(home_out)
    });
    assert!(thread.transfer_owner(owner_a.clone(), change, &mut composer, &mut attachments));
    assert_eq!(composer.text(), "");
    composer.replace_text_in_range(None, "보관 전 작업 초안");
    attachments.push(sample_attachment("archived.txt"));

    rt.block_on(client.archive_session(&session_a, false))
        .expect("POST archive session A on real server");
    let after_archive = rt
        .block_on(client.get_snapshot())
        .expect("GET /api/snapshot after archive");
    assert!(
        after_archive
            .sessions
            .iter()
            .find(|s| s.id == session_a)
            .is_none_or(|s| s.archived_at.is_some()),
        "session A must be archived on the real server"
    );
    assert!(
        after_archive
            .sessions
            .iter()
            .any(|s| s.id == session_n && s.archived_at.is_none())
    );

    let a_out = outgoing_draft(&composer, &attachments);
    composer.clear();
    attachments.clear();
    let change = classify_pane_draft_change(Some(&origin_a), Some(&origin_n), |origin| {
        assert_eq!(origin, &origin_a);
        Some(a_out)
    });
    assert!(matches!(change, PaneDraftChange::FromSession(_)));
    assert!(thread.transfer_owner(owner_n.clone(), change, &mut composer, &mut attachments));
    assert_eq!(composer.text(), "");
    assert!(attachments.is_empty());
    composer.replace_text_in_range(None, "다음 작업 초안");

    let n_out = outgoing_draft(&composer, &attachments);
    composer.clear();
    let change = classify_pane_draft_change(Some(&origin_n), Some(&origin_a), |origin| {
        assert_eq!(origin, &origin_n);
        Some(n_out)
    });
    assert!(thread.transfer_owner(owner_a, change, &mut composer, &mut attachments));
    assert_eq!(composer.text(), "보관 전 작업 초안");
    assert_eq!(attachments[0].name, "archived.txt");

    let mut bots = IsolatedDraftStore::empty();
    let mut bot_composer = ComposerBuffer::new();
    let mut bot_attachments = vec![sample_attachment("bot.png")];
    bot_composer.replace_text_in_range(None, "봇 선택 전 입력");
    let bot_key = DraftTargetKey::Bot(bot.bot_id.clone());
    let room_key = DraftTargetKey::Room(room.room_id.clone());
    assert!(bots.transfer_owner(
        bot_key.clone(),
        PaneDraftChange::Unchanged,
        &mut bot_composer,
        &mut bot_attachments,
    ));
    assert!(bots.transfer_owner(
        room_key,
        PaneDraftChange::Unchanged,
        &mut bot_composer,
        &mut bot_attachments,
    ));
    assert_eq!(bot_composer.text(), "");
    assert!(bot_attachments.is_empty());
    assert!(bots.transfer_owner(
        bot_key,
        PaneDraftChange::Unchanged,
        &mut bot_composer,
        &mut bot_attachments,
    ));
    assert_eq!(bot_composer.text(), "봇 선택 전 입력");
    assert_eq!(bot_attachments[0].name, "bot.png");

    let final_snapshot = rt
        .block_on(client.get_snapshot())
        .expect("GET /api/snapshot final");
    let live: Vec<&str> = final_snapshot
        .sessions
        .iter()
        .filter(|s| s.project_id.as_deref() == Some(project_id.as_str()))
        .filter(|s| s.archived_at.is_none())
        .map(|s| s.id.as_str())
        .collect();
    assert_eq!(live.len(), 2, "{live:?}");
}

#[tokio::test(flavor = "current_thread")]
async fn real_server_mac_new_bot_form_preserves_sixteen_avatars_on_reopen() {
    use desk_gpui::scenarios::mac_settings_profiles::{check_reopened_avatar, new_bot_request};

    let server = spawn_real_server();
    let config = DeskConfig::new(server.url.clone(), server.token.clone()).expect("desk config");
    let client = DeskClient::new(config.clone()).expect("desk client");
    let mut ids = Vec::new();
    for index in 0..16 {
        let request = new_bot_request(index);
        let seed = format!("preset:{index}");
        assert_eq!(request.avatar_seed.as_ref(), Some(&seed));
        let created = client
            .create_bot(&request)
            .await
            .expect("submit new bot form");
        assert_eq!(created.avatar_seed.as_ref(), Some(&seed));
        assert!(!ids.contains(&created.bot_id));
        ids.push(created.bot_id);
    }
    let reopened = DeskClient::new(config)
        .expect("reopen bot list")
        .list_bots()
        .await
        .expect("list bots");
    for (index, id) in ids.iter().enumerate() {
        let bot = reopened
            .iter()
            .find(|item| &item.bot_id == id)
            .expect("created bot");
        assert_eq!(bot.avatar_seed, Some(format!("preset:{index}")));
        check_reopened_avatar(bot, index);
    }
}

#[tokio::test(flavor = "current_thread")]
async fn real_server_mac_settings_reopen_preserves_general_preferences_and_navigation() {
    use desk_gpui::scenarios::mac_settings_profiles::check_settings_navigation;

    let server = spawn_real_server();
    let config = DeskConfig::new(server.url.clone(), server.token.clone()).expect("desk config");
    let client = DeskClient::new(config.clone()).expect("desk client");
    let initial = client
        .get_settings_document()
        .await
        .expect("open general settings");
    check_settings_navigation();
    let expected = if initial.response_style.preset == "friendly" {
        "none"
    } else {
        "friendly"
    };
    let changed = client
        .patch_settings_document(&serde_json::json!({
            "responseStyle": {"preset":expected}
        }))
        .await
        .expect("change response style");
    assert_eq!(changed.response_style.preset, expected);
    let reopened = DeskClient::new(config).expect("return to settings");
    let persisted = reopened
        .get_settings_document()
        .await
        .expect("reopen general settings");
    assert_eq!(persisted.response_style.preset, expected);
    assert_ne!(
        persisted.response_style.preset,
        initial.response_style.preset
    );
    check_settings_navigation();
}
