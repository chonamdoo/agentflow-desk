use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use desk_protocol::tool_approvals::ToolApprovalDecision::{self, Approve, Deny};
use desk_protocol::{DeskClient, DeskConfig, HostMode};
use gpui::{
    AnyWindowHandle, AppContext, AsyncApp, Bounds, Entity, Keystroke, Modifiers, Point,
    WindowBounds, WindowOptions, px, size,
};
use serde_json::{Value, json};

use super::tool_approval_server::{Api, ApprovalServer, HOST_TOKEN};
use crate::backend::{BackendController, BackendMsg, ConnectionMode};
use crate::bench::BenchTracker;
use crate::cli::Args;
use crate::features::tool_approvals::view::{ToolApprovalCard, ToolApprovalDock};
use crate::icons::DeskAssets;
use crate::{DeskApp, build_app_keybindings, platform_titlebar_options};

const NAME: &str = "tool_approval_real_server_journey";
const WAIT: Duration = Duration::from_secs(20);
const RECONNECT_WAIT: Duration = Duration::from_secs(60);
const LONG_WINDOW_MS: u64 = 120_000;
const SHORT_WINDOW_MS: u64 = 4_000;
const UNREGISTERED_PROVIDER: &str = "local-llm-nobody-registered";
const PROVIDERS: [(&str, &str); 2] = [("claude", "claude-sonnet-4-6"), ("agy", "gemini-4-neon")];

type Outcome<T = ()> = Result<T, String>;

struct Desk {
    app: Entity<DeskApp>,
    window: AnyWindowHandle,
    backend: Arc<BackendController>,
    ui_tx: async_channel::Sender<BackendMsg>,
    server: Arc<ApprovalServer>,
    api: Api,
}

fn start_server(server: &ApprovalServer, port: u16, approval_ttl_ms: u64) -> String {
    let mut command = Command::new(crate::test_server_bin::af_desk_server_bin());
    server.configure(&mut command, port, approval_ttl_ms);
    server.wait_until_ready(command.spawn().expect("spawn af-desk-server"))
}

fn command(id: &str) -> Value {
    json!({
        "id": id,
        "tool": "Bash",
        "kind": "execute",
        "input": { "command": format!("printf {id}"), "description": "확인용 명령" },
    })
}

fn ensure(ok: bool, what: impl Into<String>) -> Outcome {
    if ok { Ok(()) } else { Err(what.into()) }
}

fn client(api: &Api) -> Outcome<DeskClient> {
    DeskConfig::new(&api.base, &api.token)
        .and_then(DeskClient::new)
        .map_err(|e| e.to_string())
}

impl Desk {
    fn dock(&self, cx: &AsyncApp) -> Outcome<ToolApprovalDock> {
        self.app
            .read_with(cx, |app, _| app.tool_approval_dock())
            .map_err(|e| e.to_string())
    }

    async fn until(
        &self,
        what: &str,
        limit: Duration,
        cx: &mut AsyncApp,
        mut check: impl FnMut(&ToolApprovalDock) -> Outcome<bool>,
    ) -> Outcome<ToolApprovalDock> {
        let started = Instant::now();
        loop {
            let dock = self.dock(cx)?;
            if check(&dock)? {
                return Ok(dock);
            }
            if started.elapsed() >= limit {
                return Err(format!("timed out waiting for {what}: {dock:?}"));
            }
            cx.background_executor()
                .timer(Duration::from_millis(25))
                .await;
        }
    }

    fn open(&self, session: &str) -> Outcome {
        self.ui_tx
            .try_send(BackendMsg::SelectSession(session.to_string()))
            .map_err(|e| e.to_string())
    }

    fn start(&self, session: &str, steps: &[Value]) -> Outcome {
        self.server.plan(&json!(steps));
        self.api.say(session, "도구를 써서 확인해 주세요.")
    }

    fn stored(&self, session: &str, request: &str) -> Outcome<Value> {
        self.api
            .approval(session, request)?
            .ok_or_else(|| format!("the server has no request {request}"))
    }

