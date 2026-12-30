use super::*;
use crate::backend::BackendMsg;
use std::cell::RefCell;
use std::sync::Weak;

#[derive(Default, Debug)]
struct Probe {
    observer: Weak<BackendController>,
    open: bool,
    block: bool,
    received: Option<Instant>,
    delivered: bool,
    badge: Option<String>,
}

thread_local! {
    static PROBE:RefCell<Probe> = RefCell::default();
}

pub(crate) fn opened(backend: &Arc<BackendController>) {
    PROBE.with_borrow_mut(|p| {
        if p.observer.ptr_eq(&Arc::downgrade(backend)) {
            p.open = true;
        }
    });
}

pub(crate) fn blocked(backend: &Arc<BackendController>, bot: Option<&str>) -> bool {
    PROBE.with_borrow_mut(|p| {
        if !p.observer.ptr_eq(&Arc::downgrade(backend))
            || bot.is_some_and(|id| id != APPROVAL_BOT_ID)
        {
            return false;
        }
        p.received.get_or_insert_with(Instant::now);
        p.block
    })
}

pub(crate) fn delivered(backend: &Arc<BackendController>, bot: Option<&str>) {
    PROBE.with_borrow_mut(|p| {
        if p.observer.ptr_eq(&Arc::downgrade(backend))
            && p.received.is_some()
            && bot.is_none_or(|id| id == APPROVAL_BOT_ID)
        {
            p.delivered = true;
        }
    });
}

pub(crate) fn badge(text: &str) {
    PROBE.with_borrow_mut(|p| p.badge = Some(text.to_owned()));
}

fn arm(block: bool) {
    PROBE.with_borrow_mut(|p| {
        p.block = block;
        p.received = None;
        p.delivered = false;
    });
}

fn create(url: &str, token: &str, key: &str) -> Result<String, String> {
    let (status, raw) = http_json_request(
        url,
        Some(token),
        "POST",
        &format!("/api/bots/{APPROVAL_BOT_ID}/approvals"),
        Some(&json!({
            "runId":format!("run-live-{key}"),"stepId":format!("step-live-{key}"),"actionClass":"write_external","tool":"publish_post","target":key
        })),
    )?;
    if status != 201 {
        return Err(format!("setup create {key} HTTP {status}"));
    }
    serde_json::from_str::<Value>(&raw).map_err(|e| e.to_string())?["approvalId"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| "setup missing approval ID".to_owned())
}

const LIMIT: Duration = Duration::from_secs(8);

type Screen = (Vec<String>, usize, Option<String>);

fn accepted(current: &Screen, expected: &[String], direct: bool) -> bool {
    current.0 == expected
        && current.1 == expected.len()
        && current.2 == Some(expected.len().to_string())
        && PROBE.with_borrow(|p| p.open && (!direct || p.delivered))
}

fn decision_events(root: &Path, id: &str, expected: &[&str]) -> Result<(), String> {
    if id.is_empty()
        || !id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
    {
        return Err("invalid fixture approval ID".into());
    }
    let query = format!(
        "SELECT CASE WHEN type='bot_ticket.dispatched' THEN type || ':' || coalesce(json_extract(payload,'$.status'),'missing') ELSE type END FROM events WHERE type IN ('bot.approval.consumed','bot.approval.denied','bot.approval.approved','bot_ticket.dispatched') AND json_extract(payload,'$.approvalId')='{id}' ORDER BY seq"
    );
    let output = Command::new("sqlite3")
        .arg("-readonly")
        .arg(root.join("data/agentflow.db"))
        .arg(query)
        .output()
        .map_err(|e| format!("environment: sqlite3 {e}"))?;
    if !output.status.success() {
        return Err("environment: could not read isolated events".into());
    }
    let actual = String::from_utf8_lossy(&output.stdout);
    if actual.lines().ne(expected.iter().copied()) {
        return Err(format!(
            "expected decision sequence {expected:?}, got {actual}"
        ));
    }
    println!("LIVE X decision events={expected:?}");
    Ok(())
}

