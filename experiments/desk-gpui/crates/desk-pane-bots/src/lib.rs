#![forbid(unsafe_code)]

use desk_protocol::{BotDirectWriteScope, BotRunSummary, BotSummary, EffectiveWriteScopeView};
use desk_ui_kit::theme::{StatusTone, ThemeMode, ThemePalette, component_size, radius, space};
use gpui::{Pixels, px};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BotsIntent {
    SelectBot {
        bot_id: String,
    },
    StartRun {
        bot_id: String,
        prompt: String,
    },
    StopRun {
        bot_id: String,
        run_id: String,
    },
    SetWriteScope {
        bot_id: String,
        scope: BotDirectWriteScope,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotsSnapshot {
    pub active_bot_id: Option<String>,
    pub bot_count: usize,
    pub running_count: usize,
    pub pending_approval_count: usize,
    pub write_scope: Option<BotDirectWriteScope>,
}

impl BotsSnapshot {
    pub fn from_protocol(
        bots: &[BotSummary],
        runs: &[BotRunSummary],
        active_bot_id: Option<&str>,
    ) -> Self {
        let active = active_bot_id
            .and_then(|id| bots.iter().find(|b| b.bot_id == id))
            .or_else(|| bots.first());
        let running_count = runs
            .iter()
            .filter(|r| {
                matches!(
                    r.state.trim().to_ascii_lowercase().as_str(),
                    "queued" | "precheck" | "running" | "verifying" | "waiting_delegation"
                )
            })
            .count();
        let pending_approval_count = runs
            .iter()
            .filter(|r| {
                matches!(
                    r.state.trim().to_ascii_lowercase().as_str(),
                    "waiting_approval" | "waiting_human_wall" | "awaiting_signoff" | "needs_you"
                )
            })
            .count();
        let write_scope = active
            .and_then(|b| b.effective_write_scope.as_ref())
            .and_then(|view| match view {
                EffectiveWriteScopeView::Known(scope) => Some(scope.direct.clone()),
                EffectiveWriteScopeView::Unrecognized(_) => None,
            });
        Self {
            active_bot_id: active.map(|b| b.bot_id.clone()),
            bot_count: bots.len(),
            running_count,
            pending_approval_count,
            write_scope,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BotsSurfaceMetrics {
    pub avatar_sm: Pixels,
    pub avatar_md: Pixels,
    pub card_radius: Pixels,
    pub section_gap: Pixels,
}

pub fn bots_surface_metrics() -> BotsSurfaceMetrics {
    BotsSurfaceMetrics {
        avatar_sm: px(component_size::AVATAR_SM),
        avatar_md: px(component_size::AVATAR_MD),
        card_radius: px(radius::LG),
        section_gap: px(space::S4U),
    }
}

pub fn bots_status_tone(snapshot: &BotsSnapshot) -> StatusTone {
    if snapshot.pending_approval_count > 0 {
        StatusTone::Needs
    } else if snapshot.running_count > 0 {
        StatusTone::Running
    } else {
        StatusTone::Idle
    }
}

pub fn bots_palette(mode: ThemeMode) -> &'static ThemePalette {
    ThemePalette::for_mode(mode)
}

#[cfg(test)]
mod tests {
    use desk_protocol::BotWriteScopeReason;
    use serde_json::json;

    use super::*;

    fn sample_bot(bot_id: &str, scope: serde_json::Value) -> BotSummary {
        serde_json::from_value(json!({
            "botId": bot_id,
            "effectiveWriteScope": scope,
        }))
        .expect("decode bot")
    }

    fn sample_run(run_id: &str, state: &str) -> BotRunSummary {
        serde_json::from_value(json!({
            "runId": run_id,
            "botId": "bot-1",
            "state": state,
        }))
        .expect("decode run")
    }

    #[test]
    fn from_protocol_extracts_write_scope_and_ignores_unknown_values() {
        let bots = vec![
            sample_bot(
                "bot-ro",
                json!({
                    "direct": { "mode": "read_only", "reason": "as_configured" },
                    "derived": { "mode": "workspace_write" }
                }),
            ),
            sample_bot(
                "bot-unknown",
                json!({ "direct": { "mode": "future_mode" } }),
            ),
            sample_bot("bot-none", json!(null)),
        ];

        let ro = BotsSnapshot::from_protocol(&bots, &[], Some("bot-ro"));
        assert_eq!(ro.bot_count, 3);
        assert_eq!(ro.active_bot_id.as_deref(), Some("bot-ro"));
        assert_eq!(
            ro.write_scope,
            Some(BotDirectWriteScope::ReadOnly {
                reason: BotWriteScopeReason::AsConfigured,
            })
        );

        let unknown = BotsSnapshot::from_protocol(&bots, &[], Some("bot-unknown"));
        assert_eq!(unknown.write_scope, None);

        let missing = BotsSnapshot::from_protocol(&bots, &[], Some("bot-none"));
        assert_eq!(missing.write_scope, None);
    }

    #[test]
    fn from_protocol_counts_runs_and_prioritizes_pending_approvals() {
        let bots = vec![sample_bot("bot-1", json!(null))];
        let runs_needs = vec![
            sample_run("r-1", "RUNNING"),
            sample_run("r-2", "WAITING_APPROVAL"),
            sample_run("r-3", "WAITING_HUMAN_WALL"),
            sample_run("r-4", "AWAITING_SIGNOFF"),
            sample_run("r-5", "NEEDS_YOU"),
            sample_run("r-6", "DONE"),
        ];
        let needs = BotsSnapshot::from_protocol(&bots, &runs_needs, Some("bot-1"));
        assert_eq!(needs.running_count, 1);
        assert_eq!(needs.pending_approval_count, 4);
        assert_eq!(bots_status_tone(&needs), StatusTone::Needs);

        let running = BotsSnapshot::from_protocol(
            &bots,
            &[
                sample_run("r-1", "QUEUED"),
                sample_run("r-2", "PRECHECK"),
                sample_run("r-3", "VERIFYING"),
                sample_run("r-4", "WAITING_DELEGATION"),
                sample_run("r-5", "DONE"),
            ],
            None,
        );
        assert_eq!(running.active_bot_id.as_deref(), Some("bot-1"));
        assert_eq!(running.running_count, 4);
        assert_eq!(running.pending_approval_count, 0);
        assert_eq!(bots_status_tone(&running), StatusTone::Running);

        let idle = BotsSnapshot::from_protocol(&bots, &[sample_run("r-6", "DONE")], None);
        assert_eq!(idle.running_count, 0);
        assert_eq!(idle.pending_approval_count, 0);
        assert_eq!(bots_status_tone(&idle), StatusTone::Idle);
    }
}
