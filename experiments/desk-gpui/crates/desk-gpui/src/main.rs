mod bench;
mod cli;
mod diff_pane;
mod ime;
mod task_pane;
mod terminal;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;
use clap::Parser;
use desk_protocol::{
    ConnectionState, DeskClient, DeskConfig, DeskState, DiffResult, DiffScope, PtyBinding,
    PtyBindingStore, PtyClient, PtyEvent, RealtimeClient, RealtimeHandle,
};
use gpui::{
    App, Application, Bounds, Context, Entity, KeyBinding, ParentElement, Styled, Window,
    WindowBounds, WindowOptions, actions, div, prelude::*, px, rgb, size,
};
use tokio::runtime::Runtime;

use crate::bench::BenchTracker;
use crate::cli::{Args, CliDiffScope};
use crate::diff_pane::{DiffPane, DiffScopeChoice};
use crate::task_pane::{TaskListPane, TaskRunItem, TaskSessionItem};
use crate::terminal::{PasteClipboard, TerminalConnState, TerminalPane};

actions!(
    desk_app,
    [FocusTasks, FocusTerminal, FocusDiff, CloseWindow, QuitApp]
);

enum BackendMsg {
    StateUpdated(Box<DeskState>),
    StateError(String),
    SelectSession(String),
    PtyConnecting,
    PtyEvent(PtyEvent),
    PtyAttachFailed(String),
    DiffLoaded {
        session_id: String,
        result: Result<DiffResult, String>,
    },
}

enum PtyCommand {
    Input(String),
    Resize(u16, u16),
    Attach(Option<String>),
    Detach,
}

struct BackendController {
    runtime: Arc<Runtime>,
    desk_client: DeskClient,
    ui_tx: async_channel::Sender<BackendMsg>,
    pty_cmd_tx: tokio::sync::mpsc::UnboundedSender<PtyCommand>,
    realtime_slot: Arc<Mutex<Option<RealtimeHandle>>>,
}

impl BackendController {
    fn start(
        desk_client: DeskClient,
        initial_pty_id: Option<String>,
        binding_store: Option<PtyBindingStore>,
        session_id_hint: Option<String>,
        ui_tx: async_channel::Sender<BackendMsg>,
    ) -> Result<Self> {
        let runtime = Arc::new(
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()?,
        );
        let realtime_slot = Arc::new(Mutex::new(None));
        let (pty_cmd_tx, mut pty_cmd_rx) = tokio::sync::mpsc::unbounded_channel::<PtyCommand>();

        {
            let client = desk_client.clone();
            let tx = ui_tx.clone();
            let slot = realtime_slot.clone();
            runtime.spawn(async move {
                match RealtimeClient::new(client).start().await {
                    Ok(handle) => {
                        let mut rx = handle.state();
                        {
                            let initial = rx.borrow().clone();
                            let _ = tx.send(BackendMsg::StateUpdated(Box::new(initial))).await;
                        }
                        *slot.lock().expect("realtime slot") = Some(handle);
                        while rx.changed().await.is_ok() {
                            let next = rx.borrow().clone();
                            if tx.send(BackendMsg::StateUpdated(Box::new(next))).await.is_err() {
                                break;
                            }
                        }
                    }
                    Err(err) => {
                        let _ = tx.send(BackendMsg::StateError(err.to_string())).await;
                    }
                }
            });
        }

        {
            let client = desk_client.clone();
            let tx = ui_tx.clone();
            let store = binding_store.clone();
            let sid = session_id_hint.clone();
            runtime.spawn(async move {
                let mut active_pty: Option<PtyClient> = None;
                let mut current_target = initial_pty_id;
                let mut current_cols: u16 = 100;
                let mut current_rows: u16 = 30;

                if current_target.is_some() {
                    attach_target(
                        &client,
                        current_target.as_deref(),
                        current_cols,
                        current_rows,
                        &store,
                        sid.as_deref(),
                        &tx,
                        &mut active_pty,
                    )
                    .await;
                }

                while let Some(cmd) = pty_cmd_rx.recv().await {
                    match cmd {
                        PtyCommand::Input(data) => {
                            if let Some(pty) = &active_pty {
                                let _ = pty.send_input(data);
                            }
                        }
                        PtyCommand::Resize(cols, rows) => {
                            current_cols = cols;
                            current_rows = rows;
                            if let Some(pty) = &active_pty {
                                let _ = pty.resize(cols, rows);
                            }
                        }
                        PtyCommand::Attach(maybe_id) => {
                            if let Some(id) = maybe_id {
                                current_target = Some(id);
                            }
                            if let Some(prev) = active_pty.take() {
                                prev.detach().await;
                            }
                            attach_target(
                                &client,
                                current_target.as_deref(),
                                current_cols,
                                current_rows,
                                &store,
                                sid.as_deref(),
                                &tx,
                                &mut active_pty,
                            )
                            .await;
                        }
                        PtyCommand::Detach => {
                            if let Some(prev) = active_pty.take() {
                                prev.detach().await;
                            }
                            break;
                        }
                    }
                }

                if let Some(prev) = active_pty.take() {
                    prev.detach().await;
                }
            });
        }

        Ok(Self {
            runtime,
            desk_client,
            ui_tx,
            pty_cmd_tx,
            realtime_slot,
        })
    }

