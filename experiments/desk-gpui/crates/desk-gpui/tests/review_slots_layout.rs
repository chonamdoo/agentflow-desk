use crate::features::workflows::review_slots_panel;
use crate::theme;

use std::cell::RefCell;
use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::sync::Arc;

use desk_protocol::{
    AfBoardRunReview, AfBoardRunReviewSlot, AfReviewDeclaredConfig, AfReviewDeclaredSlot,
    AfReviewModelOption, AfReviewStatusResponse, AfReviewUnit,
};
use gpui::{
    App, AppContext, Application, AvailableSpace, Bounds, Context, IntoElement, ParentElement,
    Pixels, Render, Styled, Window, WindowBounds, WindowOptions, canvas, div, point, px, size,
};

use review_slots_panel::{
    ReviewPanelCallbacks, ReviewSlotsState, render_preflight_banner, render_review_panel,
    render_run_reviewers,
};
use theme::{ThemeMode, ThemePalette};

fn build_status(supports: bool, usable_count: usize, floor: &str) -> AfReviewStatusResponse {
    let mut available_models = HashMap::new();
    available_models.insert(
        "claude".to_string(),
        vec![AfReviewModelOption {
            id: "claude-opus-5-5".to_string(),
            label: Some("Opus".to_string()),
            efforts: vec!["medium".to_string(), "high".to_string()],
            default_effort: Some("high".to_string()),
        }],
    );
    available_models.insert(
        "codex".to_string(),
        vec![AfReviewModelOption {
            id: "gpt-5.4".to_string(),
            label: Some("GPT 5.4".to_string()),
            efforts: vec!["medium".to_string(), "high".to_string()],
            default_effort: Some("high".to_string()),
        }],
    );
    let mut supports_effort = HashMap::new();
    supports_effort.insert("claude".to_string(), true);
    supports_effort.insert("codex".to_string(), true);
    supports_effort.insert("gemini".to_string(), false);
    AfReviewStatusResponse {
        project_id: "proj-layout".to_string(),
        supports_review_config: supports,
        supports_policy_config: false,
        degraded_reason: (!supports).then(|| "af_upgrade_required".to_string()),
        kit_capabilities: if supports {
            vec!["afdesk/6".to_string()]
        } else {
            vec![]
        },
        profile: Some("2".to_string()),
        backend: Some("local".to_string()),
        floor: floor.to_string(),
        required: if floor == "single" { 1 } else { 2 },
        usable_count,
        legacy_max_slot_cap: Some(2),
        runner_max_parallel_cap: Some(usable_count.clamp(1, 2)),
        max_parallel_cap: usable_count.clamp(1, 2),
        recommended_max_parallel: if usable_count >= 2 { 2 } else { 1 },
        effective_max_parallel: Some(if usable_count >= 2 { 2 } else { 1 }),
        independent_provider_count: Some(usable_count.min(2)),
        min_rounds_cap: Some(1),
        max_rounds_cap: Some(3),
        drift: if usable_count < 2 && floor != "single" {
            "fewer".to_string()
        } else {
            "none".to_string()
        },
        revision: None,
        policy: None,
        has_extended_policy: false,
        policy_parse_error: None,
        stack_policies: Vec::new(),
        stack_conflict: false,
        declared: AfReviewDeclaredConfig {
            slots: vec![
                AfReviewDeclaredSlot {
                    provider: "claude".to_string(),
                    model: Some("claude-opus-5-5".to_string()),
                    effort: Some("high".to_string()),
                },
                AfReviewDeclaredSlot {
                    provider: "codex".to_string(),
                    model: None,
                    effort: None,
                },
            ],
            max_parallel: if usable_count >= 2 { 2 } else { 1 },
        },
        units: vec![
            AfReviewUnit {
                provider: "claude".to_string(),
                pinned: true,
                version: Some("1".to_string()),
                launcher: Some("claude".to_string()),
                credential: "oauth".to_string(),
                logged_in: Some(usable_count >= 1),
                login_expires_at: None,
                disabled: false,
                usable: usable_count >= 1,
                reason: (usable_count == 0).then(|| "not_logged_in".to_string()),
                supports_effort: true,
                account_count: usize::from(usable_count >= 1),
                account_labels: if usable_count >= 1 {
                    vec!["work".into()]
                } else {
                    vec![]
                },
                account_ids: None,
            },
            AfReviewUnit {
                provider: "codex".to_string(),
                pinned: true,
                version: Some("1".to_string()),
                launcher: Some("codex".to_string()),
                credential: "oauth".to_string(),
                logged_in: Some(usable_count >= 2),
                login_expires_at: None,
                disabled: false,
                usable: usable_count >= 2,
                reason: (usable_count < 2).then(|| "not_logged_in".to_string()),
                supports_effort: true,
                account_count: usize::from(usable_count >= 2),
                account_labels: vec![],
                account_ids: None,
            },
        ],
        available_models,
        supports_effort,
        checked_at: "2026-12-08T00:00:00Z".to_string(),
    }
}

fn measure_box(
    element: gpui::AnyElement,
    width: f32,
    height: f32,
    window: &mut Window,
    cx: &mut App,
) -> Bounds<Pixels> {
    let slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
    let slot_cb = Rc::clone(&slot);
    let mut wrapped = div()
        .w(px(width))
        .on_children_prepainted(move |children, _, _| {
            if let Some(first) = children.first().copied() {
                *slot_cb.borrow_mut() = Some(first);
            }
        })
        .child(element)
        .into_any_element();
    wrapped.prepaint_as_root(
        point(px(0.0), px(0.0)),
        size(
            AvailableSpace::Definite(px(width)),
            AvailableSpace::Definite(px(height)),
        ),
        window,
        cx,
    );
    slot.borrow().expect("measured bounds missing")
}

