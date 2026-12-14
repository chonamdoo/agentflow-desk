#![forbid(unsafe_code)]

#[path = "../src/test_server_bin.rs"]
mod test_server_bin;

use std::io::BufRead;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use desk_gpui::project_home_confirm::{
    PreSendReadiness, build_group_room_target_summary, build_home_target_summary,
    build_personal_bot_target_summary, build_project_target_summary, evaluate_pre_send_readiness,
};
use desk_gpui::project_home_starters::{
    ComposerAttachment, ComposerAttachmentKind, ComposerBuffer, DraftTargetKey, IsolatedDraftStore,
    StarterModalResolveOutcome, StarterResolutionMode, StarterTapOutcome, handle_starter_tap,
    home_starter_cards, project_neutral_starter_cards, resolve_pending_starter_slot,
    resolve_project_thread_target, should_show_append_action, undo_last_starter_apply,
};
use desk_protocol::{CreateBotRequest, CreateRoomRequest, DeskClient, DeskConfig};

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
    let bin = test_server_bin::af_desk_server_bin();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let home = std::env::temp_dir().join(format!(
        "af-1193-gpui-journey-{}-{nanos}",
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
    let token = format!("af-1193-gpui-token-{nanos}");

    let mut child = Command::new(&bin)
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
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
        .env("AFDESK_DISABLE_ROUTINE_SCHEDULER", "1")
        .env("AFDESK_DISABLE_STORAGE_MAINTENANCE", "1")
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

    let stdout = child.stdout.take().expect("server stdout");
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
    let url = bound_url.expect("af-desk-server did not emit ready JSON");
    TempServer {
        child,
        home,
        url,
        token,
    }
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
