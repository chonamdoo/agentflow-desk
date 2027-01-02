use std::collections::HashMap;

use desk_protocol::realtime::BotChatPhase;
use desk_protocol::{RawEventEnvelope, classify_realtime_event_notices};
use serde_json::json;

use crate::backend::{BackendMsg, map_realtime_notice_to_backend_msg};
use crate::diff_pane::has_no_workspace_state;
use crate::model_picker::{ModelSelection, PickerModelOption, PickerProvider};
use crate::theme::{ThemeMode, ThemePalette};
use crate::{
    CenterMode, ConfirmedSessionModelPatch, EmptyProjectSessionFallback, PendingDeleteConfirm,
    ProjectOverview, ProjectSelectionTarget, ProjectTaskItem, SessionModelMeta,
    apply_session_model_patch_confirmed, apply_session_model_patch_failed,
    build_delete_confirm_copy, build_sidebar_project_items, next_session_for_project,
    resolve_active_session_selection_with_source, resolve_empty_project_session_fallback,
    resolve_project_selection_target, resolve_session_model_patch,
    should_enter_workspace_empty_on_project_remove, workspace_empty_subtitle,
};

fn sample_project_overview(id: &str, name: &str, session_ids: &[&str]) -> ProjectOverview {
    let tasks = session_ids
        .iter()
        .map(|sid| ProjectTaskItem {
            id: (*sid).to_string(),
            session_id: Some((*sid).to_string()),
            project_id: id.to_string(),
            project_name: name.to_string(),
            title: format!("Task {sid}"),
            origin: "앱 대화".to_string(),
            status_key: "idle".to_string(),
            is_card_state: false,
            branch_or_worktree: None,
            af_run: None,
            af_request_id: None,
            pinned_at: None,
        })
        .collect();
    ProjectOverview {
        id: id.to_string(),
        name: name.to_string(),
        branch: Some("main".to_string()),
        is_af_managed: false,
        held: false,
        working_count: 0,
        merge_ready_count: 0,
        pending_confirm_count: 0,
        primary_session_id: session_ids.first().map(|s| (*s).to_string()),
        tasks,
    }
}

fn sample_picker_providers() -> Vec<PickerProvider> {
    vec![
        PickerProvider {
            id: "claude".to_string(),
            display_name: "Claude".to_string(),
            supports_effort: true,
            discovery_status: Some("live".to_string()),
            discovery_error: None,
            discovery_failure_kind: None,
            omitted_model_count: 0,
            omitted_model_reasons: Vec::new(),
            models: vec![PickerModelOption {
                service_tiers: Vec::new(),
                id: "claude-opus-4-6".to_string(),
                label: "Claude Opus 4.6".to_string(),
                description: None,
                resolved_id: None,
                efforts: vec!["low".to_string(), "medium".to_string(), "high".to_string()],
                default_effort: Some("medium".to_string()),
                is_default: true,
            }],
            dropped_models: Default::default(),
        },
        PickerProvider {
            id: "codex".to_string(),
            display_name: "Codex".to_string(),
            supports_effort: true,
            discovery_status: Some("live".to_string()),
            discovery_error: None,
            discovery_failure_kind: None,
            omitted_model_count: 0,
            omitted_model_reasons: Vec::new(),
            models: vec![PickerModelOption {
                service_tiers: Vec::new(),
                id: "gpt-5.4".to_string(),
                label: "GPT-5.4".to_string(),
                description: None,
                resolved_id: None,
                efforts: vec!["medium".to_string(), "high".to_string()],
                default_effort: Some("high".to_string()),
                is_default: true,
            }],
            dropped_models: Default::default(),
        },
        PickerProvider {
            id: "agy".to_string(),
            display_name: "AGY".to_string(),
            supports_effort: false,
            discovery_status: Some("live".to_string()),
            discovery_error: None,
            discovery_failure_kind: None,
            omitted_model_count: 0,
            omitted_model_reasons: Vec::new(),
            models: vec![PickerModelOption {
                service_tiers: Vec::new(),
                id: "gemini-4-neon-high".to_string(),
                label: "Gemini 4 Neon High".to_string(),
                description: None,
                resolved_id: None,
                efforts: Vec::new(),
                default_effort: None,
                is_default: true,
            }],
            dropped_models: Default::default(),
        },
    ]
}