    async fn card(
        &self,
        session: &str,
        request: &str,
        cx: &mut AsyncApp,
    ) -> Outcome<ToolApprovalCard> {
        let shown = format!("printf {request}");
        let has = |card: &ToolApprovalCard| card.input.iter().any(|line| line.text == shown);
        let dock = self
            .until(&format!("{request} to show"), WAIT, cx, |dock| {
                Ok(dock.cards.iter().any(has))
            })
            .await?;
        let card = dock.cards.into_iter().find(has).unwrap_or_else(|| {
            panic!("{request} disappeared");
        });
        let stored = self.stored(session, request)?;
        ensure(
            stored["status"] == "pending"
                && stored["approvalId"] == card.approval_id.as_str()
                && stored["toolName"] == card.tool.as_str()
                && stored["executionCwd"].as_str() == card.folder.as_deref(),
            format!("the card is not what the server stored: {card:?} {stored}"),
        )?;
        Ok(card)
    }

    async fn ended(&self, text: &str, limit: Duration, cx: &mut AsyncApp) -> Outcome {
        self.until(text, limit, cx, |dock| {
            Ok(dock.results.last().is_some_and(|line| line.text == text))
        })
        .await
        .map(|_| ())
    }

    async fn turn_over(&self, session: &str, cx: &mut AsyncApp) -> Outcome {
        self.until("the turn to end", WAIT, cx, |_| self.api.turn_over(session))
            .await
            .map(|_| ())
    }

    fn press(
        &self,
        approval_id: &str,
        decision: ToolApprovalDecision,
        key: &str,
        cx: &mut AsyncApp,
    ) -> Outcome {
        self.window
            .update(cx, |_, window, cx| {
                window.refresh();
                window.draw(cx).clear();
                let focus = self
                    .app
                    .read(cx)
                    .tool_approvals
                    .focus_of(approval_id)
                    .cloned()
                    .ok_or_else(|| format!("{approval_id} has no buttons"))?;
                window.focus(&focus.deny);
                window.refresh();
                window.draw(cx).clear();
                let target = match decision {
                    Deny => focus.deny,
                    Approve => {
                        window.dispatch_keystroke(keystroke("tab"), cx);
                        window.refresh();
                        window.draw(cx).clear();
                        focus.approve
                    }
                };
                if !target.is_focused(window) {
                    return Err(format!(
                        "{decision:?} on {approval_id} did not get the focus"
                    ));
                }
                window.dispatch_keystroke(keystroke(key), cx);
                window.refresh();
                window.draw(cx).clear();
                Ok(())
            })
            .map_err(|e| e.to_string())?
    }

    fn press_blocked(&self, approval_id: &str, cx: &mut AsyncApp) -> Outcome {
        for decision in [Deny, Approve] {
            self.app
                .update(cx, |app, cx| {
                    app.decide_tool_approval(approval_id, decision, cx);
                })
                .map_err(|e| e.to_string())?;
        }
        let dock = self.dock(cx)?;
        ensure(
            dock.cards.iter().all(|card| card.sending.is_none()),
            format!("a blocked button sent an answer: {dock:?}"),
        )
    }
}

fn keystroke(key: &str) -> Keystroke {
    Keystroke {
        modifiers: Modifiers::default(),
        key: key.to_string(),
        key_char: None,
    }
}