struct PanelHost {
    state: ReviewSlotsState,
    palette: &'static ThemePalette,
    callbacks: ReviewPanelCallbacks,
}

impl Render for PanelHost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        render_review_panel(
            &self.state,
            (1, "proj-layout".to_string()),
            Some(&self.callbacks),
            self.palette,
            cx,
            |this| &mut this.state,
            |_| true,
        )
    }
}

fn measure_all(window: &mut Window, cx: &mut App) -> Result<usize, String> {
    let mut checks = 0usize;
    let callbacks = ReviewPanelCallbacks {
        on_refresh: Arc::new(|_, _| {}),
        on_save_config: Arc::new(|_, _| {}),
        on_set_floor: Arc::new(|_, _| {}),
    };
    let cases = [
        ("unsupported", false, 0usize, "2"),
        ("usable_0", true, 0usize, "2"),
        ("usable_1_drift", true, 1usize, "2"),
        ("usable_1_single", true, 1usize, "single"),
        ("usable_2_parallel", true, 2usize, "2"),
    ];

    for theme_mode in [ThemeMode::Dark, ThemeMode::Light] {
        let palette = ThemePalette::for_mode(theme_mode);
        for (name, supports, usable, floor) in cases {
            let status = build_status(supports, usable, floor);
            let host = cx.new(|_| {
                let mut st = ReviewSlotsState::default();
                st.apply_status_result(Ok(status.clone()));
                if name == "usable_1_drift" {
                    st.request_floor_toggle();
                }
                PanelHost {
                    state: st,
                    palette,
                    callbacks: callbacks.clone(),
                }
            });
            for width in [340.0_f32, 540.0] {
                let b = measure_box(host.clone().into_any_element(), width, 600.0, window, cx);
                let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
                if w <= 10.0 || h <= 10.0 || w > width + 0.5 {
                    return Err(format!("panel[{name}/{theme_mode:?}]@{width}: w={w} h={h}"));
                }
                checks += 1;
            }
            let pf_el = render_preflight_banner(Some(&status), None, palette).expect("banner");
            let pfb = measure_box(pf_el, 440.0, 120.0, window, cx);
            if f32::from(pfb.size.height) <= 10.0 || f32::from(pfb.size.width) > 440.5 {
                return Err(format!("preflight[{name}/{theme_mode:?}] overflow"));
            }
            checks += 1;
        }

        let single_review = AfBoardRunReview {
            floor: Some("single".to_string()),
            required: Some(1),
            max_parallel: Some(1),
            independence: Some("single".to_string()),
            slots: vec![AfBoardRunReviewSlot {
                reviewer: "claude".to_string(),
                model_requested: Some("claude-opus-5-5".to_string()),
                model_observed: Some("claude-opus-5-5".to_string()),
                effort: Some("high".to_string()),
                verdict: Some("approve".to_string()),
                seq: Some(7),
            }],
        };
        for row_w in [260.0_f32, 380.0] {
            let el = render_run_reviewers(Some(&single_review), palette).expect("run reviewers");
            let b = measure_box(el, row_w, 120.0, window, cx);
            if f32::from(b.size.height) <= 10.0 || f32::from(b.size.width) > row_w + 0.5 {
                return Err(format!("run_reviewers[{theme_mode:?}]@{row_w} overflow"));
            }
            checks += 1;
        }
    }
    Ok(checks)
}

fn run_state_unit_checks() {
    let mut state = ReviewSlotsState::default();
    state.apply_status_result(Ok(build_status(true, 1, "2")));
    assert_eq!(state.max_parallel, 1);
    assert!(state.set_max_parallel(2).is_none());
    assert!(state.cycle_slot_effort("gemini", true).is_none());

    state.apply_status_result(Ok(build_status(true, 2, "2")));
    assert_eq!(state.max_parallel, 2);
    assert!(state.stage_summary_ko().is_some());
    let model_req = state
        .cycle_slot_model("claude")
        .expect("cycle back to default");
    assert_eq!(model_req.slots[0].model, None);
    let model_req_2 = state.cycle_slot_model("claude").expect("cycle to opus");
    assert_eq!(
        model_req_2.slots[0].model.as_deref(),
        Some("claude-opus-5-5")
    );
    let eff_req = state.cycle_slot_effort("claude", true).expect("effort req");
    assert_eq!(eff_req.slots[0].effort.as_deref(), Some("medium"));

    state.request_floor_toggle();
    assert_eq!(state.pending_floor_confirm.as_deref(), Some("single"));
    let floor_req = state.confirm_floor_change().expect("confirmed floor req");
    assert!(floor_req.confirm);
    assert_eq!(floor_req.floor, "single");
    state.apply_mutation_result(Ok(desk_protocol::AfReviewMutationResponse {
        ok: true,
        status: build_status(true, 1, "single"),
    }));
    assert!(state.stage_summary_ko().is_some());
}

struct ProbeRoot;

impl Render for ProbeRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        canvas(
            move |_, window, cx| match catch_unwind(AssertUnwindSafe(|| measure_all(window, cx))) {
                Ok(Ok(checks)) => {
                    println!("review_slots_layout: {checks} CoreText/Taffy checks passed");
                    std::process::exit(0);
                }
                Ok(Err(err)) => {
                    eprintln!("FAIL: {err}");
                    std::process::exit(1);
                }
                Err(_) => {
                    eprintln!("FAIL: panic during review_slots_layout");
                    std::process::exit(1);
                }
            },
            |_, _, _, _| {},
        )
        .size_full()
    }
}

pub fn run() {
    run_state_unit_checks();
    Application::new().run(move |cx: &mut App| {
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