fn screen(cx: &mut AsyncApp, b: &LiveGpuiWindow) -> Result<Screen, String> {
    b.handle
        .update(cx, |_, window, cx| {
            PROBE.with_borrow_mut(|p| p.badge = None);
            window.refresh();
            window.draw(cx).clear();
            let app = b.app.read(cx);
            if app.center_mode != CenterMode::Confirm {
                return Err("observer left Confirm".to_owned());
            }
            let pane = app.inbox_pane.read(cx);
            let mut ids = pane
                .visible_bot_approvals()
                .iter()
                .map(|c| c.approval_id.clone())
                .collect::<Vec<_>>();
            ids.sort();
            Ok((
                ids,
                pane.actionable_count(),
                PROBE.with_borrow(|p| p.badge.clone()),
            ))
        })
        .map_err(|e| e.to_string())?
}

async fn observe(
    cx: &mut AsyncApp,
    b: &LiveGpuiWindow,
    expected: &[&str],
    direct: bool,
    start: Instant,
) -> Result<(), String> {
    let mut ids = expected.iter().map(|id| id.to_string()).collect::<Vec<_>>();
    ids.sort();
    let mut last = None;
    wait_for_condition(cx, LIMIT, "B card IDs, badge and delivery", |cx| {
        let current = screen(cx, b)?;
        let matched = accepted(&current, &ids, direct);
        last = Some(current);
        Ok(matched)
    })
    .await
    .map_err(|err| {
        format!(
            "{err} expected={ids:?} actual={last:?} probe={:?}",
            PROBE.with_borrow(|p| format!("{p:?}"))
        )
    })?;
    println!(
        "LIVE B cards={} badge={} direct={direct} event_ms={:?} screen_ms={}",
        if ids.len() == 1 { "Y" } else { "X,Y" },
        ids.len(),
        PROBE.with_borrow(|p| p
            .received
            .map(|t| t.saturating_duration_since(start).as_millis())),
        start.elapsed().as_millis()
    );
    Ok(())
}

async fn decide(
    cx: &mut AsyncApp,
    a: &LiveGpuiWindow,
    id: &str,
    approve: bool,
) -> Result<(), String> {
    wait_for_condition(cx, LIMIT, "A decision card", |cx| {
        a.app
            .read_with(cx, |app, cx| {
                let pane = app.inbox_pane.read(cx);
                let Some(card) = pane
                    .visible_bot_approvals()
                    .iter()
                    .find(|c| c.approval_id == id)
                else {
                    return false;
                };
                (pane.decision_handler())(card.clone(), approve);
                true
            })
            .map_err(|e| e.to_string())
    })
    .await
}

pub(super) async fn run(cx: &mut AsyncApp, h: &RealJourneyHarness) -> Result<(), String> {
    let home = h.root_path()?.join("observer-home");
    let client = h.owner_client()?;
    let b = cx
        .update(|cx| LiveGpuiWindow::open(cx, &h.runtime, client, &home, 1440., 900.))
        .map_err(|e| e.to_string())??;
    let outcome = exercise(cx, h, &b).await;
    b.shutdown(cx);
    PROBE.with_borrow_mut(|p| *p = Probe::default());
    outcome
}

