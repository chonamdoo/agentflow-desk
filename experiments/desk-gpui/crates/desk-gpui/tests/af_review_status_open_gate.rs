#![forbid(unsafe_code)]

#[path = "../src/main.rs"]
mod desk_app_bin;

pub(crate) use desk_app_bin::{
    CenterMode, ConfirmedSessionModelPatch, DeskApp, EmptyProjectSessionFallback,
    PendingDeleteConfirm, ProjectOverview, ProjectSelectionTarget, ProjectTaskItem,
    SessionModelMeta, add_account_modal, add_bot_modal, add_project_modal, agent_config_pane,
    apply_session_model_patch_confirmed, apply_session_model_patch_failed, automations_pane,
    backend, banners, bench, bot_avatars, bot_genui_skills_view, bot_import_views, bots_pane,
    build_delete_confirm_copy, build_sidebar_project_items, channels_ops_view, cli, composer,
    connect_wizard_modal, connections_pane, diff_pane, evidence_decision_card,
    factory_incidents_pane, failover_toast, features, genui_view, global_search_modal,
    health_studio, home_start_fresh_button_label, icons, ime, inbox_pane, is_active_turn_status,
    mcp_install_modal, mcp_marketplace_pane, media_preview, mobile_pairing_view, model_picker,
    new_session_modal, next_session_for_project, normalize_session_provider_id,
    provider_accounts_view, remote_attach, reports_pane, resolve_active_session_selection,
    resolve_empty_project_session_fallback, resolve_project_selection_target,
    resolve_session_model_patch, routine_modal, schedule_pane, selectable_text, server_host,
    settings_pane, setup_view, should_enter_workspace_empty_on_project_remove, studios_think_pane,
    surface_state, task_pane, theme, thread_pane, ui_components, workbench_git_pane, working_card,
    workspace_empty_subtitle,
};

use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex};

use clap::Parser;
use desk_app_bin::backend::{BackendController, BackendMsg, ConnectionMode};
use desk_app_bin::bench::BenchTracker;
use desk_app_bin::cli::Args;
use desk_protocol::{
    CAPABILITIES_SCHEMA, Capabilities, CapabilityId, CapabilityState, CapabilityUnavailableReason,
    ConnectionState, DeskState, Snapshot,
};
use gpui::{
    App, AppContext, Application, Bounds, Context, IntoElement, Render, Styled, Window,
    WindowBounds, WindowOptions, canvas, point, px, size,
};
use serde_json::json;

const WORKFLOW_PROJECT: &str = "proj-review-gate-workflow";
const START_PROJECT: &str = "proj-review-gate-start";

fn parallel_review_caps(state: CapabilityState) -> Capabilities {
    Capabilities {
        schema: CAPABILITIES_SCHEMA,
        items: BTreeMap::from([(CapabilityId::AfParallelReview.id().to_string(), state)]),
    }
}

fn drain_review_status_loads(rx: &async_channel::Receiver<BackendMsg>) -> Vec<String> {
    let mut loads = Vec::new();
    while let Ok(msg) = rx.try_recv() {
        if let BackendMsg::AfReviewStatusLoaded { project_id, .. } = msg {
            loads.push(project_id);
        }
    }
    loads
}