fn sample_session_meta(
    provider: &str,
    model: Option<&str>,
    effort: Option<&str>,
) -> SessionModelMeta {
    SessionModelMeta {
        service_tier: None,
        role: "pm".to_string(),
        provider: provider.to_string(),
        model: model.map(str::to_string),
        effort: effort.map(str::to_string),
        account_id: None,
        host_login_in_use: None,
        autonomy: None,
        effective_autonomy: None,
        project_id: Some("proj-a".to_string()),
        cwd: "/tmp/proj-a".to_string(),
        branch: Some("main".to_string()),
        worktree_path: None,
        status: "idle".to_string(),
        archived: false,
    }
}

#[test]
fn deleting_active_project_last_conversation_enters_workspace_empty_without_ghost_draft() {
    let projects = vec![sample_project_overview("proj-a", "Alpha", &[])];
    assert_eq!(
        next_session_for_project(&projects, "proj-a", Some("sess-last")),
        None
    );
    assert_eq!(
        resolve_empty_project_session_fallback(CenterMode::Project, Some("proj-a"), Some("proj-a"),),
        EmptyProjectSessionFallback::EnterWorkspaceEmpty
    );

    let sidebar = build_sidebar_project_items(&projects, None);
    assert_eq!(sidebar.len(), 1);
    assert!(
        sidebar[0].tasks.is_empty(),
        "empty project after deleting last conversation must not emit a ghost draft row"
    );
    assert!(has_no_workspace_state(false, false, false, false, false));
}

#[test]
fn deleting_non_active_project_or_conversation_preserves_active_workspace() {
    assert_eq!(
        resolve_empty_project_session_fallback(CenterMode::Project, Some("proj-a"), Some("proj-b"),),
        EmptyProjectSessionFallback::ClearSessionOnly
    );
    assert_eq!(
        resolve_empty_project_session_fallback(CenterMode::Home, Some("proj-a"), Some("proj-a"),),
        EmptyProjectSessionFallback::ClearSessionOnly
    );

    assert!(
        !should_enter_workspace_empty_on_project_remove(
            CenterMode::Project,
            "proj-b",
            Some("proj-a"),
            None,
            true,
        ),
        "removing a non-active project while viewing proj-a must not kick proj-a into WorkspaceEmpty"
    );
    assert!(should_enter_workspace_empty_on_project_remove(
        CenterMode::Project,
        "proj-a",
        Some("proj-a"),
        None,
        true,
    ));
    assert!(should_enter_workspace_empty_on_project_remove(
        CenterMode::Project,
        "proj-a",
        None,
        None,
        true,
    ));
}

#[test]
fn clicking_zero_conversation_project_enters_new_task_draft() {
    let projects = vec![sample_project_overview("proj-empty", "Empty Project", &[])];
    assert_eq!(
        resolve_project_selection_target(&projects, "proj-empty", None, None),
        ProjectSelectionTarget::OpenNewTaskDraft {
            project_name: Some("Empty Project".to_string()),
        }
    );
}

