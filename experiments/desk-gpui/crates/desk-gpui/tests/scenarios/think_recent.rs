use super::*;
use crate::ProjectPicker;
use crate::ui_components::home_project_request::{HomeProjectRequestUiState, HomeProjectTarget};
use desk_protocol::{
    ResumableSessionEntry, ServerTranscriptSearchQuery, StartSessionOutcome,
    StartThinkSessionRequest,
};
use gpui::EntityInputHandler;

const LIMIT: Duration = Duration::from_secs(10);
const SENT: &str = "heldthinksend";

fn start_session(h: &RealJourneyHarness, mode: &str, text: &str) -> Result<String, String> {
    let client = h.owner_client()?;
    let outcome = h
        .runtime
        .block_on(client.start_think_session(&StartThinkSessionRequest {
            session_mode: mode.to_owned(),
            lens: "decision_2x2".to_owned(),
            text: text.to_owned(),
        }))
        .map_err(|e| format!("start think session: {e}"))?;
    match outcome {
        StartSessionOutcome::Started { session_id, .. }
        | StartSessionOutcome::Queued { session_id, .. }
        | StartSessionOutcome::Joined { session_id } => Ok(session_id),
        other => Err(format!("think session did not start: {other:?}")),
    }
}

async fn server_update(
    cx: &mut AsyncApp,
    h: &RealJourneyHarness,
    text: &str,
) -> Result<(), String> {
    let id = start_session(h, "ideation", text)?;
    wait_for_condition(cx, LIMIT, "a later server update on screen", |cx| {
        h.primary_win
            .app
            .read_with(cx, |app, cx| {
                app.studios_think_pane
                    .read(cx)
                    .recent_sessions
                    .iter()
                    .any(|row| row.id == id)
            })
            .map_err(|e| e.to_string())
    })
    .await
}

async fn on_screen(cx: &mut AsyncApp, win: &LiveGpuiWindow, id: &str) -> Result<(), String> {
    wait_for_condition(cx, LIMIT, "the chosen think session on screen", |cx| {
        win.app
            .read_with(cx, |app, _| {
                app.center_mode == CenterMode::Home && app.active_session_id.as_deref() == Some(id)
            })
            .map_err(|e| e.to_string())
    })
    .await
}

fn still_on_screen(
    cx: &mut AsyncApp,
    win: &LiveGpuiWindow,
    id: &str,
    after: &str,
) -> Result<(), String> {
    let (mode, active) = win
        .app
        .read_with(cx, |app, _| {
            (app.center_mode, app.active_session_id.clone())
        })
        .map_err(|e| e.to_string())?;
    if mode != CenterMode::Home || active.as_deref() != Some(id) {
        return Err(format!("{after} replaced {id} with {active:?}"));
    }
    Ok(())
}

async fn on_orchestrator(cx: &mut AsyncApp, win: &LiveGpuiWindow) -> Result<(), String> {
    wait_for_condition(cx, LIMIT, "the orchestrator chat back on screen", |cx| {
        win.app
            .read_with(cx, |app, _| {
                app.orchestrator_session_id.is_some()
                    && app.active_session_id == app.orchestrator_session_id
            })
            .map_err(|e| e.to_string())
    })
    .await
}

fn open_think_screen(cx: &mut AsyncApp, win: &LiveGpuiWindow) -> Result<(), String> {
    win.handle
        .update(cx, |_, window, cx| {
            win.app.update(cx, |app, cx| {
                app.switch_session_submode(CenterMode::StudiosThink, window, cx);
            });
        })
        .map_err(|e| e.to_string())
}

async fn open_recent(cx: &mut AsyncApp, win: &LiveGpuiWindow, id: &str) -> Result<(), String> {
    open_think_screen(cx, win)?;
    win.app
        .read_with(cx, |app, cx| {
            app.studios_think_pane.read(cx).open_recent(id)
        })
        .map_err(|e| e.to_string())?;
    on_screen(cx, win, id).await
}

