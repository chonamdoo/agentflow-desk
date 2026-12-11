#![forbid(unsafe_code)]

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
#[path = "../src/theme.rs"]
mod theme;
#[path = "../src/ui_components.rs"]
mod ui_components;

use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::sync::Arc;

use desk_protocol::{FactoryLoopRecord, FactoryProjectState, FactoryWorkerStatus};
use gpui::{
    AnyElement, App, AppContext, Application, AvailableSpace, Bounds, Context, IntoElement,
    ParentElement, Pixels, Render, Styled, Window, WindowBounds, WindowOptions, canvas, div, point,
    px, size,
};
use serde_json::json;
use tokio::runtime::Runtime;

use crate::factory_incidents_pane::{
    FACTORY_WORKER_DETACHED_KO, FactoryIncidentsPane, FactoryIncidentsTab,
    factory_control_success_ko, factory_worker_status_line_ko,
};
use crate::theme::{ThemeMode, ThemePalette, space, type_scale};
use crate::ui_components::factory_stop::FactoryStopControl;

fn px_f(v: Pixels) -> f32 {
    f32::from(v)
}

fn measure_outer(
    element: AnyElement,
    width: f32,
    window: &mut Window,
    cx: &mut App,
) -> Bounds<Pixels> {
    let outer_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
    let outer_cap = Rc::clone(&outer_slot);
    let mut root = div()
        .w(px(width))
        .on_children_prepainted(move |children, _, _| {
            *outer_cap.borrow_mut() = children.first().copied();
        })
        .child(element)
        .into_any_element();
    root.prepaint_as_root(
        point(px(0.0), px(0.0)),
        size(
            AvailableSpace::Definite(px(width)),
            AvailableSpace::MinContent,
        ),
        window,
        cx,
    );
    outer_slot.borrow().expect("outer bounds captured")
}

fn measure_direct_children(
    container: gpui::Div,
    width: f32,
    window: &mut Window,
    cx: &mut App,
) -> (Bounds<Pixels>, Vec<Bounds<Pixels>>) {
    let direct_slot: Rc<RefCell<Vec<Bounds<Pixels>>>> = Rc::new(RefCell::new(Vec::new()));
    let direct_cap = Rc::clone(&direct_slot);
    let observed = container.on_children_prepainted(move |children, _, _| {
        *direct_cap.borrow_mut() = children;
    });
    let outer = measure_outer(observed.into_any_element(), width, window, cx);
    let children = direct_slot.borrow().clone();
    (outer, children)
}

fn state_with_worker(worker: Option<FactoryWorkerStatus>) -> FactoryProjectState {
    FactoryProjectState {
        project_id: "p1".to_string(),
        worker,
        ..FactoryProjectState::default()
    }
}

fn protocol_checks(failures: &mut Vec<String>) {
    let detached: FactoryProjectState = serde_json::from_value(json!({
        "projectId": "p1",
        "loop": null,
        "items": [],
        "held": [],
        "digests": [],
        "lessons": [],
        "worker": { "attached": false, "reason": "no_autonomous_worker_attached" }
    }))
    .expect("parse detached factory state");
    let expected = FactoryWorkerStatus {
        attached: false,
        reason: "no_autonomous_worker_attached".to_string(),
    };
    if detached.worker.as_ref() != Some(&expected) {
        failures.push(format!("worker field not parsed: {:?}", detached.worker));
    }
    if factory_worker_status_line_ko(detached.worker.as_ref()) != Some(FACTORY_WORKER_DETACHED_KO) {
        failures.push("detached worker did not map to the not-attached line".to_string());
    }

    let legacy: FactoryProjectState =
        serde_json::from_value(json!({ "projectId": "p1", "items": [] }))
            .expect("parse factory state without worker");
    if legacy.worker.is_some() || factory_worker_status_line_ko(legacy.worker.as_ref()).is_some() {
        failures.push("missing worker field must not show the not-attached line".to_string());
    }

    let attached = FactoryWorkerStatus {
        attached: true,
        reason: String::new(),
    };
    if factory_worker_status_line_ko(Some(&attached)).is_some() {
        failures.push("attached worker must not show the not-attached line".to_string());
    }
}