#[test]
fn switching_active_session_provider_survives_snapshot_race_and_reverts_cleanly_on_failure() {
    let providers = sample_picker_providers();
    let mut pending: HashMap<String, (u64, ModelSelection)> = HashMap::new();
    let mut sessions_meta: HashMap<String, SessionModelMeta> = HashMap::new();
    let mut session_providers: HashMap<String, String> = HashMap::new();

    sessions_meta.insert(
        "sess-1".to_string(),
        sample_session_meta("agy", Some("gemini-4-neon-high"), None),
    );
    session_providers.insert("sess-1".to_string(), "agy".to_string());

    let codex_sel = ModelSelection {
        service_tier: None,
        provider: "codex".to_string(),
        model: Some("gpt-5.4".to_string()),
        effort: Some("high".to_string()),
    };
    let registry = desk_protocol::ProviderRegistry::default();
    let (next_provider, _) = resolve_session_model_patch(&registry, Some("agy"), &codex_sel, &[]);
    assert_eq!(next_provider.as_deref(), Some("codex"));

    pending.insert("sess-1".to_string(), (1, codex_sel.clone()));
    session_providers.insert("sess-1".to_string(), "codex".to_string());

    let displayed_during_race = pending
        .get("sess-1")
        .map(|(_, sel)| sel.clone())
        .or_else(|| {
            resolve_active_session_selection_with_source(
                &registry,
                &sessions_meta["sess-1"],
                &providers,
                None,
                false,
                true,
                None,
            )
            .selection
        });
    assert_eq!(displayed_during_race, Some(codex_sel.clone()));

    let claude_sel = ModelSelection {
        service_tier: None,
        provider: "claude".to_string(),
        model: Some("claude-opus-4-6".to_string()),
        effort: Some("medium".to_string()),
    };
    pending.insert("sess-1".to_string(), (2, claude_sel.clone()));
    session_providers.insert("sess-1".to_string(), "claude".to_string());

    let stale_matched = apply_session_model_patch_confirmed(
        &registry,
        &mut pending,
        &mut sessions_meta,
        &mut session_providers,
        ConfirmedSessionModelPatch {
            session_id: "sess-1",
            patch_gen: 1,
            provider: "codex",
            model: Some("gpt-5.4".to_string()),
            effort: Some("high".to_string()),
            service_tier: Some("fast".to_string()),
            account_id: Some("sub-codex-1".to_string()),
            host_login_in_use: None,
        },
    );
    assert!(!stale_matched);
    assert_eq!(pending.get("sess-1").map(|(g, _)| *g), Some(2));
    assert_eq!(
        session_providers.get("sess-1").map(String::as_str),
        Some("claude")
    );

    let failed_matched = apply_session_model_patch_failed(
        &registry,
        &mut pending,
        &sessions_meta,
        &mut session_providers,
        "sess-1",
        2,
    );
    assert!(failed_matched);
    assert!(!pending.contains_key("sess-1"));
    assert_eq!(
        session_providers.get("sess-1").map(String::as_str),
        Some("agy"),
        "failed patch must revert session_providers so subsequent retries still send provider"
    );

    pending.insert("sess-1".to_string(), (3, codex_sel.clone()));
    session_providers.insert("sess-1".to_string(), "codex".to_string());
    let confirmed = apply_session_model_patch_confirmed(
        &registry,
        &mut pending,
        &mut sessions_meta,
        &mut session_providers,
        ConfirmedSessionModelPatch {
            session_id: "sess-1",
            patch_gen: 3,
            provider: "codex",
            model: Some("gpt-5.4".to_string()),
            effort: Some("high".to_string()),
            service_tier: Some("ultrafast".to_string()),
            account_id: Some("sub-codex-1".to_string()),
            host_login_in_use: None,
        },
    );
    assert!(confirmed);
    assert!(!pending.contains_key("sess-1"));
    assert_eq!(sessions_meta["sess-1"].provider, "codex");
    assert_eq!(sessions_meta["sess-1"].model.as_deref(), Some("gpt-5.4"));
    assert_eq!(sessions_meta["sess-1"].effort.as_deref(), Some("high"));
    assert_eq!(
        sessions_meta["sess-1"].service_tier.as_deref(),
        Some("ultrafast")
    );
    assert_eq!(
        sessions_meta["sess-1"].account_id.as_deref(),
        Some("sub-codex-1")
    );
    assert_eq!(
        session_providers.get("sess-1").map(String::as_str),
        Some("codex")
    );
}