fn verify_review_status_open_gate(window: &mut Window, cx: &mut App) -> Result<(), String> {
    let rt = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("tokio runtime: {e}"))?,
    );
    let (ui_tx, ui_rx) = async_channel::unbounded();
    let observed_rx = ui_rx.clone();
    let backend_ctrl = Arc::new(BackendController::new(rt, ui_tx));
    let bench = Arc::new(Mutex::new(BenchTracker::new(None, None)));
    let args = Args::parse_from(["desk-gpui"]);
    let app = cx.new(|cx| {
        DeskApp::new(
            window,
            cx,
            &args,
            backend_ctrl.clone(),
            bench,
            ui_rx,
            None,
            ConnectionMode::Local {
                is_standalone: false,
                identity: None,
            },
            None,
            None,
        )
    });
    let session_slot = Arc::new(Mutex::new(None::<String>));
    let gen0 = backend_ctrl.connection_generation();
    let snap: Snapshot = serde_json::from_value(json!({
        "seq": 1,
        "serverVersion": "0.9.1",
        "generatedAt": "2026-12-11T00:00:00Z",
        "settings": {},
        "projects": [],
        "sessions": [],
        "inbox": [],
        "runner": { "state": "connected", "providers": [] }
    }))
    .map_err(|e| format!("snapshot json: {e}"))?;
    let desk_state = DeskState {
        snapshot: Some(snap),
        inbox: Vec::new(),
        last_seq: 1,
        connection: ConnectionState::Open,
        resync_count: 0,
        last_error: None,
    };
    app.update(cx, |a, cx| {
        a.handle_backend_msg(
            BackendMsg::ConnectionSnapshotUpdated(gen0, Box::new(desk_state)),
            &session_slot,
            cx,
        );
    });
    drain_review_status_loads(&observed_rx);

    let cases = [
        ("missing", None, false),
        (
            "disabled",
            Some(parallel_review_caps(CapabilityState::Unavailable {
                reason: CapabilityUnavailableReason::Disabled,
            })),
            false,
        ),
        (
            "available",
            Some(parallel_review_caps(CapabilityState::Available)),
            true,
        ),
    ];
    for (label, caps, expect_load) in cases {
        app.update(cx, |a, cx| {
            a.capabilities = caps.clone();
            a.handle_backend_msg(
                BackendMsg::OpenAfWorkflowModal {
                    project_id: WORKFLOW_PROJECT.to_string(),
                    select_id: None,
                },
                &session_slot,
                cx,
            );
        });
        let workflow_loads = drain_review_status_loads(&observed_rx);
        let workflow_loading = app.read(cx).af_workflow_modal.read(cx).state.review.loading;
        let expected_workflow: Vec<String> = if expect_load {
            vec![WORKFLOW_PROJECT.to_string()]
        } else {
            Vec::new()
        };
        if workflow_loads != expected_workflow {
            return Err(format!(
                "{label}: OpenAfWorkflowModal review status loads {workflow_loads:?}, expected load={expect_load}"
            ));
        }
        if workflow_loading != expect_load {
            return Err(format!(
                "{label}: workflow modal review.loading={workflow_loading}, expected {expect_load}"
            ));
        }

        app.update(cx, |a, cx| {
            a.capabilities = caps.clone();
            a.handle_backend_msg(
                BackendMsg::OpenAfStartModal {
                    project_id: START_PROJECT.to_string(),
                },
                &session_slot,
                cx,
            );
        });
        let start_loads = drain_review_status_loads(&observed_rx);
        let expected_start: Vec<String> = if expect_load {
            vec![START_PROJECT.to_string()]
        } else {
            Vec::new()
        };
        if start_loads != expected_start {
            return Err(format!(
                "{label}: OpenAfStartModal review status loads {start_loads:?}, expected load={expect_load}"
            ));
        }
    }

    println!(
        "af_review_status_open_gate: PASSED (missing/disabled af.parallel_review sends no review status load from either modal; available sends exactly one per modal)"
    );
    Ok(())
}

struct GateProbeRoot;

impl Render for GateProbeRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let ran = Mutex::new(false);
        canvas(
            move |_, window, cx| {
                let mut ran = ran.lock().expect("ran");
                if *ran {
                    return;
                }
                *ran = true;
                let outcome = catch_unwind(AssertUnwindSafe(|| {
                    verify_review_status_open_gate(window, cx)
                }));
                match outcome {
                    Ok(Ok(())) => std::process::exit(0),
                    Ok(Err(err)) => {
                        eprintln!("FAIL: {err}");
                        std::process::exit(1);
                    }
                    Err(_) => {
                        eprintln!("FAIL: unexpected panic during af_review_status_open_gate");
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
    Application::new().run(move |cx: &mut App| {
        let bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(1280.0), px(800.0)));
        if let Err(err) = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                show: false,
                focus: false,
                ..Default::default()
            },
            move |_, cx| cx.new(|_| GateProbeRoot),
        ) {
            eprintln!("FAIL: failed to open hidden DeskApp window: {err}");
            std::process::exit(1);
        }
    });
}