fn layout_checks(window: &mut Window, cx: &mut App, failures: &mut Vec<String>) {
    let rt = Arc::new(Runtime::new().expect("tokio runtime"));
    let factory_stop = cx.new(|_| FactoryStopControl::new(|_| true));
    let pane = cx.new(|cx| FactoryIncidentsPane::new(cx, Arc::clone(&rt), factory_stop.clone()));
    pane.update(cx, |p, cx| p.set_tab(FactoryIncidentsTab::Factory, cx));
    let detached = FactoryWorkerStatus {
        attached: false,
        reason: "no_autonomous_worker_attached".to_string(),
    };
    for reason in ["cost_unknown", "cost_read_failed"] {
        let state = serde_json::from_value(json!({
            "projectId": "p1", "loop": { "projectId": "p1", "loop": { "spendToday": 22.5 } },
            "startThrottle": { "reason": reason, "detail": null }
        }))
        .expect("factory response");
        pane.update(cx, |p, _| p.seed_fixtures(Some(state), None, "", None));
        assert_eq!(
            pane.read(cx).spend_today_summary_ko().as_deref(),
            Some("오늘 사용 · 비용 미확인")
        );
        assert_eq!(pane.read(cx).spend_today_usd(), None);
    }
    let line_h = type_scale::LH_XS2;
    let card_gap = space::S3U;

    for theme in [ThemeMode::Dark, ThemeMode::Light] {
        let palette = ThemePalette::for_mode(theme);
        for width in [420.0_f32, 920.0] {
            pane.update(cx, |p, _| {
                p.seed_fixtures(Some(state_with_worker(None)), None, "", None)
            });
            if pane
                .read(cx)
                .render_factory_worker_status(palette)
                .is_some()
            {
                failures.push(format!(
                    "worker line shown without worker field ({theme:?}@{width:.0})"
                ));
            }
            let before_div = pane.update(cx, |p, cx| p.render_factory_tab(window, palette, cx));
            let (before_outer, before_children) =
                measure_direct_children(before_div, width, window, cx);

            pane.update(cx, |p, _| {
                p.seed_fixtures(
                    Some(state_with_worker(Some(detached.clone()))),
                    None,
                    "",
                    None,
                )
            });
            let Some(line) = pane.read(cx).render_factory_worker_status(palette) else {
                failures.push(format!(
                    "worker line missing for detached worker ({theme:?}@{width:.0})"
                ));
                continue;
            };
            let line_outer = measure_outer(line.into_any_element(), width, window, cx);
            let after_div = pane.update(cx, |p, cx| p.render_factory_tab(window, palette, cx));
            let (after_outer, after_children) =
                measure_direct_children(after_div, width, window, cx);

            let line_w = px_f(line_outer.size.width);
            let line_height = px_f(line_outer.size.height);
            if (line_height - line_h).abs() > 0.5 {
                failures.push(format!(
                    "worker line height {line_height:.1} != one LH_XS2 row {line_h:.1} ({theme:?}@{width:.0})"
                ));
            }
            if px_f(line_outer.left()) < -0.5 || px_f(line_outer.right()) > width + 0.5 {
                failures.push(format!(
                    "worker line overflow left={:.1} right={:.1} max={width:.1}",
                    px_f(line_outer.left()),
                    px_f(line_outer.right())
                ));
            }
            if before_children.len() != after_children.len() {
                failures.push(format!(
                    "factory tab section count changed {} -> {}",
                    before_children.len(),
                    after_children.len()
                ));
            }
            let delta = px_f(after_outer.size.height) - px_f(before_outer.size.height);
            let expected_delta = line_height + card_gap;
            if (delta - expected_delta).abs() > 0.5 {
                failures.push(format!(
                    "factory tab grew by {delta:.1}, expected line {line_height:.1} + gap {card_gap:.1} ({theme:?}@{width:.0})"
                ));
            }
            for (ix, child) in after_children.iter().enumerate() {
                if px_f(child.left()) < -0.5 || px_f(child.right()) > width + 0.5 {
                    failures.push(format!(
                        "factory section[{ix}] overflow with worker line ({theme:?}@{width:.0})"
                    ));
                }
            }
            println!(
                "MEASURED factory_worker_status/{theme:?}@{width:.0} | line={line_w:.1}x{line_height:.1} tab_before={:.1}x{:.1} tab_after={:.1}x{:.1} delta={delta:.1}",
                px_f(before_outer.size.width),
                px_f(before_outer.size.height),
                px_f(after_outer.size.width),
                px_f(after_outer.size.height),
            );
        }
    }
}

