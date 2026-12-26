use std::path::Path;

use af_desk_db::session_todos::{is_non_user_started_by, is_session_or_project_archived_on_conn};
use af_desk_db::{DeskDb, SessionRecord};
use af_protocol::session_todos::{
    TodoCaptureKind, TodoNativeAvailability, TodoSessionScopeKind, TodoTrackingCapability,
    TodoTrackingContext, TodoTrackingDecision, resolve_todo_tracking_mode,
};

use crate::cli_turn_types::{ToolProfile, TurnPermissionPolicy};
use crate::providers::{BotRouting, SupportedProvider};

fn todo_tracking_capability_for_provider(provider_id: &str) -> TodoTrackingCapability {
    let Ok(provider) = SupportedProvider::from_id(provider_id) else {
        return TodoTrackingCapability::UNKNOWN_FAIL_CLOSED;
    };
    let caps = provider.descriptor().capabilities;
    let (native_availability, capture_kind) = if caps.live_todo_stream.is_supported() {
        (TodoNativeAvailability::Available, TodoCaptureKind::Snapshot)
    } else {
        (TodoNativeAvailability::Unavailable, TodoCaptureKind::None)
    };
    let scoped_mcp = matches!(caps.room_routing, BotRouting::DeskMcpTools)
        || matches!(caps.bot_routing, BotRouting::DeskMcpTools)
        || caps.mcp_sse;
    TodoTrackingCapability {
        native_availability,
        capture_kind,
        can_disable_native: false,
        scoped_mcp,
    }
}

struct TodoDecisionFacts<'a> {
    archived: bool,
    actor: &'a str,
    base_profile: ToolProfile,
    policy: TurnPermissionPolicy,
    unattended_non_full: bool,
    is_work_task: bool,
    is_read_only_chat: bool,
    is_role_or_bot: bool,
    plan_mode: bool,
    host_harness_disabled: bool,
}

fn resolve_decision_from_facts(
    cap: &TodoTrackingCapability,
    facts: &TodoDecisionFacts<'_>,
) -> TodoTrackingDecision {
    let (session_scope, permission_allows_mutation) = if facts.archived {
        (TodoSessionScopeKind::ArchivedOrDeleted, false)
    } else if matches!(facts.base_profile, ToolProfile::NoTools) {
        (TodoSessionScopeKind::NoTools, false)
    } else if matches!(facts.policy, TurnPermissionPolicy::UnattendedReject)
        || facts.unattended_non_full
    {
        (TodoSessionScopeKind::UnattendedReject, false)
    } else if facts.actor.starts_with("mobile:readonly") {
        (TodoSessionScopeKind::MobileReadonly, false)
    } else if facts.is_work_task {
        (TodoSessionScopeKind::WorkTaskClosed, false)
    } else if facts.is_read_only_chat
        || facts.is_role_or_bot
        || facts.plan_mode
        || matches!(facts.base_profile, ToolProfile::ReadOnlyExplorer)
        || matches!(facts.policy, TurnPermissionPolicy::ReadOnly)
    {
        (TodoSessionScopeKind::ReadOnlyExplorer, false)
    } else {
        (TodoSessionScopeKind::Standard, true)
    };
    let context = TodoTrackingContext {
        permission_allows_mutation,
        host_harness_disabled: facts.host_harness_disabled,
        native_confirmed_disabled: false,
        work_task_todo_explicitly_opened: false,
        session_scope,
    };
    resolve_todo_tracking_mode(cap, &context)
}