#[test]
fn ws_events_map_to_live_gpui_refresh_backend_messages() {
    let cases = vec![
        (
            "providers.updated",
            json!({ "provider": "agy", "reason": "discovery" }),
        ),
        (
            "schedule.updated",
            json!({ "action": "routine_updated", "botId": "bot-1", "routineId": "rt-1" }),
        ),
        (
            "af.compositions.updated",
            json!({ "action": "saved", "projectId": "proj-a", "compositionId": "wf-1" }),
        ),
        (
            "bots.estop.updated",
            json!({ "estop": true, "active": true }),
        ),
        ("bot.created", json!({ "botId": "bot-2" })),
        ("bot.approval.created", json!({ "botId": "bot-2" })),
        (
            "bot.chat.message",
            json!({ "botId": "deep-bot", "messageId": "msg-1", "phase": "pass1" }),
        ),
        (
            "bot.chat.message",
            json!({ "botId": "deep-bot", "messageId": "msg-1", "phase": "pass2" }),
        ),
        ("bot.capability.updated", json!({ "botId": "deep-bot" })),
        (
            "bot.chat.message",
            json!({ "botId": "deep-bot", "messageId": "msg-1", "phase": "done" }),
        ),
        (
            "bot.chat.message",
            json!({ "botId": "deep-bot", "messageId": "msg-1", "phase": "failed" }),
        ),
        ("bot.chat.message", json!({ "botId": "deep-bot" })),
        ("bot.memory.changed", json!({ "botId": "bot-2" })),
        ("bot.memory.forgotten", json!({ "botId": "bot-2" })),
        ("bot.memory.expired", json!({ "botId": "bot-2" })),
    ];

    let mut mapped = Vec::new();
    for (idx, (event_type, payload)) in cases.into_iter().enumerate() {
        let env = RawEventEnvelope {
            seq: (idx + 1) as u64,
            session_id: None,
            event_type: event_type.to_string(),
            payload,
            ts: "2026-11-29T02:00:00.000Z".to_string(),
        };
        for notice in classify_realtime_event_notices(&env) {
            if let Some(msg) = map_realtime_notice_to_backend_msg(notice, 1) {
                mapped.push(msg);
            }
        }
    }

    assert!(matches!(
        mapped.first(),
        Some(BackendMsg::ProvidersUpdated { connection: 1, reason: Some(r) }) if r == "discovery"
    ));
    assert!(matches!(
        mapped.get(1),
        Some(BackendMsg::ScheduleUpdated { bot_id: Some(b) }) if b == "bot-1"
    ));
    assert!(matches!(
        mapped.get(2),
        Some(BackendMsg::AfCompositionsUpdated { connection: 1, project_id: Some(p) }) if p == "proj-a"
    ));
    assert!(matches!(
        mapped.get(3),
        Some(BackendMsg::BotsEstopUpdated(Some(true)))
    ));
    assert!(matches!(
        mapped.get(4),
        Some(BackendMsg::BotsListChanged { bot_id: Some(b) }) if b == "bot-2"
    ));
    assert!(matches!(
        mapped.get(5),
        Some(BackendMsg::BotApprovalsChanged { bot_id: Some(b) }) if b == "bot-2"
    ));
    for (index, phase) in [
        (6, BotChatPhase::Pass1),
        (7, BotChatPhase::Pass2),
        (9, BotChatPhase::Done),
        (10, BotChatPhase::Failed),
    ] {
        assert!(matches!(
            mapped.get(index),
            Some(BackendMsg::BotChatChanged { bot_id, progress: Some(progress), .. })
                if bot_id == "deep-bot" && progress.message_id == "msg-1" && progress.phase == phase
        ));
    }
    assert!(matches!(
        mapped.get(8),
        Some(BackendMsg::BotScopeChanged(bot_id)) if bot_id == "deep-bot"
    ));
    assert!(matches!(
        mapped.get(11),
        Some(BackendMsg::BotChatChanged { bot_id, progress: None, .. }) if bot_id == "deep-bot"
    ));
    for index in 12..=14 {
        assert!(matches!(
            mapped.get(index),
            Some(BackendMsg::Scoped { connection: 1, msg })
                if matches!(msg.as_ref(), BackendMsg::BotMemoryChanged { bot_id } if bot_id == "bot-2")
        ));
    }
}

