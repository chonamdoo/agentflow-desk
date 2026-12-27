use std::sync::{Arc, OnceLock};

use desk_protocol::{
    Capabilities, CapabilityId, CapabilityState, CapabilityUnavailableReason, FactoryItemRecord,
    FactoryLoopRecord, FactoryProjectState, FactoryStartThrottle, FactoryThrottleReason,
    FactoryWorkerRefusal,
};
use gpui::{AppContext, IntoElement, ParentElement, Styled, div};
use serde_json::{Value, json};
use tokio::runtime::Runtime;

use crate::factory_incidents_pane::{
    DAILY_BUDGET_GATE_HINT_KO, DAILY_BUDGET_HELPER_KO, DAILY_BUDGET_LABEL_KO,
    DAILY_BUDGET_SAVE_BUTTON_KO, FactoryIncidentsPane, FactoryIncidentsTab,
    VISION_STARTER_TEMPLATE,
};
use crate::gallery::registry::{
    FixtureCx, GalleryEntry, GalleryView, ScreenId, StateClass, ThemeSet, ViewportSet,
};
use crate::ui_components::factory_stop::FactoryStopControl;

const SOURCES: &[&str] = &["factory_incidents_pane.rs"];
const WORKER_REFUSAL_MESSAGE: &str =
    "Future Coder은(는) 코딩 작업자로 쓸 수 없어요. 다른 프로바이더를 골라 주세요.";

pub const ENTRIES: &[GalleryEntry] = &[
    GalleryEntry {
        screen: ScreenId::FactoryAutonomy,
        state: "start-throttled",
        class: StateClass::Blocked,
        build: |fx| {
            pane_view(
                fx,
                "assisted",
                None,
                Some(12.5),
                FactoryProjectState {
                    start_throttle: Some(FactoryStartThrottle {
                        reason: FactoryThrottleReason::CostUnknown,
                        detail: Some("usd_missing".into()),
                    }),
                    ..FactoryProjectState::default()
                },
            )
        },
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(|| {
            vec![
                "오늘 사용 · 비용 미확인".into(),
                "비용을 확인하지 못해 새 실행 시작을 멈춤 (cost_unknown) usd_missing".into(),
                "!text:오늘 사용 $12.50".into(),
            ]
        }),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::FactoryAutonomy,
        state: "worker-refused",
        class: StateClass::Blocked,
        build: |fx| {
            pane_view(
                fx,
                "software_factory",
                Some(json!({ "dailyBudgetUsd": 25.0 })),
                Some(12.5),
                FactoryProjectState {
                    worker_refusal: Some(FactoryWorkerRefusal {
                        provider: Some("provider-from-the-future".into()),
                        code: "code_from_the_future".into(),
                        missing: None,
                        message: WORKER_REFUSAL_MESSAGE.into(),
                    }),
                    ..FactoryProjectState::default()
                },
            )
        },
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(|| {
            vec![format!(
                "새 작업을 시작하지 않아요. {WORKER_REFUSAL_MESSAGE}"
            )]
        }),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::FactoryAutonomy,
        state: "budget-set",
        class: StateClass::Typical,
        build: budget_set,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(expected_budget_set),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::FactoryAutonomy,
        state: "budget-missing",
        class: StateClass::Blocked,
        build: budget_missing,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(expected_budget_missing),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::FactoryAutonomy,
        state: "post-merge-watch-failed",
        class: StateClass::Blocked,
        build: |fx| post_merge_watch_fixture(fx, true),
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(|| {
            vec![
                "병합 뒤 배포 감시".into(),
                "읽기 전용 · 웹에서 변경".into(),
                "배포 기록 없음".into(),
                "되돌리기 PR #42".into(),
                "이 병합을 그대로 되돌리는 내용입니다".into(),
                "!text:Paused: regression".into(),
            ]
        }),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::FactoryAutonomy,
        state: "post-merge-watch-hidden",
        class: StateClass::Typical,
        build: |fx| post_merge_watch_fixture(fx, false),
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(|| {
            vec![
                "!text:병합 뒤 배포 감시".into(),
                "!text:읽기 전용 · 웹에서 변경".into(),
                "!text:배포 기록 없음".into(),
                "!text:되돌리기 PR #42".into(),
                "!text:Paused: regression".into(),
            ]
        }),
        min_nodes: None,
    },
];

fn gallery_runtime() -> Arc<Runtime> {
    static RT: OnceLock<Arc<Runtime>> = OnceLock::new();
    Arc::clone(RT.get_or_init(|| Arc::new(Runtime::new().expect("gallery tokio runtime"))))
}

fn expected_budget_set() -> Vec<String> {
    vec![
        DAILY_BUDGET_LABEL_KO.to_string(),
        "오늘 사용 $12.50 / $25.00".to_string(),
        DAILY_BUDGET_SAVE_BUTTON_KO.to_string(),
        DAILY_BUDGET_HELPER_KO.to_string(),
    ]
}