fn resolve_session_todo_decision(
    db: &DeskDb,
    data_dir: &Path,
    actor: &str,
    session: &SessionRecord,
    archived: bool,
) -> TodoTrackingDecision {
    let cap = todo_tracking_capability_for_provider(&session.provider);
    let effective_autonomy =
        crate::session_runner::effective_session_autonomy_on_db(db, data_dir, session);
    let base_profile = crate::session_runner::effective_session_tool_profile_with_autonomy(
        session,
        &effective_autonomy,
    );
    let policy = crate::session_runner::resolve_turn_permission_policy_with_effective(
        session,
        base_profile,
        &effective_autonomy,
    );
    let unattended = crate::policy_shadow::is_unattended_session_on_db(db, session)
        || is_non_user_started_by(&session.started_by);
    let unattended_non_full =
        unattended && (session.plan_mode || !effective_autonomy.eq_ignore_ascii_case("full"));
    let is_work_task = !matches!(db.pm_work_task_for_session(&session.id), Ok(None));
    let is_read_only_chat = af_desk_db::models::is_read_only_chat(session.forked_from.as_ref());
    let is_role_or_bot = is_non_user_started_by(&session.started_by)
        || matches!(
            session.role.trim().to_ascii_lowercase().as_str(),
            "orchestrator" | "pm" | "bot" | "role"
        );
    resolve_decision_from_facts(
        &cap,
        &TodoDecisionFacts {
            archived,
            actor,
            base_profile,
            policy,
            unattended_non_full,
            is_work_task,
            is_read_only_chat,
            is_role_or_bot,
            plan_mode: session.plan_mode,
            host_harness_disabled: crate::work_items::is_class_b_work_items_disabled(),
        },
    )
}

pub fn session_allows_todo_reads(
    db: &DeskDb,
    data_dir: &Path,
    actor: &str,
    session: &SessionRecord,
) -> bool {
    let archived = db
        .with_conn(|conn| is_session_or_project_archived_on_conn(conn, session))
        .unwrap_or(true);
    resolve_session_todo_decision(db, data_dir, actor, session, archived).allows_read_updates
}

#[cfg(test)]
mod tests {
    use af_protocol::session_todos::{TodoTrackingMode, TodoTrackingReason};
    use serde_json::json;

    use super::*;