#[test]
fn deep_drill_mentions_match_the_name_and_insert_the_registered_slug() {
    let view = crate::bots_pane::BotListItemView::from_summary(desk_protocol::BotSummary {
        bot_id: "deep-bot".to_string(),
        slug: "deep-drill".to_string(),
        display_name: "딥 드릴".to_string(),
        execution_mode: Some("rewrite_and_execute".to_string()),
        ..Default::default()
    });
    let candidates = [crate::bot_mention_candidate(&view)];
    for query in ["딥", "deep-drill"] {
        let matches = crate::ui_components::filter_mention_candidates(&candidates, query);
        assert_eq!(matches, vec![&candidates[0]]);
        assert_eq!(matches[0].display_name, "딥 드릴");
        let draft = format!("세션에서 @{query}");
        let (range, _) =
            crate::ui_components::extract_at_mention_query(&draft, draft.len()).unwrap();
        assert_eq!(
            crate::ui_components::apply_at_mention(&draft, range, matches[0].mention_name()).0,
            "세션에서 @deep-drill "
        );
    }
}

#[test]
fn theme_tokens_comply_with_adr0008_and_zero_external_brands() {
    let dark = ThemePalette::for_mode(ThemeMode::Dark);
    let light = ThemePalette::for_mode(ThemeMode::Light);
    assert_ne!(dark.bg, light.bg);
    assert_ne!(dark.s1, light.s1);
    assert_ne!(dark.fg, light.fg);
    for palette in [dark, light] {
        assert_ne!(palette.s1, palette.fg);
        assert_ne!(palette.s2, palette.fg);
        assert_ne!(palette.bg, palette.fg);
        assert_ne!(palette.sunk, palette.fg);
    }

    let project_delete_copy = build_delete_confirm_copy(&PendingDeleteConfirm::Project {
        project_id: "proj-a".to_string(),
        project_name: "Alpha".to_string(),
        is_af_managed: false,
        workspace_count: 2,
    });
    let task_delete_copy = build_delete_confirm_copy(&PendingDeleteConfirm::Task {
        project_id: "proj-a".to_string(),
        session_id: "sess-1".to_string(),
        task_title: "작업 정리".to_string(),
    });

    let ui_strings = [
        workspace_empty_subtitle(false),
        workspace_empty_subtitle(true),
        project_delete_copy.title,
        project_delete_copy.body.as_str(),
        task_delete_copy.title,
        task_delete_copy.body.as_str(),
    ];
    let forbidden_brands = ["orca", "openbot", "codeden", "opendesign"];
    for copy in ui_strings {
        let lower = copy.to_ascii_lowercase();
        for brand in forbidden_brands {
            assert!(
                !lower.contains(brand),
                "UI copy `{copy}` must not contain external brand `{brand}`"
            );
        }
    }
}

