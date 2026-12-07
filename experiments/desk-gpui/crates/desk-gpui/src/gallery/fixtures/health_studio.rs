use std::sync::Arc;

use desk_protocol::{
    BotHealthEntryDto, BotHealthStatusDto, BotSkillHealthSummaryDto, BotSkillHealthTotalsDto,
    HealthStudioSnapshot, SkillHealthEntryDto,
};
use gpui::{AppContext, IntoElement};

use crate::gallery::registry::{
    FixtureCx, GalleryEntry, GalleryView, ScreenId, StateClass, ThemeSet, ViewportSet,
};
use crate::health_studio::{HealthStudioCallbacks, HealthStudioPane, HealthStudioTab};

const SOURCES: &[&str] = &["health_studio.rs"];

pub const ENTRIES: &[GalleryEntry] = &[
    GalleryEntry {
        screen: ScreenId::HealthStudio,
        state: "typical",
        class: StateClass::Typical,
        build: typical,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(expected_typical),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::HealthStudio,
        state: "unmeasured-pinned",
        class: StateClass::Typical,
        build: unmeasured_pinned,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(expected_unmeasured_pinned),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::HealthStudio,
        state: "empty",
        class: StateClass::Empty,
        build: empty,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(expected_empty),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::HealthStudio,
        state: "long-text",
        class: StateClass::LongText,
        build: long_text,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(expected_long_text),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::HealthStudio,
        state: "error-blocked",
        class: StateClass::Blocked,
        build: error_blocked,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(expected_error_blocked),
        min_nodes: None,
    },
];

fn expected_typical() -> Vec<String> {
    vec![
        "봇·스킬 운영 점검".to_string(),
        "미계측".to_string(),
        "안정".to_string(),
        "실패 감지".to_string(),
        "연결 봇 1개 · 활성 1개 · 정상 1개 · 실패 0개 · 실행 표본 미계측".to_string(),
        "연결 봇 1개 · 활성 1개 · 정상 1개 · 실패 0개 · 실행 표본 12회".to_string(),
    ]
}

fn expected_unmeasured_pinned() -> Vec<String> {
    vec![
        "봇·스킬 운영 점검".to_string(),
        "tdd".to_string(),
        "미계측".to_string(),
        "연결 봇 1개 · 활성 1개 · 정상 1개 · 실패 0개 · 실행 표본 미계측".to_string(),
    ]
}

fn expected_empty() -> Vec<String> {
    vec![
        "봇·스킬 운영 점검".to_string(),
        "표시할 봇·스킬 상태 데이터가 아직 없습니다.".to_string(),
    ]
}

fn expected_long_text() -> Vec<String> {
    vec![
        "봇·스킬 운영 점검".to_string(),
        "미계측".to_string(),
        "확인 필요".to_string(),
    ]
}

fn expected_error_blocked() -> Vec<String> {
    vec![
        "봇·스킬 운영 점검".to_string(),
        "데스크톱 소유자 세션에서만 재현 계획을 승인하거나 거절할 수 있습니다.".to_string(),
    ]
}

fn typical(fx: &mut FixtureCx) -> GalleryView {
    let summary = BotSkillHealthSummaryDto {
        schema_version: "bot-skill-health/1".to_string(),
        generated_at: "2026-12-06T00:00:00Z".to_string(),
        window_days: 7,
        bundled_skill_count: 76,
        summary: BotSkillHealthTotalsDto {
            window_days: 7,
            total_bots: 2,
            healthy_bots: 1,
            degraded_bots: 0,
            failing_bots: 1,
            idle_bots: 0,
            total_pinned_skills: 4,
            open_orphaned_messages: 0,
            overall_cache_hit_ratio: Some(0.8),
        },
        bots: vec![
            sample_bot(
                "bot-alpha",
                "알파 봇",
                BotHealthStatusDto::Healthy,
                10,
                0,
                1.0,
            ),
            sample_bot(
                "bot-beta",
                "베타 봇",
                BotHealthStatusDto::Failing,
                1,
                3,
                0.25,
            ),
        ],
        skills: vec![
            SkillHealthEntryDto {
                skill_id: "tdd".to_string(),
                pinned_bot_count: 1,
                bundled_present: true,
                active_bots: vec!["bot-alpha".to_string()],
                healthy_bots: 1,
                failing_bots: 0,
                sample_count: None,
            },
            SkillHealthEntryDto {
                skill_id: "verify".to_string(),
                pinned_bot_count: 1,
                bundled_present: true,
                active_bots: vec!["bot-alpha".to_string()],
                healthy_bots: 1,
                failing_bots: 0,
                sample_count: Some(0),
            },
            SkillHealthEntryDto {
                skill_id: "code-review".to_string(),
                pinned_bot_count: 1,
                bundled_present: true,
                active_bots: vec!["bot-alpha".to_string()],
                healthy_bots: 1,
                failing_bots: 0,
                sample_count: Some(12),
            },
            SkillHealthEntryDto {
                skill_id: "deploy-guard".to_string(),
                pinned_bot_count: 1,
                bundled_present: true,
                active_bots: vec!["bot-beta".to_string()],
                healthy_bots: 0,
                failing_bots: 1,
                sample_count: Some(4),
            },
        ],
    };
    build_pane(
        fx,
        HealthStudioSnapshot {
            health_summary: Some(summary),
            ..HealthStudioSnapshot::default()
        },
    )
}