fn control_message_checks(failures: &mut Vec<String>) {
    let cases = [
        (
            "factory/tick",
            json!({
                "ok": true,
                "projectId": "p1",
                "state": "idle",
                "action": "tick",
                "executed": false,
                "reason": "no_autonomous_worker_attached",
                "worker": { "attached": false, "reason": "no_autonomous_worker_attached" },
                "loop": { "executed": false, "reason": "no_autonomous_worker_attached" },
                "updatedAt": "2026-12-05T00:00:00Z"
            }),
            "작업자가 연결되지 않아 다음 단계를 실행하지 않았습니다.",
        ),
        (
            "factory/scout",
            json!({
                "ok": true,
                "projectId": "p1",
                "state": "idle",
                "action": "scout",
                "executed": false,
                "reason": "github_repo_not_configured",
                "loop": { "executed": false, "reason": "github_repo_not_configured" },
                "updatedAt": "2026-12-05T00:00:00Z"
            }),
            "GitHub 저장소가 연결되지 않아 할 일을 찾지 못했습니다.",
        ),
        (
            "factory/scout",
            json!({
                "ok": true,
                "projectId": "p1",
                "state": "idle",
                "action": "scout",
                "executed": false,
                "reason": "gh_unauthenticated",
                "loop": { "executed": false, "reason": "gh_unauthenticated" },
                "updatedAt": "2026-12-05T00:00:00Z"
            }),
            "GitHub 인증이 필요해 실행하지 못했습니다.",
        ),
        (
            "factory/scout",
            json!({
                "ok": true,
                "projectId": "p1",
                "state": "idle",
                "action": "scout",
                "executed": false,
                "reason": "",
                "loop": { "executed": false, "reason": "" },
                "updatedAt": "2026-12-05T00:00:00Z"
            }),
            "새로운 할 일을 찾지 못했습니다.",
        ),
        (
            "factory/scout",
            json!({
                "projectId": "p1",
                "state": "building",
                "loop": {
                    "executed": true,
                    "intakenQueued": 2,
                    "intakenIgnored": 1,
                    "queuedCount": 1
                }
            }),
            "할 일 찾기를 실행했습니다 (가져옴 3건 · 대기 1건).",
        ),
        (
            "factory/tick",
            json!({ "projectId": "p1", "state": "idle", "loop": { "executed": true } }),
            "다음 단계를 실행했습니다.",
        ),
        (
            "factory/tick",
            json!({
                "projectId": "p1",
                "state": "building",
                "loop": { "executed": true, "executedCount": 2, "queuedCount": 1 }
            }),
            "다음 단계를 실행했습니다 (실행 2건 · 대기 1건).",
        ),
        (
            "factory/resume",
            json!({ "projectId": "p1", "state": "idle", "loop": { "executed": false } }),
            "자동 실행을 다시 시작했습니다.",
        ),
    ];
    for (action, body, expected) in cases {
        let record: FactoryLoopRecord =
            serde_json::from_value(body).expect("parse factory control response");
        let message = factory_control_success_ko(action, &record);
        if message != expected {
            failures.push(format!(
                "{action} control message {message:?} != {expected:?}"
            ));
        }
    }
}

fn run_checks(window: &mut Window, cx: &mut App) -> Vec<String> {
    let mut failures = Vec::new();
    protocol_checks(&mut failures);
    control_message_checks(&mut failures);
    layout_checks(window, cx, &mut failures);
    failures
}

struct ProbeRoot;

impl Render for ProbeRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        canvas(
            |_bounds, window, cx| {
                let outcome = catch_unwind(AssertUnwindSafe(|| run_checks(window, cx)));
                match outcome {
                    Ok(failures) if failures.is_empty() => {
                        println!("factory_worker_status: protocol parse and layout checks passed");
                        std::process::exit(0);
                    }
                    Ok(failures) => {
                        for f in &failures {
                            eprintln!("FAIL: {f}");
                        }
                        std::process::exit(1);
                    }
                    Err(_) => {
                        eprintln!("FAIL: unexpected panic in factory_worker_status");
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
