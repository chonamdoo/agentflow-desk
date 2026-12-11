#![forbid(unsafe_code)]
#![allow(dead_code, unused_imports)]

#[path = "../src/automations_pane.rs"]
mod automations_pane;
#[path = "../src/bot_avatars.rs"]
mod bot_avatars;
#[path = "../src/composer.rs"]
mod composer;
#[path = "../src/factory_incidents_pane.rs"]
mod factory_incidents_pane;
#[path = "../src/icons.rs"]
mod icons;
#[path = "../src/ime.rs"]
mod ime;
#[path = "../src/studios_think_pane.rs"]
mod studios_think_pane;
#[path = "../src/theme.rs"]
mod theme;
#[path = "../src/ui_components.rs"]
mod ui_components;
#[path = "../src/workbench_git_pane.rs"]
mod workbench_git_pane;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::sync::Arc;

use desk_protocol::types::{SessionGitStatusFile, SessionGitStatusResponse};
use desk_protocol::{
    AutomationRecord, AutomationRunRecord, FactoryItemRecord, FactoryLessonRecord,
    FactoryLoopRecord, FactoryProjectState, FactoryScorecard, GithubIssueRecord, GithubPrRecord,
    IncidentRecordEntry, IncidentsStoreResponse, ProjectAutomationSettings,
    ScorecardParticipantRow, StudioDeliverableRecord, StudioRecipeRecord, StudioRecord,
};
use gpui::{
    App, AppContext, Application, AvailableSpace, Bounds, Context, IntoElement, ParentElement,
    Pixels, Render, Styled, Window, WindowBounds, WindowOptions, canvas, div, point, px, size,
};
use serde_json::json;
use tokio::runtime::Runtime;

use crate::automations_pane::{AutomationsPane, AutomationsPaneCallbacks};
use crate::factory_incidents_pane::{FactoryIncidentsPane, FactoryIncidentsTab};
use crate::studios_think_pane::{StudiosThinkCallbacks, StudiosThinkPane, StudiosThinkTab};
use crate::theme::ThemeMode;
use crate::workbench_git_pane::{WorkbenchGitCallbacks, WorkbenchGitPane, WorkbenchSectionTab};

fn make_runtime() -> Arc<Runtime> {
    Arc::new(Runtime::new().expect("tokio runtime"))
}

fn measure_entity_box<V: Render + 'static>(
    entity: gpui::Entity<V>,
    width: f32,
    height: f32,
    window: &mut Window,
    cx: &mut App,
) -> Result<(Bounds<Pixels>, Vec<Bounds<Pixels>>), String> {
    let root_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
    let children_slot: Rc<RefCell<Vec<Bounds<Pixels>>>> = Rc::new(RefCell::new(Vec::new()));
    let root_cap = Rc::clone(&root_slot);
    let children_cap = Rc::clone(&children_slot);

    let mut wrapper = div()
        .w(px(width))
        .h(px(height))
        .overflow_hidden()
        .on_children_prepainted(move |children, _, _| {
            if let Some(first) = children.first().copied() {
                *root_cap.borrow_mut() = Some(first);
            }
            children_cap.borrow_mut().extend(children);
        })
        .child(entity)
        .into_any_element();

    let available = size(
        AvailableSpace::Definite(px(width)),
        AvailableSpace::Definite(px(height)),
    );
    wrapper.prepaint_as_root(point(px(0.0), px(0.0)), available, window, cx);

    let root = root_slot
        .borrow()
        .ok_or_else(|| "root bounds were not captured".to_string())?;
    let children = children_slot.borrow().clone();
    Ok((root, children))
}

fn verify_bounds(
    surface: &str,
    theme: ThemeMode,
    width: f32,
    height: f32,
    root: Bounds<Pixels>,
    children: &[Bounds<Pixels>],
    failures: &mut Vec<String>,
) {
    let rw = f32::from(root.size.width);
    let rh = f32::from(root.size.height);
    println!(
        "MEASURED {surface}/{theme:?}@{width:.0}x{height:.0} -> root={rw:.1}x{rh:.1} children={}",
        children.len()
    );
    if rw > width + 0.5 || rh > height + 0.5 {
        failures.push(format!(
            "{surface}/{:?}@{width}x{height}: root overflowed ({rw:.1}x{rh:.1})",
            theme
        ));
    }
    if rw < width * 0.9 || rh < height * 0.9 {
        failures.push(format!(
            "{surface}/{:?}@{width}x{height}: root collapsed ({rw:.1}x{rh:.1})",
            theme
        ));
    }
    for (ix, child) in children.iter().enumerate() {
        let cr = f32::from(child.right());
        let cl = f32::from(child.left());
        let cb = f32::from(child.bottom());
        if cr > width + 0.5 || cl < -0.5 {
            failures.push(format!(
                "{surface}/{:?}@{width}x{height}: child[{ix}] horizontal overflow (left={cl:.1}, right={cr:.1}, max={width:.1})",
                theme
            ));
        }
        if cb > height + 0.5 {
            failures.push(format!(
                "{surface}/{:?}@{width}x{height}: child[{ix}] vertical overflow (bottom={cb:.1}, max={height:.1})",
                theme
            ));
        }
    }
}