#[test]
fn maps_session_turn_progress_and_bot_chat_progress_to_backend_msgs() {
    let turn_env = RawEventEnvelope {
        seq: 1,
        session_id: Some("sess-1".to_string()),
        event_type: "agent.turn.progress".to_string(),
        payload: json!({
            "sessionId": "sess-1",
            "turnId": "turn-1",
            "label": "응답 정리 중…",
            "phase": "thinking",
            "heartbeat": true
        }),
        ts: String::new(),
    };
    let turn_msgs: Vec<BackendMsg> = classify_realtime_event_notices(&turn_env)
        .into_iter()
        .filter_map(|notice| map_realtime_notice_to_backend_msg(notice, 1))
        .collect();
    assert!(matches!(
        turn_msgs.as_slice(),
        [BackendMsg::SessionTurnProgress {
            session_id,
            turn_id,
            label,
            phase,
            heartbeat: true,
        }] if session_id == "sess-1"
            && turn_id == "turn-1"
            && label == "응답 정리 중…"
            && phase.as_deref() == Some("thinking")
    ));

    let bot_env = RawEventEnvelope {
        seq: 2,
        session_id: None,
        event_type: "bot.chat.progress".to_string(),
        payload: json!({
            "botId": "bot-dd",
            "conversationId": "conv-1",
            "messageId": "msg-5",
            "phase": "pass2",
            "label": "2단계 심화 실행 중…"
        }),
        ts: String::new(),
    };
    let bot_msgs: Vec<BackendMsg> = classify_realtime_event_notices(&bot_env)
        .into_iter()
        .filter_map(|notice| map_realtime_notice_to_backend_msg(notice, 1))
        .collect();
    assert!(matches!(
        bot_msgs.as_slice(),
        [BackendMsg::BotChatProgress { bot_id, conversation_id, progress }]
            if bot_id == "bot-dd"
                && conversation_id.as_deref() == Some("conv-1")
                && progress.message_id == "msg-5"
                && progress.phase == BotChatPhase::Pass2
                && progress.label.as_deref() == Some("2단계 심화 실행 중…")
    ));

    let unknown_phase_env = RawEventEnvelope {
        seq: 3,
        session_id: None,
        event_type: "bot.chat.message".to_string(),
        payload: json!({
            "botId": "bot-dd",
            "conversationId": "conv-1",
            "messageId": "msg-6",
            "phase": "unknown_future_phase",
            "isFinal": true
        }),
        ts: String::new(),
    };
    let unknown_msgs: Vec<BackendMsg> = classify_realtime_event_notices(&unknown_phase_env)
        .into_iter()
        .filter_map(|notice| map_realtime_notice_to_backend_msg(notice, 1))
        .collect();
    assert!(matches!(
        unknown_msgs.as_slice(),
        [BackendMsg::BotChatChanged {
            bot_id,
            conversation_id,
            progress: Some(progress),
        }] if bot_id == "bot-dd"
            && conversation_id.as_deref() == Some("conv-1")
            && progress.message_id == "msg-6"
            && progress.phase == BotChatPhase::Unknown
            && progress.is_final == Some(true)
            && !progress.phase.is_final()
    ));

    let pending_env = RawEventEnvelope {
        seq: 4,
        session_id: None,
        event_type: "bot.chat.message".to_string(),
        payload: json!({
            "botId": "bot-dd",
            "conversationId": "conv-1",
            "messageId": "msg-7",
            "phase": "pending",
            "isFinal": false
        }),
        ts: String::new(),
    };
    let pending_msgs: Vec<BackendMsg> = classify_realtime_event_notices(&pending_env)
        .into_iter()
        .filter_map(|notice| map_realtime_notice_to_backend_msg(notice, 1))
        .collect();
    assert!(matches!(
        pending_msgs.as_slice(),
        [BackendMsg::BotChatChanged {
            bot_id,
            conversation_id,
            progress: Some(progress),
        }] if bot_id == "bot-dd"
            && conversation_id.as_deref() == Some("conv-1")
            && progress.message_id == "msg-7"
            && progress.phase == BotChatPhase::Pending
            && progress.is_final == Some(false)
            && !progress.phase.is_final()
    ));
}