async fn exercise(
    cx: &mut AsyncApp,
    h: &RealJourneyHarness,
    b: &LiveGpuiWindow,
) -> Result<(), String> {
    let (url, token) = h.base_url_and_token()?;
    PROBE.with_borrow_mut(|p| p.observer = Arc::downgrade(&b.backend));
    for win in [&h.primary_win, b] {
        win.backend
            .ui_tx
            .try_send(BackendMsg::NavigateConfirm)
            .map_err(|e| e.to_string())?;
    }
    wait_for_condition(cx, LIMIT, "B realtime open", |_| {
        Ok(PROBE.with_borrow(|p| p.open))
    })
    .await?;
    let start = Instant::now();
    let y = create(&url, &token, "keep")?;
    observe(cx, b, &[&y], true, start).await?;
    let baseline = screen(cx, b)?;
    let expected = std::slice::from_ref(&y);
    for (key, approve) in [
        ("approve", true),
        ("deny", false),
        ("reconnect", true),
        ("blocked", false),
    ] {
        println!("LIVE A -> B case={key}");
        arm(false);
        let start = Instant::now();
        let x = create(&url, &token, key)?;
        observe(cx, b, &[&y, &x], true, start).await?;
        if key == "reconnect" {
            let stream = b.backend.take_realtime().ok_or("missing B stream")?;
            h.runtime.block_on(stream.shutdown());
            PROBE.with_borrow_mut(|p| p.open = false);
        }
        arm(key == "blocked");
        let start = Instant::now();
        decide(cx, &h.primary_win, &x, approve).await?;
        let status = if approve { "consumed" } else { "denied" };
        wait_for_condition(cx, LIMIT, "persisted X decision", |_| {
            Ok(
                fetch_approval_status(&url, &token, APPROVAL_BOT_ID, &x)?.as_deref()
                    == Some(status),
            )
        })
        .await?;
        println!(
            "LIVE server={status} observed_ms={}",
            start.elapsed().as_millis()
        );
        if fetch_server_pending_approval_ids(&url, &token)? != expected {
            return Err("server expected only Y".into());
        }
        match key {
            "blocked" => {
                wait_for_condition(cx, LIMIT, "blocked notification", |_| {
                    Ok(PROBE.with_borrow(|p| p.received.is_some()))
                })
                .await?;
                if !accepted(&baseline, expected, false)
                    || accepted(&baseline, expected, true)
                    || accepted(&screen(cx, b)?, expected, true)
                {
                    return Err("blocked notification passed delivery check".into());
                }
                println!("LIVE blocked direct delivery rejected");
            }
            "reconnect" => {
                if PROBE.with_borrow(|p| p.received.is_some()) {
                    return Err("observer received offline decision".into());
                }
                b.backend.connect_client(h.owner_client()?);
                observe(cx, b, &[&y], false, start).await?;
                let stable = Instant::now();
                wait_for_condition(cx, LIMIT, "stable reconnect", |cx| {
                    if !accepted(&screen(cx, b)?, expected, false) {
                        return Err("B regressed after reconnect".into());
                    }
                    Ok(stable.elapsed() >= Duration::from_secs(1))
                })
                .await?;
            }
            _ => observe(cx, b, &[&y], true, start).await?,
        }
        decision_events(
            &h.root_path()?,
            &x,
            if approve {
                &["bot.approval.consumed"]
            } else {
                &["bot.approval.denied", "bot_ticket.dispatched:denied"]
            },
        )?;
        if fetch_approval_status(&url, &token, APPROVAL_BOT_ID, &x)?.as_deref() != Some(status) {
            return Err("X decision changed".into());
        }
    }
    decide(cx, &h.primary_win, &y, false).await?;
    wait_for_condition(cx, LIMIT, "cleanup Y", |_| {
        Ok(fetch_server_pending_approval_ids(&url, &token)?.is_empty())
    })
    .await?;
    card_language(cx, h, "en").await?;
    card_language(cx, h, "ko").await?;
    stopped_run(cx, h).await
}

async fn card_language(
    cx: &mut AsyncApp,
    h: &RealJourneyHarness,
    language: &str,
) -> Result<(), String> {
    let (url, token) = h.base_url_and_token()?;
    let patch = json!({ "appearance": { "language": language }, "locale": language });
    let (status, raw) =
        http_json_request(&url, Some(&token), "PATCH", "/api/settings", Some(&patch))?;
    if status != 200 {
        return Err(format!("set language {language}: {status} {raw}"));
    }
    h.primary_win.backend.refresh_settings_document();
    wait_for_condition(cx, LIMIT, "card language", |cx| {
        h.primary_win
            .app
            .read_with(cx, |app, cx| {
                let english = language == "en";
                app.inbox_pane.read(cx).english == english
                    && app.bots_pane.read(cx).english == english
            })
            .map_err(|e| e.to_string())
    })
    .await
}