    fn request_diff(&self, session_id: String, scope: DiffScope) {
        let client = self.desk_client.clone();
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .post_session_diff(&session_id, &scope)
                .await
                .map_err(|e| e.to_string());
            let _ = tx
                .send(BackendMsg::DiffLoaded {
                    session_id,
                    result: res,
                })
                .await;
        });
    }

    fn shutdown(&self) {
        let _ = self.pty_cmd_tx.send(PtyCommand::Detach);
        if let Some(handle) = self.realtime_slot.lock().expect("realtime slot").take() {
            self.runtime.spawn(async move {
                handle.shutdown().await;
            });
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn attach_target(
    client: &DeskClient,
    target_pty_id: Option<&str>,
    cols: u16,
    rows: u16,
    store: &Option<PtyBindingStore>,
    session_id_hint: Option<&str>,
    ui_tx: &async_channel::Sender<BackendMsg>,
    active_pty: &mut Option<PtyClient>,
) {
    let Some(pty_id) = target_pty_id else {
        let _ = ui_tx
            .send(BackendMsg::PtyAttachFailed(
                "No --pty-id or saved --state-file binding provided".to_string(),
            ))
            .await;
        return;
    };

    let _ = ui_tx.send(BackendMsg::PtyConnecting).await;
    match PtyClient::attach_existing(client, pty_id, cols, rows).await {
        Ok((pty, mut rx)) => {
            if let Some(binding_store) = store {
                let _ = binding_store.set(
                    "default",
                    PtyBinding {
                        pty_id: pty.info().pty_id.clone(),
                        session_id: session_id_hint.map(str::to_string),
                        updated_at: None,
                    },
                );
            }
            *active_pty = Some(pty);
            let tx = ui_tx.clone();
            tokio::spawn(async move {
                while let Some(ev) = rx.recv().await {
                    if tx.send(BackendMsg::PtyEvent(ev)).await.is_err() {
                        break;
                    }
                }
            });
        }
        Err(err) => {
            let _ = ui_tx
                .send(BackendMsg::PtyAttachFailed(err.to_string()))
                .await;
        }
    }
}

struct DeskApp {
    task_pane: Entity<TaskListPane>,
    terminal_pane: Entity<TerminalPane>,
    diff_pane: Entity<DiffPane>,
    backend: Arc<BackendController>,
    bench: Arc<Mutex<BenchTracker>>,
    active_session_id: Option<String>,
    initial_diff_requested: bool,
}

impl DeskApp {
    fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        args: &Args,
        backend: Arc<BackendController>,
        bench: Arc<Mutex<BenchTracker>>,
        ui_rx: async_channel::Receiver<BackendMsg>,
    ) -> Self {
        let initial_diff_scope = match args.diff_scope {
            CliDiffScope::Session => DiffScopeChoice::Session,
            CliDiffScope::Uncommitted => DiffScopeChoice::Uncommitted,
        };

        let task_ui_tx = backend.ui_tx.clone();
        let task_pane = cx.new(|cx| {
            TaskListPane::new(
                cx,
                Arc::new(move |sid| {
                    let _ = task_ui_tx.try_send(BackendMsg::SelectSession(sid));
                }),
            )
        });

        let pty_input_tx = backend.pty_cmd_tx.clone();
        let pty_resize_tx = backend.pty_cmd_tx.clone();
        let pty_retry_tx = backend.pty_cmd_tx.clone();
        let terminal_pane = cx.new(|cx| {
            TerminalPane::new(
                cx,
                Arc::new(move |data| {
                    let _ = pty_input_tx.send(PtyCommand::Input(data));
                }),
                Arc::new(move |cols, rows| {
                    let _ = pty_resize_tx.send(PtyCommand::Resize(cols, rows));
                }),
                Arc::new(move || {
                    let _ = pty_retry_tx.send(PtyCommand::Attach(None));
                }),
            )
        });

        let diff_backend = backend.clone();
        let diff_session_slot: Arc<Mutex<Option<String>>> =
            Arc::new(Mutex::new(args.session_id.clone()));
        let diff_session_for_reload = diff_session_slot.clone();
        let diff_pane = cx.new(|cx| {
            DiffPane::new(
                cx,
                initial_diff_scope,
                Arc::new(move |scope_choice, turn_id| {
                    if let Some(sid) = diff_session_for_reload.lock().expect("sid").clone() {
                        let scope = to_proto_scope(scope_choice, turn_id);
                        diff_backend.request_diff(sid, scope);
                    }
                }),
            )
        });

        if let Some(sid) = &args.session_id {
            let scope = to_proto_scope(initial_diff_scope, None);
            backend.request_diff(sid.clone(), scope);
        }

        terminal_pane.read(cx).focus_handle.focus(window);

        cx.spawn(async move |this, cx| {
            while let Ok(msg) = ui_rx.recv().await {
                let updated = this.update(cx, |app, cx| {
                    app.handle_backend_msg(msg, &diff_session_slot, cx);
                });
                if updated.is_err() {
                    break;
                }
            }
        })
        .detach();

        if let Some(quit_ms) = args.auto_quit_after_ms {
            let bench_on_quit = bench.clone();
            let backend_on_quit = backend.clone();
            cx.spawn(async move |_this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(quit_ms))
                    .await;
                bench_on_quit.lock().expect("bench").flush();
                backend_on_quit.shutdown();
                let _ = cx.update(|cx| cx.quit());
            })
            .detach();
        }

        Self {
            task_pane,
            terminal_pane,
            diff_pane,
            backend,
            bench,
            active_session_id: args.session_id.clone(),
            initial_diff_requested: args.session_id.is_some(),
        }
    }

    fn handle_backend_msg(
        &mut self,
        msg: BackendMsg,
        diff_session_slot: &Arc<Mutex<Option<String>>>,
        cx: &mut Context<Self>,
    ) {
        match msg {
            BackendMsg::StateUpdated(state) => {
                let seq = state.last_seq;
                let ws_label = match state.connection {
                    ConnectionState::Disconnected => "disconnected",
                    ConnectionState::Connecting => "connecting",
                    ConnectionState::Open => "open",
                }
                .to_string();
                let resync_count = state.resync_count;
                let last_error = state.last_error.clone();

                let mut runs = Vec::new();
                let mut sessions = Vec::new();
                if let Some(snap) = &state.snapshot {
                    if let Some(af) = &snap.af {
                        for r in &af.runs {
                            runs.push(TaskRunItem {
                                run_id: r.run.clone(),
                                card_state: r.card_state.clone(),
                                desired: r
                                    .desired
                                    .clone()
                                    .unwrap_or_else(|| "-".to_string()),
                                worktree: r
                                    .worktree
                                    .clone()
                                    .unwrap_or_else(|| "-".to_string()),
                            });
                        }
                    }
                    for s in &snap.sessions {
                        let title = s
                            .title
                            .clone()
                            .filter(|t| !t.trim().is_empty())
                            .unwrap_or_else(|| s.purpose.clone());
                        sessions.push(TaskSessionItem {
                            id: s.id.clone(),
                            title: if title.is_empty() {
                                s.id.clone()
                            } else {
                                title
                            },
                            status: format!("{:?}", s.status).to_lowercase(),
                        });
                    }
                }

                if self.active_session_id.is_none()
                    && let Some(first_session) = sessions.first()
                {
                    let sid = first_session.id.clone();
                    self.active_session_id = Some(sid.clone());
                    *diff_session_slot.lock().expect("sid") = Some(sid.clone());
                    if !self.initial_diff_requested {
                        self.initial_diff_requested = true;
                        let scope_choice = self.diff_pane.read(cx).scope;
                        let scope = to_proto_scope(scope_choice, None);
                        self.backend.request_diff(sid, scope);
                    }
                }

                self.task_pane.update(cx, |pane, cx| {
                    pane.runs = runs;
                    pane.sessions = sessions;
                    pane.seq = seq;
                    pane.ws_state = ws_label;
                    pane.resync_count = resync_count;
                    pane.error_message = last_error;
                    if pane.active_session_id.is_none() {
                        pane.active_session_id = self.active_session_id.clone();
                    }
                    pane.clamp_selection();
                    cx.notify();
                });

                if state.snapshot.is_some() {
                    self.bench.lock().expect("bench").mark_task_list_ready(seq);
                } else {
                    self.bench.lock().expect("bench").update_seq(seq);
                }
                cx.notify();
            }
            BackendMsg::StateError(err) => {
                self.task_pane.update(cx, |pane, cx| {
                    pane.error_message = Some(err);
                    cx.notify();
                });
            }
            BackendMsg::SelectSession(sid) => {
                self.active_session_id = Some(sid.clone());
                *diff_session_slot.lock().expect("sid") = Some(sid.clone());
                let scope_choice = self.diff_pane.update(cx, |pane, cx| {
                    pane.session_id = Some(sid.clone());
                    pane.loading = true;
                    pane.error_message = None;
                    cx.notify();
                    pane.scope
                });
                let scope = to_proto_scope(scope_choice, None);
                self.backend.request_diff(sid, scope);
                cx.notify();
            }
            BackendMsg::PtyConnecting => {
                self.terminal_pane.update(cx, |pane, cx| {
                    pane.state.conn_state = TerminalConnState::Connecting;
                    cx.notify();
                });
            }
            BackendMsg::PtyAttachFailed(err) => {
                self.terminal_pane.update(cx, |pane, cx| {
                    pane.state.attached = false;
                    pane.state.conn_state = TerminalConnState::Error(err);
                    cx.notify();
                });
            }
            BackendMsg::PtyEvent(ev) => match ev {
                PtyEvent::Opened {
                    pty_id,
                    pid,
                    attached,
                } => {
                    self.bench
                        .lock()
                        .expect("bench")
                        .mark_pty_attached(&pty_id, pid as i64, attached);
                    self.terminal_pane.update(cx, |pane, cx| {
                        pane.state.ime.cancel_composition();
                        pane.state.pty_id = Some(pty_id);
                        pane.state.pid = Some(pid as i64);
                        pane.state.attached = attached;
                        pane.state.conn_state = TerminalConnState::Attached;
                        pane.state.exited_code = None;
                        cx.notify();
                    });
                }
                PtyEvent::Output { data, .. } => {
                    let visible_after = self.terminal_pane.update(cx, |pane, cx| {
                        pane.state.feed_output(&data);
                        cx.notify();
                        pane.state.visible_text()
                    });
                    let mut tracker = self.bench.lock().expect("bench");
                    let found = tracker.check_marker_in_text(&data)
                        || tracker.check_marker_in_text(&visible_after);
                    tracker.mark_pty_output(found);
                }
                PtyEvent::ScrollbackBoundary { .. } => {}
                PtyEvent::Exited { exit_code, .. } => {
                    self.terminal_pane.update(cx, |pane, cx| {
                        pane.state.exited_code = Some(exit_code);
                        cx.notify();
                    });
                }
                PtyEvent::Error { message } => {
                    self.terminal_pane.update(cx, |pane, cx| {
                        pane.state.conn_state = TerminalConnState::Error(message);
                        cx.notify();
                    });
                }
                PtyEvent::Closed => {
                    self.terminal_pane.update(cx, |pane, cx| {
                        if !matches!(pane.state.conn_state, TerminalConnState::Error(_)) {
                            pane.state.conn_state = TerminalConnState::Disconnected;
                        }
                        cx.notify();
                    });
                }
            },
            BackendMsg::DiffLoaded { session_id, result } => match result {
                Ok(diff) => {
                    let (file_count, line_count) = self.diff_pane.update(cx, |pane, cx| {
                        pane.session_id = Some(session_id);
                        pane.apply_result(diff);
                        let fc = pane.files.len();
                        let lc = pane.line_count;
                        cx.notify();
                        (fc, lc)
                    });
                    self.bench
                        .lock()
                        .expect("bench")
                        .mark_diff_loaded(file_count, line_count);
                }
                Err(err) => {
                    self.diff_pane.update(cx, |pane, cx| {
                        pane.loading = false;
                        pane.error_message = Some(err);
                        cx.notify();
                    });
                }
            },
        }
    }
}