    fn standard_facts() -> TodoDecisionFacts<'static> {
        TodoDecisionFacts {
            archived: false,
            actor: "desktop_owner:local-human",
            base_profile: ToolProfile::WriteWorker,
            policy: TurnPermissionPolicy::WorkspaceAutoEdit,
            unattended_non_full: false,
            is_work_task: false,
            is_read_only_chat: false,
            is_role_or_bot: false,
            plan_mode: false,
            host_harness_disabled: false,
        }
    }

    #[test]
    fn resolve_decision_enforces_host_harness_disabled_only_for_fallback() {
        let fallback_cap = TodoTrackingCapability {
            native_availability: TodoNativeAvailability::Unavailable,
            capture_kind: TodoCaptureKind::None,
            can_disable_native: false,
            scoped_mcp: true,
        };
        let enabled = resolve_decision_from_facts(&fallback_cap, &standard_facts());
        assert_eq!(enabled.mode, TodoTrackingMode::FallbackMcpTodoTool);

        let disabled = resolve_decision_from_facts(
            &fallback_cap,
            &TodoDecisionFacts {
                host_harness_disabled: true,
                ..standard_facts()
            },
        );
        assert_eq!(disabled.mode, TodoTrackingMode::ObserveOnly);
        assert_eq!(disabled.reason, TodoTrackingReason::HostHarnessDisabled);

        let no_mcp_cap = TodoTrackingCapability {
            native_availability: TodoNativeAvailability::Unavailable,
            capture_kind: TodoCaptureKind::None,
            can_disable_native: false,
            scoped_mcp: false,
        };
        let no_mcp_decision = resolve_decision_from_facts(&no_mcp_cap, &standard_facts());
        assert_eq!(no_mcp_decision.mode, TodoTrackingMode::ObserveOnly);
        assert_eq!(no_mcp_decision.reason, TodoTrackingReason::McpUnavailable);

        let native_cap = TodoTrackingCapability {
            native_availability: TodoNativeAvailability::Available,
            capture_kind: TodoCaptureKind::Snapshot,
            can_disable_native: false,
            scoped_mcp: true,
        };
        let native_with_b_off = resolve_decision_from_facts(
            &native_cap,
            &TodoDecisionFacts {
                host_harness_disabled: true,
                ..standard_facts()
            },
        );
        assert_eq!(
            native_with_b_off.mode,
            TodoTrackingMode::NativeStructuredPlanTool
        );

        for provider in SupportedProvider::ALL {
            let caps = provider.descriptor().capabilities;
            let expected_scoped = matches!(caps.room_routing, BotRouting::DeskMcpTools)
                || matches!(caps.bot_routing, BotRouting::DeskMcpTools)
                || caps.mcp_sse;
            assert_eq!(
                todo_tracking_capability_for_provider(provider.id()).scoped_mcp,
                expected_scoped,
                "{}",
                provider.id()
            );
        }

        let unknown_cap = todo_tracking_capability_for_provider("unregistered-provider-xyz");
        let unknown_decision = resolve_decision_from_facts(&unknown_cap, &standard_facts());
        assert_eq!(unknown_decision.mode, TodoTrackingMode::ObserveOnly);
        assert_eq!(
            unknown_decision.reason,
            TodoTrackingReason::UnknownCapabilityFailClosed
        );
    }

    #[cfg(feature = "synthetic-provider")]
    #[test]
    fn synthetic_provider_reports_non_mcp_scoped_capability() {
        for provider in [
            SupportedProvider::Synthetic,
            SupportedProvider::SyntheticLocal,
        ] {
            let cap = todo_tracking_capability_for_provider(provider.id());
            assert!(!cap.scoped_mcp, "{}", provider.id());
            let decision = resolve_decision_from_facts(&cap, &standard_facts());
            assert_eq!(decision.mode, TodoTrackingMode::ObserveOnly);
            assert_eq!(decision.reason, TodoTrackingReason::McpUnavailable);
        }
    }

    #[test]
    fn resolve_decision_denies_mobile_readonly_on_blocked_sessions_and_allows_normal() {
        let cap = TodoTrackingCapability {
            native_availability: TodoNativeAvailability::Available,
            capture_kind: TodoCaptureKind::Snapshot,
            can_disable_native: false,
            scoped_mcp: true,
        };

        let ro_normal = resolve_decision_from_facts(
            &cap,
            &TodoDecisionFacts {
                actor: "mobile:readonly:dev-1",
                ..standard_facts()
            },
        );
        assert_eq!(ro_normal.mode, TodoTrackingMode::Disabled);
        assert!(ro_normal.allows_read_updates);

        let ro_archived = resolve_decision_from_facts(
            &cap,
            &TodoDecisionFacts {
                archived: true,
                actor: "mobile:readonly:dev-1",
                ..standard_facts()
            },
        );
        assert_eq!(ro_archived.mode, TodoTrackingMode::Disabled);
        assert!(!ro_archived.allows_read_updates);

        let ro_no_tools = resolve_decision_from_facts(
            &cap,
            &TodoDecisionFacts {
                actor: "mobile:readonly:dev-1",
                base_profile: ToolProfile::NoTools,
                ..standard_facts()
            },
        );
        assert_eq!(ro_no_tools.mode, TodoTrackingMode::Disabled);
        assert!(!ro_no_tools.allows_read_updates);

        let ro_unattended = resolve_decision_from_facts(
            &cap,
            &TodoDecisionFacts {
                actor: "mobile:readonly:dev-1",
                policy: TurnPermissionPolicy::UnattendedReject,
                unattended_non_full: true,
                ..standard_facts()
            },
        );
        assert_eq!(ro_unattended.mode, TodoTrackingMode::Disabled);
        assert!(!ro_unattended.allows_read_updates);

        let ro_unattended_flag_only = resolve_decision_from_facts(
            &cap,
            &TodoDecisionFacts {
                actor: "mobile:readonly:dev-1",
                unattended_non_full: true,
                ..standard_facts()
            },
        );
        assert_eq!(ro_unattended_flag_only.mode, TodoTrackingMode::Disabled);
        assert!(!ro_unattended_flag_only.allows_read_updates);

        let wt = resolve_decision_from_facts(
            &cap,
            &TodoDecisionFacts {
                is_work_task: true,
                ..standard_facts()
            },
        );
        assert_eq!(wt.mode, TodoTrackingMode::ObserveOnly);
        assert_eq!(wt.reason, TodoTrackingReason::WorkTaskScopeClosed);

        let bot = resolve_decision_from_facts(
            &cap,
            &TodoDecisionFacts {
                policy: TurnPermissionPolicy::FullBypass,
                is_role_or_bot: true,
                ..standard_facts()
            },
        );
        assert_eq!(bot.mode, TodoTrackingMode::ObserveOnly);
    }

    #[test]
    fn is_non_user_started_by_fails_closed_on_malformed_inputs() {
        assert!(is_non_user_started_by(&json!({
            "kind": "automation",
            "botId": "b1"
        })));
        assert!(is_non_user_started_by(&json!({
            "kind": "user",
            "botId": "b1"
        })));
        assert!(is_non_user_started_by(&json!({ "kind": 123 })));
        assert!(is_non_user_started_by(&json!({ "kind": true })));
        assert!(is_non_user_started_by(&json!({ "type": 456 })));
        assert!(is_non_user_started_by(&json!({
            "kind": null,
            "type": "automation"
        })));
        assert!(is_non_user_started_by(&json!({
            "kind": null,
            "type": 123
        })));
        assert!(is_non_user_started_by(&json!({
            "kind": "user",
            "type": 123
        })));
        assert!(is_non_user_started_by(&json!({
            "kind": "user",
            "type": "automation"
        })));
        assert!(is_non_user_started_by(&json!([1, 2])));
        assert!(is_non_user_started_by(&json!(true)));
        assert!(is_non_user_started_by(&json!(42)));
        assert!(!is_non_user_started_by(&json!({ "kind": "user" })));
        assert!(!is_non_user_started_by(&json!({ "kind": null })));
        assert!(!is_non_user_started_by(&json!({
            "kind": null,
            "type": null
        })));
        assert!(!is_non_user_started_by(&json!(null)));
    }

    #[test]
    fn session_allows_todo_reads_blocks_bot_id_started_by_on_non_full_and_plan_mode() {
        let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
            .expect("open db");
        let data_dir =
            std::env::temp_dir().join(format!("af-session-todos-unit-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&data_dir).expect("create temp data dir");

        let seed = |sid: &str, autonomy: &str, plan_mode: bool| {
            db.with_conn(|conn| {
                conn.execute(
                    "INSERT INTO sessions
                         (id, role, started_by, purpose, work_key, scope, provider, autonomy,
                          plan_mode, status, cwd, created_at, updated_at)
                     VALUES (?1, 'worker', ?2, 'todo policy test', ?3, 'write',
                             'claude', ?4, ?5, 'idle', '/tmp/todo-test',
                             '2026-12-26T00:00:00Z', '2026-12-26T00:00:00Z')",
                    af_desk_db::rusqlite::params![
                        sid,
                        r#"{"kind":"user","botId":"b1"}"#,
                        format!("wk-{sid}"),
                        autonomy,
                        i64::from(plan_mode),
                    ],
                )?;
                Ok(())
            })
            .expect("seed session");
        };

        seed("s-bot-std", "standard", false);
        seed("s-bot-full-plan", "full", true);
        let s_std = db.get_session("s-bot-std").expect("std session");
        let s_plan = db.get_session("s-bot-full-plan").expect("plan session");

        for actor in ["desktop_owner:local-human", "mobile:readonly:dev-1"] {
            assert!(
                !session_allows_todo_reads(&db, &data_dir, actor, &s_std),
                "expected deny for {actor} on non-full botId session"
            );
            assert!(
                !session_allows_todo_reads(&db, &data_dir, actor, &s_plan),
                "expected deny for {actor} on full+plan_mode botId session"
            );
        }

        let _ = std::fs::remove_dir_all(&data_dir);
    }
}