fn unmeasured_pinned(fx: &mut FixtureCx) -> GalleryView {
    let summary = BotSkillHealthSummaryDto {
        schema_version: "bot-skill-health/1".to_string(),
        generated_at: "2026-12-06T00:00:00Z".to_string(),
        window_days: 7,
        bundled_skill_count: 76,
        summary: BotSkillHealthTotalsDto {
            window_days: 7,
            total_bots: 1,
            healthy_bots: 1,
            degraded_bots: 0,
            failing_bots: 0,
            idle_bots: 0,
            total_pinned_skills: 2,
            open_orphaned_messages: 0,
            overall_cache_hit_ratio: Some(0.85),
        },
        bots: vec![sample_bot(
            "bot-alpha",
            "알파 봇",
            BotHealthStatusDto::Healthy,
            10,
            0,
            1.0,
        )],
        skills: vec![
            SkillHealthEntryDto {
                skill_id: "tdd".to_string(),
                pinned_bot_count: 1,
                bundled_present: true,
                active_bots: vec!["bot-alpha".to_string()],
                healthy_bots: 1,
                failing_bots: 0,
                sample_count: None,
            },
            SkillHealthEntryDto {
                skill_id: "code-review".to_string(),
                pinned_bot_count: 1,
                bundled_present: true,
                active_bots: vec!["bot-alpha".to_string()],
                healthy_bots: 1,
                failing_bots: 0,
                sample_count: Some(0),
            },
        ],
    };
    build_pane(
        fx,
        HealthStudioSnapshot {
            health_summary: Some(summary),
            ..HealthStudioSnapshot::default()
        },
    )
}

fn empty(fx: &mut FixtureCx) -> GalleryView {
    build_pane(fx, HealthStudioSnapshot::default())
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    let summary = BotSkillHealthSummaryDto {
        schema_version: "bot-skill-health/1".to_string(),
        generated_at: "2026-12-06T00:00:00Z".to_string(),
        window_days: 30,
        bundled_skill_count: 76,
        summary: BotSkillHealthTotalsDto {
            window_days: 30,
            total_bots: 1,
            healthy_bots: 1,
            degraded_bots: 0,
            failing_bots: 0,
            idle_bots: 0,
            total_pinned_skills: 2,
            open_orphaned_messages: 0,
            overall_cache_hit_ratio: Some(0.72),
        },
        bots: vec![sample_bot(
            "bot-long-name",
            "매우긴이름을가진배포검증자동화봇-워크스페이스협업담당-01",
            BotHealthStatusDto::Healthy,
            42,
            0,
            1.0,
        )],
        skills: vec![
            SkillHealthEntryDto {
                skill_id: "long-skill-identifier-without-spaces-check-layout-wrap".to_string(),
                pinned_bot_count: 3,
                bundled_present: true,
                active_bots: vec!["bot-long-name".to_string()],
                healthy_bots: 1,
                failing_bots: 0,
                sample_count: Some(0),
            },
            SkillHealthEntryDto {
                skill_id: "custom-local-workspace-skill".to_string(),
                pinned_bot_count: 1,
                bundled_present: false,
                active_bots: Vec::new(),
                healthy_bots: 0,
                failing_bots: 0,
                sample_count: None,
            },
        ],
    };
    build_pane(
        fx,
        HealthStudioSnapshot {
            health_summary: Some(summary),
            ..HealthStudioSnapshot::default()
        },
    )
}

fn error_blocked(fx: &mut FixtureCx) -> GalleryView {
    build_pane(
        fx,
        HealthStudioSnapshot {
            health_error: Some("owner_approval_required: desktop owner required".to_string()),
            repro_error: Some("capability_unavailable".to_string()),
            ..HealthStudioSnapshot::default()
        },
    )
}

fn build_pane(fx: &mut FixtureCx, snapshot: HealthStudioSnapshot) -> GalleryView {
    let theme = fx.theme;
    let pane = fx.app.new(|cx| {
        let mut pane = HealthStudioPane::new(theme, noop_callbacks(), cx);
        let req_gen = pane.begin_loading(cx);
        pane.apply_snapshot(req_gen, snapshot, cx);
        pane.set_tab(HealthStudioTab::BotHealth, cx);
        pane
    });
    Box::new(move || pane.clone().into_any_element())
}

fn sample_bot(
    bot_id: &str,
    display_name: &str,
    health_status: BotHealthStatusDto,
    done_count: u64,
    failed_count: u64,
    success_rate: f64,
) -> BotHealthEntryDto {
    BotHealthEntryDto {
        bot_id: bot_id.to_string(),
        slug: bot_id.to_string(),
        display_name: display_name.to_string(),
        state: "active".to_string(),
        pinned_skill_count: 2,
        total_assistant_messages: done_count + failed_count,
        done_count,
        failed_count,
        open_count: 0,
        success_rate: Some(success_rate),
        usage_turns: done_count + failed_count,
        input_tokens: 1000,
        cache_read_tokens: 4000,
        cache_write_tokens: 0,
        cache_hit_ratio: Some(0.8),
        estimated_cost_usd: 0.25,
        health_status,
    }
}

fn noop_callbacks() -> HealthStudioCallbacks {
    HealthStudioCallbacks {
        on_refresh: Arc::new(|_, _| {}),
        on_create_repro_plan: Arc::new(|_| {}),
        on_decide_repro_plan: Arc::new(|_, _| {}),
        on_start_hill_climb: Arc::new(|_| {}),
    }
}