fn to_proto_scope(choice: DiffScopeChoice, turn_id: Option<String>) -> DiffScope {
    match choice {
        DiffScopeChoice::Session => DiffScope::Session,
        DiffScopeChoice::Uncommitted => DiffScope::Uncommitted,
        DiffScopeChoice::Turn => match turn_id {
            Some(id) => DiffScope::Turn { turn_id: id },
            None => DiffScope::Session,
        },
    }
}

impl Render for DeskApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("desk-app-root")
            .on_action(cx.listener(|this, _: &FocusTasks, window, cx| {
                this.task_pane.read(cx).focus_handle.focus(window);
            }))
            .on_action(cx.listener(|this, _: &FocusTerminal, window, cx| {
                this.terminal_pane.read(cx).focus_handle.focus(window);
            }))
            .on_action(cx.listener(|this, _: &FocusDiff, window, cx| {
                this.diff_pane.read(cx).focus_handle.focus(window);
            }))
            .on_action(|_: &CloseWindow, window, _| {
                window.remove_window();
            })
            .on_action(|_: &QuitApp, _, cx| {
                cx.quit();
            })
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(0x0d1117))
            .text_color(rgb(0xe6ebf2))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .py_1p5()
                    .bg(rgb(0x161b22))
                    .border_b_1()
                    .border_color(rgb(0x2d333b))
                    .text_xs()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().text_color(rgb(0xf0f6fc)).child("AgentFlow Desk (GPUI)"))
                            .child(div().text_color(rgb(0x768390)).child(
                                self.active_session_id
                                    .clone()
                                    .unwrap_or_else(|| "no session".to_string()),
                            )),
                    )
                    .child(
                        div()
                            .text_color(rgb(0x8b949e))
                            .child("Cmd+1 Tasks · Cmd+2 Terminal · Cmd+3 Diff"),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_row()
                    .size_full()
                    .overflow_hidden()
                    .child(div().w(px(300.0)).h_full().child(self.task_pane.clone()))
                    .child(div().flex_1().h_full().child(self.terminal_pane.clone()))
                    .child(div().w(px(480.0)).h_full().child(self.diff_pane.clone())),
            )
    }
}