async fn answers_reach_the_tool(
    desk: &Desk,
    session: &str,
    name: &str,
    cx: &mut AsyncApp,
) -> Outcome {
    let (run, refuse) = (format!("{name}-run"), format!("{name}-refuse"));
    desk.start(session, &[command(&run), command(&refuse)])?;
    let card = desk.card(session, &run, cx).await?;
    ensure(
        card.can_approve && card.can_deny && card.notice.is_none() && card.timing.is_some(),
        format!("{name}: a waiting request must be answerable: {card:?}"),
    )?;
    desk.press(&card.approval_id, Approve, "enter", cx)?;
    let next = desk.card(session, &refuse, cx).await?;
    ensure(
        desk.server.ran(&run),
        format!("{name}: the approved tool did not run"),
    )?;
    ensure(
        desk.stored(session, &run)?["status"] == "consumed",
        format!("{name}: the server did not store the approval"),
    )?;
    desk.ended("승인했어요", WAIT, cx).await?;
    desk.press(&next.approval_id, Deny, "space", cx)?;
    desk.ended("거절했어요", WAIT, cx).await?;
    desk.turn_over(session, cx).await?;
    ensure(
        desk.server.refused(&refuse) && !desk.server.ran(&refuse),
        format!("{name}: the denied tool was not refused"),
    )?;
    println!(
        "TOOL_APPROVAL_ANSWERS_REACH_{} VERIFIED",
        name.to_uppercase()
    );
    Ok(())
}

async fn a_waiting_request_survives_leaving_the_conversation(
    desk: &Desk,
    session: &str,
    other: &str,
    cx: &mut AsyncApp,
) -> Outcome {
    desk.start(session, &[command("away")])?;
    let card = desk.card(session, "away", cx).await?;
    desk.open(other)?;
    desk.until(
        "the other conversation to show no request",
        WAIT,
        cx,
        |dock| Ok(dock.cards.is_empty() && dock.results.is_empty()),
    )
    .await?;
    desk.open(session)?;
    let again = desk.card(session, "away", cx).await?;
    ensure(again == card, format!("{again:?} is not {card:?}"))?;

    let stored = desk.stored(session, "away")?;
    desk.api.ok(
        "POST",
        &format!(
            "/api/sessions/{session}/tool-approvals/{}/decision",
            card.approval_id
        ),
        Some(&json!({ "decision": "deny", "actionHash": stored["actionHash"] })),
    )?;
    desk.ended("다른 곳에서 먼저 거절했어요", WAIT, cx).await?;
    desk.turn_over(session, cx).await?;
    println!("TOOL_APPROVAL_REOPEN_AND_ELSEWHERE VERIFIED");
    Ok(())
}

async fn an_unregistered_provider_is_shown_and_answered(
    desk: &Desk,
    session: &str,
    other: &str,
    cx: &mut AsyncApp,
) -> Outcome {
    desk.start(session, &[command("unknown")])?;
    let card = desk.card(session, "unknown", cx).await?;
    desk.open(other)?;
    desk.until("the other conversation", WAIT, cx, |dock| {
        Ok(dock.cards.is_empty())
    })
    .await?;
    desk.server
        .set_provider(&card.approval_id, UNREGISTERED_PROVIDER)?;
    desk.open(session)?;
    let named = desk.card(session, "unknown", cx).await?;
    ensure(
        named.provider == UNREGISTERED_PROVIDER && named.can_approve && named.can_deny,
        format!("an unregistered provider is not treated the same: {named:?}"),
    )?;
    desk.server.set_provider(&card.approval_id, "claude")?;
    desk.press(&named.approval_id, Approve, "enter", cx)?;
    desk.ended("승인했어요", WAIT, cx).await?;
    desk.turn_over(session, cx).await?;
    ensure(desk.server.ran("unknown"), "the approved tool did not run")?;
    println!("TOOL_APPROVAL_UNREGISTERED_PROVIDER VERIFIED");
    Ok(())
}