fn isolated_db(h: &RealJourneyHarness, sql: &str) -> Result<String, String> {
    let output = Command::new("sqlite3")
        .args(["-cmd", ".timeout 5000"])
        .arg(h.root_path()?.join("data/agentflow.db"))
        .arg(sql)
        .output()
        .map_err(|e| format!("environment: sqlite3 {e}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned());
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

async fn stopped_run(cx: &mut AsyncApp, h: &RealJourneyHarness) -> Result<(), String> {
    let id = "needs_you:run-stopped";
    isolated_db(
        h,
        &format!(
            "INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, taint, authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at) VALUES ('run-stopped', '{APPROVAL_BOT_ID}', 'custom', 'chain-stopped', 'owner', 0, 2, 1, 'NEEDS_YOU', 1000, 1, 1)"
        ),
    )?;
    hydrate_window_approval(cx, &h.primary_win, id, true).await?;
    let recognised = h
        .primary_win
        .app
        .read_with(cx, |app, cx| {
            app.inbox_pane
                .read(cx)
                .visible_bot_approvals()
                .iter()
                .any(|card| card.approval_id == id && card.is_stopped_run())
        })
        .map_err(|e| e.to_string())?;
    if !recognised {
        return Err("the server card was not recognised as a stopped run".into());
    }
    decide(cx, &h.primary_win, id, false).await?;
    wait_for_condition(cx, LIMIT, "stopped run cancelled", |_| {
        Ok(
            isolated_db(h, "SELECT state FROM bot_runs WHERE run_id = 'run-stopped'")?
                == "CANCELLED",
        )
    })
    .await?;
    hydrate_window_approval(cx, &h.primary_win, id, false).await?;
    println!("LIVE stopped run cancelled");
    recorded_stopped_run(cx, h).await
}

async fn recorded_stopped_run(cx: &mut AsyncApp, h: &RealJourneyHarness) -> Result<(), String> {
    let (url, token) = h.base_url_and_token()?;
    isolated_db(
        h,
        "UPDATE bot_runs SET state = 'NEEDS_YOU', finished_at = NULL WHERE run_id = 'run-stopped'",
    )?;
    let (status, raw) = http_json_request(
        &url,
        Some(&token),
        "POST",
        &format!("/api/bots/{APPROVAL_BOT_ID}/approvals"),
        Some(&json!({ "runId": "run-stopped", "stepId": "resume", "actionClass": "resume_run" })),
    )?;
    if status != 201 {
        return Err(format!("create resume approval: {status} {raw}"));
    }
    let approval = serde_json::from_str::<Value>(&raw).map_err(|e| e.to_string())?["approvalId"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| "resume approval has no ID".to_owned())?;
    hydrate_window_approval(cx, &h.primary_win, &approval, true).await?;
    let recognised = h
        .primary_win
        .app
        .read_with(cx, |app, cx| {
            app.inbox_pane
                .read(cx)
                .visible_bot_approvals()
                .iter()
                .any(|card| card.approval_id == approval && card.is_stopped_run())
        })
        .map_err(|e| e.to_string())?;
    if !recognised {
        return Err("the recorded server card was not recognised as a stopped run".into());
    }
    decide(cx, &h.primary_win, &approval, false).await?;
    wait_for_condition(cx, LIMIT, "recorded stopped run cancelled", |_| {
        Ok(
            isolated_db(h, "SELECT state FROM bot_runs WHERE run_id = 'run-stopped'")?
                == "CANCELLED",
        )
    })
    .await?;
    hydrate_window_approval(cx, &h.primary_win, &approval, false).await?;
    println!("LIVE recorded stopped run cancelled");
    Ok(())
}