fn main() -> Result<()> {
    let args = Args::parse();
    let token = args.resolve_token()?;
    let config = DeskConfig::new(&args.url, &token)?;
    let desk_client = DeskClient::new(config)?;

    let binding_store = match &args.state_file {
        Some(path) => Some(PtyBindingStore::new(path)?),
        None => None,
    };

    let initial_pty_id = if let Some(explicit) = &args.pty_id {
        Some(explicit.clone())
    } else if let Some(store) = &binding_store {
        store.get("default")?.map(|b| b.pty_id)
    } else {
        None
    };

    let bench = Arc::new(Mutex::new(BenchTracker::new(
        args.bench_report.clone(),
        args.pty_marker.clone(),
    )));

    let (ui_tx, ui_rx) = async_channel::unbounded();
    let backend = Arc::new(BackendController::start(
        desk_client,
        initial_pty_id,
        binding_store,
        args.session_id.clone(),
        ui_tx,
    )?);

    let backend_for_quit = backend.clone();
    let bench_for_quit = bench.clone();
    let args_clone = args.clone();

    Application::new().run(move |cx: &mut App| {
        cx.bind_keys([
            KeyBinding::new("cmd-1", FocusTasks, None),
            KeyBinding::new("cmd-2", FocusTerminal, None),
            KeyBinding::new("cmd-3", FocusDiff, None),
            KeyBinding::new("cmd-w", CloseWindow, None),
            KeyBinding::new("cmd-q", QuitApp, None),
            KeyBinding::new("cmd-v", PasteClipboard, Some("TerminalPane")),
        ]);

        let backend_close = backend_for_quit.clone();
        let bench_close = bench_for_quit.clone();
        cx.on_window_closed(move |cx| {
            bench_close.lock().expect("bench").flush();
            backend_close.shutdown();
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        let bounds = Bounds::centered(None, size(px(1400.0), px(880.0)), cx);
        let backend_win = backend.clone();
        let bench_win = bench.clone();
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            move |window, cx| {
                cx.activate(true);
                bench_win.lock().expect("bench").mark_window_open();
                cx.new(|cx| {
                    DeskApp::new(
                        window,
                        cx,
                        &args_clone,
                        backend_win,
                        bench_win,
                        ui_rx,
                    )
                })
            },
        )
        .expect("open window");
    });

    Ok(())
}