async fn a_view_only_device_is_told_it_cannot_answer(
    desk: &Desk,
    session: &str,
    cx: &mut AsyncApp,
) -> Outcome {
    let viewer = desk.api.view_only_device()?;
    desk.start(session, &[command("viewer")])?;
    desk.card(session, "viewer", cx).await?;
    desk.backend.connect_client(client(&viewer)?);
    desk.open(session)?;
    let card = desk.card(session, "viewer", cx).await?;
    let has_no_right = |dock: &ToolApprovalDock| {
        dock.cards.first().is_some_and(|card| {
            !card.can_approve
                && !card.can_deny
                && card
                    .notice
                    .as_deref()
                    .is_some_and(|text| text.contains("보기만"))
        })
    };
    if !has_no_right(&desk.dock(cx)?) {
        desk.press(&card.approval_id, Approve, "enter", cx)?;
    }
    desk.until("the view-only reason", WAIT, cx, |dock| {
        Ok(has_no_right(dock))
    })
    .await?;
    desk.press_blocked(&card.approval_id, cx)?;
    ensure(
        desk.stored(session, "viewer")?["status"] == "pending" && !desk.server.ran("viewer"),
        "a view-only device changed the request",
    )?;

    desk.backend.connect_client(client(&desk.api)?);
    desk.open(session)?;
    let card = desk
        .until("the owner to be able to answer", WAIT, cx, |dock| {
            Ok(dock.cards.first().is_some_and(|card| card.can_approve))
        })
        .await?
        .cards
        .remove(0);
    desk.press(&card.approval_id, Approve, "enter", cx)?;
    desk.ended("승인했어요", WAIT, cx).await?;
    desk.turn_over(session, cx).await?;
    println!("TOOL_APPROVAL_VIEW_ONLY VERIFIED");
    Ok(())
}

async fn an_emergency_stop_ends_the_request(
    desk: &Desk,
    session: &str,
    cx: &mut AsyncApp,
) -> Outcome {
    desk.start(session, &[command("estop")])?;
    desk.card(session, "estop", cx).await?;
    desk.backend.toggle_bots_estop(true);
    desk.ended("긴급 정지로 거절됐어요", WAIT, cx).await?;
    ensure(!desk.server.ran("estop"), "the tool ran during the stop")?;
    desk.turn_over(session, cx).await?;
    desk.backend.toggle_bots_estop(false);
    desk.until("the stop to be lifted", WAIT, cx, |_| {
        desk.api
            .ok("GET", "/api/bots/status", None)
            .map(|state| state["estop"] == false)
    })
    .await?;
    println!("TOOL_APPROVAL_ESTOP VERIFIED");
    Ok(())
}

async fn a_lost_connection_and_a_late_answer_are_told_apart(
    desk: &Desk,
    session: &str,
    port: u16,
    cx: &mut AsyncApp,
) -> Outcome {
    desk.start(session, &[command("offline")])?;
    let card = desk.card(session, "offline", cx).await?;
    desk.server.stop();
    desk.until("the offline reason", RECONNECT_WAIT, cx, |dock| {
        Ok(dock.cards.first().is_some_and(|card| {
            !card.can_approve
                && !card.can_deny
                && card
                    .notice
                    .as_deref()
                    .is_some_and(|text| text.contains("연결이 끊겨"))
        }))
    })
    .await?;
    desk.press_blocked(&card.approval_id, cx)?;
    start_server(&desk.server, port, SHORT_WINDOW_MS);
    desk.ended("서버가 다시 시작돼 거절됐어요", RECONNECT_WAIT, cx)
        .await?;
    ensure(!desk.server.ran("offline"), "a dropped request ran")?;
    println!("TOOL_APPROVAL_OFFLINE_AND_RESTART VERIFIED");

    desk.turn_over(session, cx).await?;
    desk.start(session, &[command("late")])?;
    let card = desk.card(session, "late", cx).await?;
    ensure(
        card.timing
            .as_deref()
            .is_some_and(|text| text.contains("4초 안에")),
        format!("the card does not say how long it waits: {card:?}"),
    )?;
    desk.ended("답이 없어 자동으로 거절됐어요", WAIT, cx)
        .await?;
    ensure(
        desk.stored(session, "late")?["status"] == "expired" && !desk.server.ran("late"),
        "a request nobody answered was not refused",
    )?;
    println!("TOOL_APPROVAL_TIMEOUT VERIFIED");
    Ok(())
}

