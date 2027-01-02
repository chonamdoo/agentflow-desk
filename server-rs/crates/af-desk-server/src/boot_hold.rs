use af_desk_db::factory::normalize_factory_autonomy_mode;
use bytes::Bytes;
use http::StatusCode;
use http_body_util::Full;
use hyper::Response;

use crate::config::HostMode;
use crate::routes_wave0::json_error_opts;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum StartupStep {
    WriteServerJson,
    LoadMobileSessions,
    ReconcileTailscaleServe,
    BuildSkillsSync,
    StartQaBrowser,
    SpawnModelDiscovery,
    SpawnRoutineScheduler,
    SpawnSkillsSyncLoop,
    SpawnStorageMaintenance,
    SpawnLimitResumeLoop,
    SpawnAfAttachLoop,
    SpawnFactoryLoop,
}

pub const BOOT_HOLD_ALLOWED_STARTUP_STEPS: &[StartupStep] = &[
    StartupStep::WriteServerJson,
    StartupStep::LoadMobileSessions,
    StartupStep::ReconcileTailscaleServe,
    #[cfg(feature = "skills-sync")]
    StartupStep::BuildSkillsSync,
];

pub const NORMAL_ONLY_STARTUP_STEPS: &[StartupStep] = &[
    StartupStep::StartQaBrowser,
    StartupStep::SpawnModelDiscovery,
    StartupStep::SpawnRoutineScheduler,
    #[cfg(feature = "skills-sync")]
    StartupStep::SpawnSkillsSyncLoop,
    StartupStep::SpawnStorageMaintenance,
    StartupStep::SpawnLimitResumeLoop,
    StartupStep::SpawnAfAttachLoop,
    StartupStep::SpawnFactoryLoop,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StartupPlan {
    pub mode: HostMode,
}

impl StartupPlan {
    pub const fn for_mode(mode: HostMode) -> Self {
        Self { mode }
    }

    pub fn allows(self, step: StartupStep) -> bool {
        match self.mode {
            HostMode::Normal => {
                BOOT_HOLD_ALLOWED_STARTUP_STEPS.contains(&step)
                    || NORMAL_ONLY_STARTUP_STEPS.contains(&step)
            }
            HostMode::BootHold => BOOT_HOLD_ALLOWED_STARTUP_STEPS.contains(&step),
            HostMode::Quarantine | HostMode::Adopting => false,
        }
    }

    #[cfg(test)]
    fn enabled_steps(self) -> Vec<StartupStep> {
        BOOT_HOLD_ALLOWED_STARTUP_STEPS
            .iter()
            .chain(NORMAL_ONLY_STARTUP_STEPS.iter())
            .copied()
            .filter(|step| self.allows(*step))
            .collect()
    }
}

/// Returns `true` when switching to `mode` must be blocked during `boot-hold` (safe downgrades `manual` and `assisted` remain allowed).
pub fn is_boot_hold_blocked_autonomy_mode(mode: &str) -> bool {
    !matches!(
        normalize_factory_autonomy_mode(mode),
        Some("manual" | "assisted")
    )
}

pub fn is_boot_hold_blocked_start_path(method: &str, path: &str) -> bool {
    if !method.eq_ignore_ascii_case("POST") {
        return false;
    }

    let normalized = path
        .strip_prefix("/api")
        .filter(|rest| rest.starts_with('/'))
        .unwrap_or(path);

    if normalized == "/sessions" || normalized == "/sessions/" {
        return true;
    }
    if normalized == "/af/start" || normalized == "/af/publish" {
        return true;
    }
    if normalized == "/bots/tickets/dispatch" {
        return true;
    }
    if normalized == "/bots/workflows" || normalized == "/bots/watches" {
        return true;
    }

    let Some(rest) = normalized.strip_prefix('/') else {
        return false;
    };
    let segments: Vec<&str> = rest.split('/').collect();
    if segments.iter().any(|segment| segment.is_empty()) {
        return false;
    }

    #[cfg(feature = "skills-sync")]
    if matches!(segments.as_slice(), ["skills", "sync", "run" | "trust-key"]) {
        return true;
    }

    matches!(
        segments.as_slice(),
        ["automations", _, "run"]
            | ["af", "attach", "retry"]
            | [
                "projects",
                _,
                "factory",
                "tick" | "scout" | "admit" | "resume"
            ]
            | ["projects", _, "swarm", "batches", _, "approve" | "retry"]
            | ["projects", _, "self-improvement", ..]
            | [
                "sessions",
                _,
                "fork"
                    | "fork-confirm"
                    | "handoff"
                    | "context-handoff"
                    | "review"
                    | "side-chat"
                    | "messages"
                    | "compact",
            ]
            | ["sessions", _, "queue", _, "send-now" | "deliver"]
            | [
                "bots",
                _,
                "runs" | "messages" | "delegate-af" | "workflow-trials"
            ]
            | ["bots", _, "workflow-trials", _, "confirm"]
            | ["bots", _, "routines" | "workflows", _, "run"]
            | ["bots", _, "approvals", _, "execute"]
            | [
                "bots",
                "rooms",
                _,
                "messages"
                    | "resume-delivery"
                    | "advance"
                    | "chains"
                    | "summary-chain"
                    | "delegate-af"
                    | "queue"
            ]
            | ["bots", "rooms", _, "cards", _, "commit"]
            | [
                "rooms",
                _,
                "messages"
                    | "resume-delivery"
                    | "advance"
                    | "chains"
                    | "summary-chain"
                    | "trigger"
                    | "delegate-af"
                    | "queue"
            ]
            | ["rooms", _, "cards", _, "commit"]
            | ["qa", "sessions"]
            | ["qa", "browser", "sessions"]
            | ["qa", "requests", _, "run"]
            | ["qa", "requests", _, "jobs", _, "rerun"]
            | ["qa", "mobile", "devices", _, _, "boot" | "launch"]
            | ["qa-node", "claim" | "started"]
            | ["qa-node", "jobs", _, _, _, "started"]
            | ["orchestration", "orchestrator"]
            | ["orchestration", "orchestrator", "messages" | "start-fresh"]
            | ["orchestration", "home", "project-request"]
            | ["orchestration", "home", "project-request", _, "confirm"]
            | ["orchestration", "projects", _, "pm"]
            | [
                "orchestration",
                "projects",
                _,
                "pm",
                "messages" | "start-fresh"
            ]
            | ["providers", _, "update"]
            | ["personal-connections", "host", "schedules", "run"]
            | ["personal-connections", "device", "insert"]
    )
}

pub fn boot_hold_response(csp_host: Option<&str>, skip_csp: bool) -> Response<Full<Bytes>> {
    json_error_opts(
        StatusCode::CONFLICT,
        "host_boot_hold",
        "Host is in boot-hold mode; resume the host before starting new work.",
        csp_host,
        skip_csp,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boot_hold_plan_matches_exact_allowlist() {
        let plan = StartupPlan::for_mode(HostMode::BootHold);
        assert_eq!(plan.enabled_steps(), BOOT_HOLD_ALLOWED_STARTUP_STEPS);
        for step in NORMAL_ONLY_STARTUP_STEPS {
            assert!(
                !plan.allows(*step),
                "expected {step:?} blocked in boot-hold"
            );
        }
    }

    #[test]
    fn normal_plan_allows_all_startup_steps() {
        let plan = StartupPlan::for_mode(HostMode::Normal);
        for step in BOOT_HOLD_ALLOWED_STARTUP_STEPS
            .iter()
            .chain(NORMAL_ONLY_STARTUP_STEPS.iter())
        {
            assert!(plan.allows(*step), "expected {step:?} allowed in normal");
        }
    }

    #[cfg(feature = "skills-sync")]
    #[test]
    fn skills_sync_startup_steps_match_feature_enabled_plans() {
        let normal = StartupPlan::for_mode(HostMode::Normal);
        let boot_hold = StartupPlan::for_mode(HostMode::BootHold);
        assert!(normal.allows(StartupStep::BuildSkillsSync));
        assert!(normal.allows(StartupStep::SpawnSkillsSyncLoop));
        assert!(boot_hold.allows(StartupStep::BuildSkillsSync));
        assert!(!boot_hold.allows(StartupStep::SpawnSkillsSyncLoop));
        assert!(
            normal
                .enabled_steps()
                .contains(&StartupStep::BuildSkillsSync)
        );
        assert!(
            normal
                .enabled_steps()
                .contains(&StartupStep::SpawnSkillsSyncLoop)
        );
    }

    #[cfg(not(feature = "skills-sync"))]
    #[test]
    fn skills_sync_startup_steps_disallowed_when_feature_disabled() {
        let normal = StartupPlan::for_mode(HostMode::Normal);
        let boot_hold = StartupPlan::for_mode(HostMode::BootHold);
        for step in [
            StartupStep::BuildSkillsSync,
            StartupStep::SpawnSkillsSyncLoop,
        ] {
            assert!(!normal.allows(step), "normal must disallow {step:?}");
            assert!(!boot_hold.allows(step), "boot-hold must disallow {step:?}");
            assert!(!normal.enabled_steps().contains(&step));
            assert!(!boot_hold.enabled_steps().contains(&step));
        }
    }

    #[test]
    fn quarantine_and_adopting_plans_block_all_startup_steps() {
        for mode in [HostMode::Quarantine, HostMode::Adopting] {
            let plan = StartupPlan::for_mode(mode);
            assert!(plan.enabled_steps().is_empty(), "mode={mode:?}");
        }
    }

    #[cfg(feature = "skills-sync")]
    #[test]
    fn skills_sync_mutating_routes_blocked_in_boot_hold_reads_allowed() {
        assert!(is_boot_hold_blocked_start_path(
            "POST",
            "/api/skills/sync/run"
        ));
        assert!(is_boot_hold_blocked_start_path(
            "POST",
            "/api/skills/sync/trust-key"
        ));
        assert!(!is_boot_hold_blocked_start_path(
            "GET",
            "/api/skills/sync/status"
        ));
        assert!(!is_boot_hold_blocked_start_path(
            "GET",
            "/api/skills/sync/proposals"
        ));
        assert!(!is_boot_hold_blocked_start_path(
            "GET",
            "/api/skills/sync/run"
        ));
    }

    #[cfg(not(feature = "skills-sync"))]
    #[test]
    fn skills_sync_routes_not_claimed_by_boot_hold_when_feature_disabled() {
        for path in [
            "/api/skills/sync/run",
            "/api/skills/sync/trust-key",
            "/api/skills/sync/status",
            "/api/skills/sync/proposals",
        ] {
            assert!(!is_boot_hold_blocked_start_path("POST", path));
            assert!(!is_boot_hold_blocked_start_path("GET", path));
        }
    }

    #[test]
    fn rooms_qa_sessions_and_self_improvement_mutations_blocked_in_boot_hold() {
        for path in [
            "/api/bots/rooms/room-1/messages",
            "/api/bots/rooms/room-1/advance",
            "/api/bots/rooms/room-1/resume-delivery",
            "/api/rooms/room-1/resume-delivery",
            "/api/bots/rooms/room-1/cards/card-1/commit",
            "/api/rooms/room-1/messages",
            "/api/rooms/room-1/advance",
            "/api/rooms/room-1/chains",
            "/api/rooms/room-1/trigger",
            "/api/rooms/room-1/cards/card-1/commit",
            "/api/qa/sessions",
            "/api/qa/browser/sessions",
            "/api/qa/requests/req-1/run",
            "/api/qa/requests/req-1/jobs/android/rerun",
            "/api/qa/mobile/devices/ios/udid-1/boot",
            "/api/qa/mobile/devices/android/avd-1/launch",
            "/api/qa-node/claim",
            "/api/qa-node/started",
            "/api/qa-node/jobs/req-1/android/1/started",
            "/api/projects/proj-1/self-improvement/refresh",
            "/api/projects/proj-1/self-improvement/lessons",
        ] {
            assert!(
                is_boot_hold_blocked_start_path("POST", path),
                "expected POST {path} blocked in boot-hold"
            );
            assert!(
                !is_boot_hold_blocked_start_path("GET", path),
                "expected GET {path} allowed in boot-hold"
            );
        }
        for allowed in [
            "/api/bots/rooms/room-1/halt",
            "/api/bots/rooms/room-1/archive",
            "/api/rooms/room-1/halt",
            "/api/rooms/room-1/archive",
            "/api/qa/requests/req-1/approve",
            "/api/qa/requests/req-1/discard",
            "/api/qa/requests/req-1/jobs/android/1/cancel",
            "/api/qa-node/heartbeat",
            "/api/qa-node/jobs/req-1/android/1/heartbeat",
            "/api/qa-node/jobs/req-1/android/1/report",
            "/api/qa-node/jobs/req-1/android/1/cancel-ack",
            "/api/qa-node/jobs/req-1/android/1/release",
        ] {
            assert!(
                !is_boot_hold_blocked_start_path("POST", allowed),
                "expected POST {allowed} allowed in boot-hold"
            );
        }
    }

    #[test]
    fn provider_cli_update_post_blocked_in_boot_hold_and_get_allowed() {
        for provider in ["claude", "codex", "agy"] {
            let path = format!("/api/providers/{provider}/update");
            assert!(is_boot_hold_blocked_start_path("POST", &path));
            assert!(!is_boot_hold_blocked_start_path("GET", &path));
        }
    }

    #[test]
    fn swarm_batch_approve_and_retry_blocked_in_boot_hold_reject_allowed() {
        for path in [
            "/api/projects/proj-1/swarm/batches/batch-1/approve",
            "/api/projects/proj-1/swarm/batches/batch-1/retry",
        ] {
            assert!(
                is_boot_hold_blocked_start_path("POST", path),
                "expected POST {path} blocked in boot-hold"
            );
            assert!(
                !is_boot_hold_blocked_start_path("GET", path),
                "expected GET {path} allowed in boot-hold"
            );
        }
        for allowed in [
            "/api/projects/proj-1/swarm/batches/batch-1/reject",
            "/api/projects/proj-1/swarm/batches/batch-1/approve/extra",
            "/api/projects/proj-1/swarm/batches/approve",
            "/api/projects/proj-1/swarm/batches//approve",
            "/api/projects/proj-1/swarm/batches/batch-1/approve/",
        ] {
            assert!(
                !is_boot_hold_blocked_start_path("POST", allowed),
                "expected POST {allowed} not matched by start blocker"
            );
        }
    }
}
