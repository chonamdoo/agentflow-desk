use super::*;
use desk_protocol::{StartSessionOutcome, StartThinkSessionRequest};

const LIMIT: Duration = Duration::from_secs(10);

pub(super) async fn run(cx: &mut AsyncApp, h: &RealJourneyHarness) -> Result<(), String> {
    let client = h.owner_client()?;
    let mut started = Vec::new();
    for (mode, text) in [("ideation", "먼저 만든 생각"), ("doc", "나중에 만든 생각")] {
        let outcome = h
            .runtime
            .block_on(client.start_think_session(&StartThinkSessionRequest {
                session_mode: mode.to_owned(),
                lens: "decision_2x2".to_owned(),
                text: text.to_owned(),
            }))
            .map_err(|e| format!("start think session: {e}"))?;
        started.push(match outcome {
            StartSessionOutcome::Started { session_id, .. }
            | StartSessionOutcome::Queued { session_id, .. }
            | StartSessionOutcome::Joined { session_id } => session_id,
            other => return Err(format!("think session did not start: {other:?}")),
        });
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
        win.handle
            .update(cx, |_, window, cx| {
                win.app.update(cx, |app, cx| {
                    app.switch_session_submode(CenterMode::StudiosThink, window, cx);
                });
            })
            .map_err(|e| e.to_string())?;
        win.app
            .read_with(cx, |app, cx| {
                app.studios_think_pane.read(cx).open_recent(id)
            })
            .map_err(|e| e.to_string())?;
        wait_for_condition(cx, LIMIT, "the chosen think session on screen", |cx| {
            win.app
                .read_with(cx, |app, _| {
                    app.center_mode == CenterMode::Home
                        && app.active_session_id.as_deref() == Some(id.as_str())
                })
                .map_err(|e| e.to_string())
        })
        .await?;
    }
    println!("THINK_RECENT_REAL_SERVER_PASS sessions={}", started.len());
    Ok(())
}