fn run_all_checks(window: &mut Window, cx: &mut App) -> Vec<String> {
    let mut failures = Vec::new();
    let rt = make_runtime();
    let viewports = [(900.0_f32, 640.0_f32), (1024.0, 700.0), (1280.0, 800.0)];
    let themes = [ThemeMode::Dark, ThemeMode::Light];

    let auto_pane = cx.new(|cx| {
        let mut p = AutomationsPane::new(
            cx,
            Arc::clone(&rt),
            AutomationsPaneCallbacks {
                on_open_schedule: Arc::new(|| {}),
                on_open_session: Arc::new(|_| {}),
            },
        );
        p.seed_fixtures(
            vec![AutomationRecord {
                id: "auto-1".to_string(),
                name: "야간 회귀 테스트 및 PR 점검 자동화 아주 긴 이름 확인용".to_string(),
                description: Some("매일 밤 저장소를 검사하고 요약을 남깁니다.".to_string()),
                enabled: true,
                source: "user".to_string(),
                template_id: None,
                trigger: json!({ "type": "cron", "cron": "0 2 * * *" }),
                action: json!({ "type": "prompt", "prompt": "check" }),
                target: json!({ "projectId": "p1" }),
                guards: json!({}),
                work_key: None,
                created_by: None,
                approved_autonomy: None,
                created_at: "2026-11-30T00:00:00Z".to_string(),
                updated_at: "2026-11-30T00:00:00Z".to_string(),
            }],
            vec![AutomationRunRecord {
                id: "run-1".to_string(),
                automation_id: "auto-1".to_string(),
                project_id: Some("p1".to_string()),
                status: "queued".to_string(),
                triggered_by: "manual".to_string(),
                started_by: json!({}),
                purpose: "야간 회귀 테스트".to_string(),
                work_key: "auto-1".to_string(),
                scope: json!({}),
                progress: None,
                skip_reason: None,
                session_id: Some("sess-1".to_string()),
                issue_number: None,
                started_at: "2026-11-30T00:00:00Z".to_string(),
                finished_at: None,
                error: None,
            }],
            Some(ProjectAutomationSettings {
                project_id: "p1".to_string(),
                enabled: true,
            }),
        );
        p
    });

    let factory_stop = cx.new(|_| ui_components::factory_stop::FactoryStopControl::new(|_| false));
    let fi_pane = cx.new(|cx| {
        let mut p = FactoryIncidentsPane::new(cx, Arc::clone(&rt), factory_stop);
        let mut drafts = BTreeMap::new();
        drafts.insert(
            "inc-1".to_string(),
            IncidentRecordEntry {
                id: "inc-1".to_string(),
                action: "report".to_string(),
                updated_at: "2026-11-30T00:00:00Z".to_string(),
                data: json!({ "summary": "긴 한국어 장애 요약 텍스트 오버플로 점검" }),
            },
        );
        p.seed_fixtures(
            Some(FactoryProjectState {
                project_id: "p1".to_string(),
                loop_state: Some(FactoryLoopRecord {
                    project_id: "p1".to_string(),
                    state: "running".to_string(),
                    loop_data: json!({ "mode": "software_factory" }),
                    updated_at: "2026-11-30T00:00:00Z".to_string(),
                }),
                items: vec![FactoryItemRecord {
                    id: "item-1".to_string(),
                    stage: "building".to_string(),
                    work_key: "issue:42".to_string(),
                    item: json!({
                        "title": "긴 팩토리 작업 항목 제목 오버플로 검증",
                        "specApproval": { "state": "pending" }
                    }),
                    created_at: "2026-11-30T00:00:00Z".to_string(),
                    updated_at: "2026-11-30T00:00:00Z".to_string(),
                }],
                held: Vec::new(),
                digests: Vec::new(),
                lessons: vec![FactoryLessonRecord {
                    id: "l1".to_string(),
                    key: "build-timeout".to_string(),
                    lesson: json!({ "summary": "타임아웃 임계치 점검 필요" }),
                    last_seen_at: "2026-11-30T00:00:00Z".to_string(),
                }],
                start_throttle: None,
                worker: None,
            }),
            Some(FactoryScorecard {
                project_id: "p1".to_string(),
                days: 30,
                since: "2026-10-31T00:00:00Z".to_string(),
                finished: 5,
                merged: 4,
                failed: 1,
                first_pass: 3,
                revise_rounds: 2,
                reverted: 0,
                spot_checked: 2,
                spot_problems: 0,
                cost_usd: 1.42,
                builders: vec![ScorecardParticipantRow {
                    key: "claude".to_string(),
                    finished: 5,
                    merged: 4,
                    failed: 1,
                }],
                reviewers: Vec::new(),
                stage_durations: Vec::new(),
            }),
            "# Goals\n- Reliable desktop ops\n# Protected areas\n- `server-rs/**`",
            Some(IncidentsStoreResponse {
                incidents: Vec::new(),
                drafts,
            }),
        );
        p
    });

    let st_pane = cx.new(|cx| {
        let mut p = StudiosThinkPane::new(
            cx,
            Arc::clone(&rt),
            StudiosThinkCallbacks {
                on_open_session: Arc::new(|_| {}),
            },
        );
        p.seed_fixtures(
            vec![StudioRecord {
                id: "s1".to_string(),
                name: "제품 리서치 스튜디오".to_string(),
                category: Some("research_ops".to_string()),
                description: None,
                tags: Vec::new(),
                sessions: Vec::new(),
                deliverables: Vec::new(),
                created_at: "2026-11-30T00:00:00Z".to_string(),
                updated_at: "2026-11-30T00:00:00Z".to_string(),
            }],
            vec![StudioDeliverableRecord {
                artifact_id: "a1".to_string(),
                id: "a1".to_string(),
                studio_id: "s1".to_string(),
                title: Some("사용자 인터뷰 요약.md".to_string()),
                filename: Some("summary.md".to_string()),
                kind: Some("deliverable".to_string()),
                sha256: None,
                verification_status: "pending".to_string(),
                sign_off: None,
                created_at: "2026-11-30T00:00:00Z".to_string(),
                updated_at: "2026-11-30T00:00:00Z".to_string(),
            }],
            vec![StudioRecipeRecord {
                recipe_id: "r1".to_string(),
                name: Some("경쟁 분석 레시피".to_string()),
                title: Some("주간 시장 브리프 레시피".to_string()),
                category: Some("research_ops".to_string()),
                description: None,
                cloned_from: None,
                created_at: "2026-11-30T00:00:00Z".to_string(),
                updated_at: "2026-11-30T00:00:00Z".to_string(),
            }],
            vec![StudioDeliverableRecord {
                artifact_id: "v1".to_string(),
                id: "v1".to_string(),
                studio_id: "s1".to_string(),
                title: Some("최종 산출물 보고서.pdf".to_string()),
                filename: None,
                kind: None,
                sha256: None,
                verification_status: "signed_off".to_string(),
                sign_off: None,
                created_at: "2026-11-30T00:00:00Z".to_string(),
                updated_at: "2026-11-30T00:00:00Z".to_string(),
            }],
        );
        p
    });

    let wb_pane = cx.new(|cx| {
        let mut p = WorkbenchGitPane::new(cx, Arc::clone(&rt), WorkbenchGitCallbacks::default());
        p.seed_fixtures(
            Some(SessionGitStatusResponse {
                branch: Some("feat/ops-workbench".to_string()),
                base_branch: Some("main".to_string()),
                ahead: 2,
                behind: 0,
                files: vec![SessionGitStatusFile {
                    path: "crates/desk-gpui/src/main.rs".to_string(),
                    status: "M".to_string(),
                }],
            }),
            vec![GithubIssueRecord {
                project_id: "p1".to_string(),
                number: 101,
                title: "GPUI 운영 워크벤치 레이아웃 실측 점검".to_string(),
                state: "open".to_string(),
                url: "https://github.com/local/p1/issues/101".to_string(),
                labels: json!([]),
                author: Some("namdoo".to_string()),
                body: None,
                comments: 0,
                updated_at: "2026-11-30T00:00:00Z".to_string(),
            }],
            vec![GithubPrRecord {
                id: Some("p1:42".to_string()),
                project_id: "p1".to_string(),
                number: 42,
                title: "Add P4 ops & workbench GPUI panes".to_string(),
                state: "open".to_string(),
                url: "https://github.com/local/p1/pull/42".to_string(),
                head_branch: "feat/ops-workbench".to_string(),
                base_branch: "main".to_string(),
                head_sha: Some("abc123def".to_string()),
                checks: None,
                session_id: Some("sess-1".to_string()),
                author: Some("namdoo".to_string()),
                review_decision: "APPROVED".to_string(),
                mergeable: "MERGEABLE".to_string(),
                updated_at: "2026-11-30T00:00:00Z".to_string(),
            }],
            &["$ cargo test --workspace", "test result: ok."],
        );
        p
    });

    for theme in themes {
        auto_pane.update(cx, |p, cx| p.set_theme(theme, cx));
        fi_pane.update(cx, |p, cx| p.set_theme(theme, cx));
        st_pane.update(cx, |p, cx| p.set_theme(theme, cx));
        wb_pane.update(cx, |p, cx| p.set_theme(theme, cx));

        for (w, h) in viewports {
            if let Ok((r, c)) = measure_entity_box(auto_pane.clone(), w, h, window, cx) {
                verify_bounds("automations", theme, w, h, r, &c, &mut failures);
            } else {
                failures.push(format!("automations/{theme:?}@{w}x{h}: failed to capture"));
            }

            for tab in FactoryIncidentsTab::ALL {
                fi_pane.update(cx, |p, cx| p.set_tab(tab, cx));
                if let Ok((r, c)) = measure_entity_box(fi_pane.clone(), w, h, window, cx) {
                    verify_bounds("factory_incidents", theme, w, h, r, &c, &mut failures);
                } else {
                    failures.push(format!(
                        "factory_incidents/{tab:?}/{theme:?}@{w}x{h}: failed"
                    ));
                }
            }

            for tab in StudiosThinkTab::ALL {
                st_pane.update(cx, |p, cx| p.set_tab(tab, cx));
                if let Ok((r, c)) = measure_entity_box(st_pane.clone(), w, h, window, cx) {
                    verify_bounds("studios_think", theme, w, h, r, &c, &mut failures);
                } else {
                    failures.push(format!("studios_think/{tab:?}/{theme:?}@{w}x{h}: failed"));
                }
            }

            for tab in WorkbenchSectionTab::ALL {
                wb_pane.update(cx, |p, cx| p.set_tab(tab, cx));
                if let Ok((r, c)) = measure_entity_box(wb_pane.clone(), 380.0, h - 52.0, window, cx)
                {
                    verify_bounds(
                        "workbench_drawer",
                        theme,
                        380.0,
                        h - 52.0,
                        r,
                        &c,
                        &mut failures,
                    );
                } else {
                    failures.push(format!(
                        "workbench_drawer/{tab:?}/{theme:?}@380x{h}: failed"
                    ));
                }
            }
        }
    }

    failures
}

struct ProbeRoot;

impl Render for ProbeRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        canvas(
            |_bounds, window, cx| {
                let outcome = catch_unwind(AssertUnwindSafe(|| run_all_checks(window, cx)));
                match outcome {
                    Ok(failures) if failures.is_empty() => {
                        println!(
                            "ops_workbench_layout: all CoreText/Taffy checks passed across 900x640, 1024x700, 1280x800 (Dark + Light)"
                        );
                        std::process::exit(0);
                    }
                    Ok(failures) => {
                        for failure in &failures {
                            eprintln!("FAIL: {failure}");
                        }
                        std::process::exit(1);
                    }
                    Err(_) => {
                        eprintln!("FAIL: unexpected panic during ops_workbench_layout");
                        std::process::exit(1);
                    }
                }
            },
            |_, _, _, _| {},
        )
        .size_full()
    }
}

fn main() {
    Application::new().run(|cx: &mut App| {
        let win_bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(1280.0), px(800.0)));
        if let Err(err) = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(win_bounds)),
                show: false,
                focus: false,
                ..Default::default()
            },
            |_, cx| cx.new(|_| ProbeRoot),
        ) {
            eprintln!("FAIL: failed to open hidden layout window: {err}");
            std::process::exit(1);
        }
    });
}