fn expected_budget_missing() -> Vec<String> {
    vec![
        DAILY_BUDGET_LABEL_KO.to_string(),
        DAILY_BUDGET_SAVE_BUTTON_KO.to_string(),
        DAILY_BUDGET_HELPER_KO.to_string(),
        DAILY_BUDGET_GATE_HINT_KO.to_string(),
    ]
}

fn budget_set(fx: &mut FixtureCx) -> GalleryView {
    pane_view(
        fx,
        "assisted",
        Some(json!({
            "dailyBudgetUsd": 25.0,
            "trustedAuthors": ["alice"],
            "protectedPaths": ["secrets/**"],
            "intakeBatchLimit": 3
        })),
        Some(12.5),
        FactoryProjectState::default(),
    )
}

fn budget_missing(fx: &mut FixtureCx) -> GalleryView {
    pane_view(fx, "manual", None, None, FactoryProjectState::default())
}

fn post_merge_watch_fixture(fx: &mut FixtureCx, available: bool) -> GalleryView {
    let theme = fx.theme;
    let factory_stop = fx.app.new(|_| FactoryStopControl::new(|_| false));
    let pane = fx.app.new(|cx| {
        let mut pane = FactoryIncidentsPane::new(cx, gallery_runtime(), factory_stop);
        pane.set_theme(theme, cx);
        let mut caps = Capabilities::default();
        caps.items.insert(
            CapabilityId::FactoryRegressionWatch.id().to_string(),
            if available {
                CapabilityState::Available
            } else {
                CapabilityState::Unavailable {
                    reason: CapabilityUnavailableReason::Disabled,
                }
            },
        );
        pane.set_capabilities(Some(caps), cx);
        pane.set_context(
            None,
            Some("proj-demo".to_string()),
            Some("데모 프로젝트".to_string()),
            Some("software_factory"),
            cx,
        );
        let limits = json!({
            "dailyBudgetUsd": 25.0,
            "postMergeWatch": {
                "enabled": true,
                "environments": ["production"],
                "healthUrl": "https://example.com/healthz",
                "migrationPaths": []
            }
        });
        pane.sync_snapshot_autonomy(Some("software_factory"), Some(limits), cx);
        pane.seed_fixtures(
            Some(FactoryProjectState {
                project_id: "proj-demo".to_string(),
                loop_state: Some(FactoryLoopRecord {
                    project_id: "proj-demo".to_string(),
                    state: "paused".to_string(),
                    loop_data: json!({
                        "mode": "software_factory",
                        "pausedReason": "regression",
                        "spendToday": 4.25
                    }),
                    updated_at: "2026-12-27T00:00:00Z".to_string(),
                }),
                items: vec![FactoryItemRecord {
                    id: "item-950".to_string(),
                    stage: "watching".to_string(),
                    work_key: "issue:950".to_string(),
                    item: json!({
                        "title": "결제 웹훅 재시도 보강",
                        "postMerge": {
                            "result": "failed",
                            "source": "ci",
                            "since": "2026-12-27T00:00:00Z",
                            "until": "2026-12-27T02:00:00Z",
                            "humanReason": null,
                            "deploymentRecord": "none",
                            "revert": {
                                "number": 42,
                                "url": "https://github.com/org/repo/pull/42",
                                "check": "exact"
                            }
                        }
                    }),
                    created_at: "2026-12-27T00:00:00Z".to_string(),
                    updated_at: "2026-12-27T00:10:00Z".to_string(),
                }],
                ..FactoryProjectState::default()
            }),
            None,
            VISION_STARTER_TEMPLATE,
            None,
        );
        pane.set_tab(FactoryIncidentsTab::Factory, cx);
        pane
    });
    Box::new(move || {
        div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(pane.clone())
            .into_any_element()
    })
}

fn pane_view(
    fx: &mut FixtureCx,
    mode: &'static str,
    limits: Option<Value>,
    spend_today: Option<f64>,
    base: FactoryProjectState,
) -> GalleryView {
    let theme = fx.theme;
    let factory_stop = fx.app.new(|_| FactoryStopControl::new(|_| false));
    let pane = fx.app.new(|cx| {
        let mut pane = FactoryIncidentsPane::new(cx, gallery_runtime(), factory_stop);
        pane.set_theme(theme, cx);
        pane.set_context(
            None,
            Some("proj-demo".to_string()),
            Some("데모 프로젝트".to_string()),
            Some(mode),
            cx,
        );
        pane.sync_snapshot_autonomy(Some(mode), limits, cx);
        let mut loop_data = json!({ "mode": mode });
        if let Some(spend) = spend_today {
            loop_data["spendToday"] = json!(spend);
        }
        pane.seed_fixtures(
            Some(FactoryProjectState {
                project_id: "proj-demo".to_string(),
                loop_state: Some(FactoryLoopRecord {
                    project_id: "proj-demo".to_string(),
                    state: "idle".to_string(),
                    loop_data,
                    updated_at: "2026-12-06T00:00:00Z".to_string(),
                }),
                ..base
            }),
            None,
            VISION_STARTER_TEMPLATE,
            None,
        );
        pane.set_tab(FactoryIncidentsTab::Factory, cx);
        pane
    });
    Box::new(move || {
        div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(pane.clone())
            .into_any_element()
    })
}