#[test]
fn maps_server_bot_browser_and_genui_events_to_backend_msgs() {
    let ts = "2026-12-22T00:00:00.000000+00:00";
    let step_env = RawEventEnvelope {
        seq: 0,
        session_id: None,
        event_type: "bot.browser.step".to_string(),
        payload: json!({
            "botId": "bot-a",
            "runId": "run-1",
            "stepId": "step-uuid-1",
            "kind": "open",
            "url": "https://example.com/login",
            "origin": "https://example.com",
            "title": "Sign in",
            "status": "blocked_wall",
            "summary": "Sign-in gate detected; run paused in WAITING_HUMAN_WALL",
            "artifactId": "shot-1",
            "wallKind": "sign_in",
            "at": ts
        }),
        ts: ts.to_string(),
    };
    let step_msgs: Vec<BackendMsg> = classify_realtime_event_notices(&step_env)
        .into_iter()
        .filter_map(|notice| map_realtime_notice_to_backend_msg(notice, 1))
        .collect();
    assert!(matches!(
        step_msgs.as_slice(),
        [BackendMsg::Scoped { connection: 1, msg }]
            if matches!(
                msg.as_ref(),
                BackendMsg::BotBrowserStep(ev)
                    if ev.bot_id == "bot-a" && ev.wall_kind.as_deref() == Some("sign_in")
            )
    ));

    let shot_env = RawEventEnvelope {
        seq: 0,
        session_id: None,
        event_type: "bot.browser.screenshot".to_string(),
        payload: json!({
            "botId": "bot-a",
            "runId": "run-1",
            "artifactId": "shot-1",
            "url": "https://example.com/login",
            "origin": "https://example.com",
            "width": 1280,
            "height": 720,
            "redacted": true,
            "capturedAt": ts
        }),
        ts: ts.to_string(),
    };
    let shot_notices = classify_realtime_event_notices(&shot_env);
    assert_eq!(shot_notices.len(), 1);
    assert!(map_realtime_notice_to_backend_msg(shot_notices[0].clone(), 1).is_none());

    let wall_a_env = RawEventEnvelope {
        seq: 0,
        session_id: None,
        event_type: "bot.browser.wall".to_string(),
        payload: json!({
            "botId": "bot-a",
            "runId": "run-1",
            "wallKind": "sign_in",
            "url": "https://example.com/login",
            "origin": "https://example.com",
            "siteEtld1": "example.com",
            "signal": "password_field",
            "artifactId": "shot-1",
            "message": "Sign-in gate detected; run paused in WAITING_HUMAN_WALL",
            "at": ts
        }),
        ts: ts.to_string(),
    };
    let wall_b_env = RawEventEnvelope {
        seq: 0,
        session_id: None,
        event_type: "bot.browser.wall".to_string(),
        payload: json!({
            "botId": "bot-b",
            "runId": "run-2",
            "wallKind": "captcha",
            "url": "https://other.example/check",
            "origin": "https://other.example",
            "siteEtld1": "other.example",
            "signal": "turnstile",
            "message": "Human verification challenge detected; run paused in WAITING_HUMAN_WALL",
            "at": ts
        }),
        ts: ts.to_string(),
    };
    let wall_a_msgs: Vec<BackendMsg> = classify_realtime_event_notices(&wall_a_env)
        .into_iter()
        .filter_map(|notice| map_realtime_notice_to_backend_msg(notice, 1))
        .collect();
    let wall_b_msgs: Vec<BackendMsg> = classify_realtime_event_notices(&wall_b_env)
        .into_iter()
        .filter_map(|notice| map_realtime_notice_to_backend_msg(notice, 1))
        .collect();
    assert!(matches!(
        wall_a_msgs.as_slice(),
        [BackendMsg::Scoped { connection: 1, msg }]
            if matches!(
                msg.as_ref(),
                BackendMsg::BotBrowserWall(ev) if ev.bot_id == "bot-a" && ev.wall_kind == "sign_in"
            )
    ));
    assert!(matches!(
        wall_b_msgs.as_slice(),
        [BackendMsg::Scoped { connection: 1, msg }]
            if matches!(
                msg.as_ref(),
                BackendMsg::BotBrowserWall(ev) if ev.bot_id == "bot-b" && ev.wall_kind == "captcha"
            )
    ));

    let genui_env = RawEventEnvelope {
        seq: 0,
        session_id: None,
        event_type: "bot.genui_block".to_string(),
        payload: json!({
            "blockId": "blk-tri-1",
            "botId": "bot-b",
            "runId": null,
            "status": "open",
            "content": {
                "kind": "choice_list",
                "title": "배포 방식 선택",
                "triangulation": {
                    "independence": "cross_provider",
                    "outcome": "split",
                    "votes": [
                        { "source": "provider:alpha" },
                        { "source": "provider:future-provider-z" }
                    ]
                }
            },
            "updatedAt": ts
        }),
        ts: ts.to_string(),
    };
    let genui_msgs: Vec<BackendMsg> = classify_realtime_event_notices(&genui_env)
        .into_iter()
        .filter_map(|notice| map_realtime_notice_to_backend_msg(notice, 1))
        .collect();
    assert!(matches!(
        genui_msgs.as_slice(),
        [BackendMsg::BotGenUiBlockChanged(bot_id)] if bot_id == "bot-b"
    ));
}

#[test]
fn bot_browser_wall_resolved_is_scoped_to_connection_generation() {
    let make = || BackendMsg::Scoped {
        connection: 2,
        msg: Box::new(BackendMsg::BotBrowserWallResolved {
            bot_id: "bot-a".to_string(),
            run_id: Some("run-1".to_string()),
        }),
    };
    assert!(make().for_connection(1).is_none());
    assert!(matches!(
        make().for_connection(2),
        Some(BackendMsg::BotBrowserWallResolved { bot_id, run_id })
            if bot_id == "bot-a" && run_id.as_deref() == Some("run-1")
    ));
}