async fn start_from_screen(
    cx: &mut AsyncApp,
    win: &LiveGpuiWindow,
    known: &[String],
) -> Result<String, String> {
    open_think_screen(cx, win)?;
    win.app
        .update(cx, |app, cx| {
            app.studios_think_pane.update(cx, |pane, cx| {
                pane.think_prompt
                    .replace_text_in_range(None, "화면에서 시작한 생각");
                pane.start_think(cx);
            });
        })
        .map_err(|e| e.to_string())?;
    let mut opened = String::new();
    wait_for_condition(cx, LIMIT, "the session started from the screen", |cx| {
        win.app
            .read_with(cx, |app, _| {
                let fresh = app
                    .active_session_id
                    .as_ref()
                    .filter(|id| !known.contains(id) && app.center_mode == CenterMode::Home);
                opened = fresh.cloned().unwrap_or_default();
                !opened.is_empty() && app.orchestrator_session_id.as_ref() != Some(&opened)
            })
            .map_err(|e| e.to_string())
    })
    .await?;
    Ok(opened)
}

async fn send_with_home_target(
    cx: &mut AsyncApp,
    h: &RealJourneyHarness,
    id: &str,
) -> Result<(), String> {
    let win = &h.primary_win;
    let mut ready_state = String::new();
    wait_for_condition(cx, LIMIT, "the opened session ready to send", |cx| {
        win.app
            .read_with(cx, |app, cx| {
                let pane = app.thread_pane.read(cx);
                let ready = app.active_session_id.as_deref() == Some(id)
                    && pane.displayed_session_id.as_deref() == Some(id)
                    && pane.can_send();
                ready_state = format!(
                    "active={:?} shown={:?} can_send={} status={} err={:?}",
                    app.active_session_id,
                    pane.displayed_session_id,
                    pane.can_send(),
                    pane.session_status,
                    pane.error_message
                );
                ready
            })
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("{e}: {ready_state}"))?;
    win.handle
        .update(cx, |_, window, cx| {
            *win.app
                .read(cx)
                .home_project_target_slot
                .lock()
                .expect("home_project_target") = Some(HomeProjectTarget {
                project_id: "chosen-before-opening".to_owned(),
                project_name: "다른 프로젝트".to_owned(),
                target_epoch: None,
            });
            window.draw(cx).clear();
            win.app.update(cx, |app, cx| {
                app.thread_pane.update(cx, |pane, cx| {
                    pane.focus_handle.focus(window);
                    pane.replace_text_in_range(None, SENT, window, cx);
                });
            });
            window.draw(cx).clear();
            window.dispatch_keystroke(Keystroke::parse("enter").expect("enter"), cx);
        })
        .map_err(|e| e.to_string())?;
    let client = h.owner_client()?;
    let mut found = Vec::new();
    wait_for_condition(cx, LIMIT, "the message in the opened session", |_| {
        let response = h
            .runtime
            .block_on(client.search_transcripts_server(&ServerTranscriptSearchQuery::new(SENT)))
            .map_err(|e| format!("search transcripts: {e}"))?;
        found = response
            .hits
            .into_iter()
            .map(|hit| hit.session_id)
            .collect();
        Ok(!found.is_empty())
    })
    .await?;
    if found.iter().any(|session| session != id) {
        return Err(format!("the message reached {found:?} instead of {id}"));
    }
    let routed = win
        .app
        .read_with(cx, |app, _| {
            app.home_project_request_state != HomeProjectRequestUiState::Idle
        })
        .map_err(|e| e.to_string())?;
    if routed {
        return Err("the message went to the Home project target".to_owned());
    }
    *win.app
        .read_with(cx, |app, _| app.home_project_target_slot.clone())
        .map_err(|e| e.to_string())?
        .lock()
        .expect("home_project_target") = None;
    Ok(())
}

fn home_surfaces_stay_off(cx: &mut AsyncApp, win: &LiveGpuiWindow) -> Result<(), String> {
    let (card, picker_open) = win
        .app
        .update(cx, |app, cx| {
            let project = app
                .active_project_id
                .replace("visited-before-opening".to_owned());
            let entries = std::mem::replace(
                &mut app.resumable_sessions,
                vec![ResumableSessionEntry {
                    id: "interrupted-elsewhere".to_owned(),
                    project_id: Some("visited-before-opening".to_owned()),
                    status: "interrupted".to_owned(),
                    ..Default::default()
                }],
            );
            app.sync_thread_resumable_session(cx);
            let card = app
                .thread_pane
                .read(cx)
                .resumable_session_id()
                .map(str::to_owned);
            app.pick_project(ProjectPicker::Recipient, cx);
            app.resumable_sessions = entries;
            app.active_project_id = project;
            app.sync_thread_resumable_session(cx);
            (card, app.show_global_search_modal)
        })
        .map_err(|e| e.to_string())?;
    if card.is_some() {
        return Err(format!(
            "the opened session shows the resume card of {card:?}"
        ));
    }
    if picker_open {
        return Err("the opened session offers a Home recipient picker".to_owned());
    }
    Ok(())
}

fn archive(h: &RealJourneyHarness, id: &str) -> Result<(), String> {
    let client = h.owner_client()?;
    h.runtime
        .block_on(client.archive_session(id, true))
        .map(|_| ())
        .map_err(|e| format!("archive session: {e}"))
}

pub(super) async fn run(cx: &mut AsyncApp, h: &RealJourneyHarness) -> Result<(), String> {
    let mut started = Vec::new();
    for (mode, text) in [("ideation", "먼저 만든 생각"), ("doc", "나중에 만든 생각")] {
        started.push(start_session(h, mode, text)?);
        cx.background_executor()
            .timer(Duration::from_millis(20))
            .await;
    }
    let win = &h.primary_win;
    let newest_first: Vec<String> = started.iter().rev().cloned().collect();
    wait_for_condition(cx, LIMIT, "recent think sessions, newest first", |cx| {
        win.app
            .read_with(cx, |app, cx| {
                app.studios_think_pane
                    .read(cx)
                    .recent_sessions
                    .iter()
                    .map(|row| row.id.clone())
                    .collect::<Vec<_>>()
                    == newest_first
            })
            .map_err(|e| e.to_string())
    })
    .await?;
    for id in &started {
        open_recent(cx, win, id).await?;
        for text in ["연 뒤 첫 갱신", "연 뒤 둘째 갱신"] {
            server_update(cx, h, text).await?;
            still_on_screen(cx, win, id, "a server update")?;
        }
    }

    let fresh = start_from_screen(cx, win, &started).await?;
    for text in ["시작 뒤 첫 갱신", "시작 뒤 둘째 갱신"] {
        server_update(cx, h, text).await?;
        still_on_screen(cx, win, &fresh, "a server update after starting")?;
    }

    home_surfaces_stay_off(cx, win)?;
    send_with_home_target(cx, h, &fresh).await?;

    let replaced = win
        .app
        .update(cx, |app, _| {
            app.ensured_orchestrator = false;
            app.orchestrator_session_id.clone()
        })
        .map_err(|e| e.to_string())?
        .ok_or("no orchestrator before archiving it")?;
    archive(h, &replaced)?;
    wait_for_condition(
        cx,
        LIMIT,
        "a new orchestrator while a session is open",
        |cx| {
            win.app
                .read_with(cx, |app, _| {
                    app.orchestrator_session_id
                        .as_ref()
                        .is_some_and(|now| now != &replaced)
                })
                .map_err(|e| e.to_string())
        },
    )
    .await?;
    still_on_screen(cx, win, &fresh, "replacing the orchestrator")?;

    win.handle
        .update(cx, |_, window, cx| {
            win.app.update(cx, |app, cx| app.focus_home(window, cx));
        })
        .map_err(|e| e.to_string())?;
    on_orchestrator(cx, win).await?;
    server_update(cx, h, "홈을 누른 뒤 갱신").await?;
    on_orchestrator(cx, win).await?;

    open_recent(cx, win, &started[0]).await?;
    archive(h, &started[0])?;
    on_orchestrator(cx, win).await?;

    println!("THINK_RECENT_REAL_SERVER_PASS sessions={}", started.len());
    Ok(())
}