async fn journey(desk: &Desk, project: &str, port: u16, cx: &mut AsyncApp) -> Outcome {
    let folder = desk.server.workspace();
    let mut sessions = Vec::new();
    for (provider, model) in PROVIDERS {
        sessions.push(desk.api.create_session(project, &folder, provider, model)?);
    }
    let (first, second) = (&sessions[0], &sessions[1]);
    for (session, (provider, _)) in sessions.iter().zip(PROVIDERS) {
        desk.until("the conversation to load", WAIT, cx, |_| Ok(true))
            .await?;
        desk.open(session)?;
        answers_reach_the_tool(desk, session, provider, cx).await?;
    }
    desk.open(first)?;
    a_waiting_request_survives_leaving_the_conversation(desk, first, second, cx).await?;
    an_unregistered_provider_is_shown_and_answered(desk, first, second, cx).await?;
    a_view_only_device_is_told_it_cannot_answer(desk, first, cx).await?;
    an_emergency_stop_ends_the_request(desk, first, cx).await?;
    a_lost_connection_and_a_late_answer_are_told_apart(desk, first, port, cx).await
}

pub fn run() {
    let server = Arc::new(ApprovalServer::new());
    let panic_server = Arc::clone(&server);
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default_hook(info);
        panic_server.cleanup();
        std::process::exit(1);
    }));
    let base = start_server(&server, 0, LONG_WINDOW_MS);
    let port = base
        .rsplit(':')
        .next()
        .and_then(|port| port.parse().ok())
        .expect("server port");
    let api = Api::owner(&base);
    let project = api
        .create_project(&server.workspace())
        .expect("create project");

    let runtime = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio runtime"),
    );
    let (ui_tx, ui_rx) = async_channel::unbounded();
    let backend = Arc::new(BackendController::new(Arc::clone(&runtime), ui_tx.clone()));
    backend.connect_client(
        DeskClient::new(DeskConfig::new(&base, HOST_TOKEN).expect("config")).expect("client"),
    );
    let bench = Arc::new(Mutex::new(BenchTracker::start_from(
        Instant::now(),
        None,
        None,
    )));
    let args = <Args as clap::Parser>::parse_from(["desk-gpui"]);
    let passed = Arc::new(AtomicBool::new(false));
    let passed_app = Arc::clone(&passed);
    let server_app = Arc::clone(&server);

    gpui::Application::new()
        .with_assets(DeskAssets)
        .run(move |cx: &mut gpui::App| {
            cx.bind_keys(build_app_keybindings());
            let slot: Arc<Mutex<Option<Entity<DeskApp>>>> = Arc::new(Mutex::new(None));
            let slot_init = Arc::clone(&slot);
            let backend_win = Arc::clone(&backend);
            let window: AnyWindowHandle = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            Point::new(px(-20000.0), px(-20000.0)),
                            size(px(1280.0), px(800.0)),
                        ))),
                        titlebar: Some(platform_titlebar_options()),
                        show: false,
                        focus: false,
                        ..Default::default()
                    },
                    move |window, cx| {
                        let entity = cx.new(|cx| {
                            DeskApp::new(
                                window,
                                cx,
                                &args,
                                backend_win,
                                bench,
                                ui_rx,
                                None,
                                ConnectionMode::Local {
                                    is_standalone: true,
                                    identity: None,
                                },
                                Some(HostMode::Normal),
                                None,
                            )
                        });
                        *slot_init.lock().expect("entity slot") = Some(entity.clone());
                        entity
                    },
                )
                .expect("open the app window")
                .into();
            let desk = Desk {
                app: slot
                    .lock()
                    .expect("entity slot")
                    .take()
                    .expect("app entity"),
                window,
                backend: Arc::clone(&backend),
                ui_tx,
                server: Arc::clone(&server_app),
                api,
            };
            cx.spawn(async move |cx: &mut AsyncApp| {
                if let Err(reason) = journey(&desk, &project, port, cx).await {
                    eprintln!("{NAME} failed: {reason}");
                    server_app.cleanup();
                    std::process::exit(1);
                }
                passed_app.store(true, Ordering::SeqCst);
                server_app.cleanup();
                println!("{NAME}: PASSED");
                let _ = cx.update(|cx| cx.quit());
            })
            .detach();
        });

    if !passed.load(Ordering::SeqCst) {
        server.cleanup();
        eprintln!("the app closed before {NAME} finished");
        std::process::exit(1);
    }
}
