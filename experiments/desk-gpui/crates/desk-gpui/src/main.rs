mod backend;
mod bench;
mod bots_pane;
mod cli;
mod composer;
mod diff_pane;
mod genui_view;
mod icons;
mod ime;
mod inbox_pane;
mod new_session_modal;
mod server_host;
mod task_pane;
mod terminal;
mod theme;
mod thread_pane;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use clap::Parser;
use desk_protocol::{
    BotRunSummary, BotSummary, ConnectionState, DeskState, DiffScope, InboxItemStatus, PtyEvent,
    StartSessionOutcome, WalkthroughGraph,
};
use gpui::{
    App, Application, Bounds, Context, Entity, FontWeight, Hsla, KeyBinding, ParentElement, Styled,
    Window, WindowBounds, WindowOptions, actions, div, prelude::*, px, rgb, rgba, size,
};

use crate::backend::{
    BackendController, BackendMsg, PtyCommand, ResolvedConnection, open_in_browser,
    resolve_connection_sync,
};
use crate::bench::BenchTracker;
use crate::bots_pane::{
    BotListItemView, BotRunItemView, BotWalkthroughNodeView, BotWalkthroughView, BotsComposerPaste,
    BotsPane, BotsPaneCallbacks,
};
use crate::cli::{Args, CliDiffScope};
use crate::diff_pane::{DiffPane, DiffScopeChoice};
use crate::icons::{DeskAssets, IconName, icon_svg};
use crate::inbox_pane::{InboxItemView, InboxPane};
use crate::new_session_modal::{
    NewSessionModal, NewSessionPaste, ProjectOption, format_conflict_feedback,
};
use crate::task_pane::{TaskFilterPaste, TaskListPane, TaskRunItem, TaskSessionItem};
use crate::terminal::{PasteClipboard, TerminalConnState, TerminalPane};
use crate::theme::{ThemeMode, ThemePalette, danger_pill_colors, primary_action_style, radius};
use crate::thread_pane::{ComposerPaste, ThreadPane};

actions!(
    desk_app,
    [
        FocusTasks,
        FocusThread,
        FocusTerminal,
        FocusDiff,
        FocusInbox,
        FocusBots,
        FocusSearch,
        ToggleTheme,
        OpenWebUi,
        OpenNewSession,
        CloseWindow,
        QuitApp
    ]
);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CenterMode {
    Thread,
    Terminal,
    Inbox,
    Bots,
}

struct TerminalTabEntry {
    tab_id: u64,
    attach_gen: u64,
    label: String,
    slot_key: Option<String>,
    save_default: bool,
    target_pty_id: Option<String>,
    pane: Entity<TerminalPane>,
}

const NAV_RAIL_WIDTH_PX: f32 = 56.0;
const TOP_HEADER_HEIGHT_PX: f32 = 44.0;
const STATUS_BAR_HEIGHT_PX: f32 = 26.0;
const TASK_PANE_WIDTH_PX: f32 = 260.0;
const DIFF_PANE_WIDTH_PX: f32 = 380.0;

struct DeskApp {
    args: Args,
    task_pane: Entity<TaskListPane>,
    thread_pane: Entity<ThreadPane>,
    inbox_pane: Entity<InboxPane>,
    bots_pane: Entity<BotsPane>,
    diff_pane: Entity<DiffPane>,
    new_session_modal: Entity<NewSessionModal>,
    show_new_session_modal: bool,
    pending_modal_focus: bool,
    terminal_tabs: Vec<TerminalTabEntry>,
    active_tab_id: Option<u64>,
    next_tab_id: u64,
    next_attach_gen: u64,
    thread_gen: Arc<AtomicU64>,
    diff_gen: Arc<AtomicU64>,
    center_mode: CenterMode,
    last_session_mode: CenterMode,
    show_diff_pane: bool,
    diff_manual_override: Option<bool>,
    diff_file_count: usize,
    theme_mode: ThemeMode,
    backend: Arc<BackendController>,
    bench: Arc<Mutex<BenchTracker>>,
    bench_enabled: bool,
    first_pty_output_marked: bool,
    pty_marker_marked: bool,
    task_ready_scheduled: bool,
    pending_task_ready_seq: Option<u64>,
    diff_loaded_scheduled: bool,
    pending_diff_loaded: Option<(usize, usize)>,
    active_session_id: Option<String>,
    active_bot_id: Option<String>,
    bots_count: usize,
    bots_estop: bool,
    initial_session_loaded: bool,
    pty_bootstrap_done: bool,
    server_error: Option<String>,
    is_standalone_server: bool,
}

impl DeskApp {
    #[allow(clippy::too_many_arguments)]
    fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        args: &Args,
        backend: Arc<BackendController>,
        bench: Arc<Mutex<BenchTracker>>,
        ui_rx: async_channel::Receiver<BackendMsg>,
        initial_server_error: Option<String>,
        initial_is_standalone: bool,
    ) -> Self {
        let initial_diff_scope = match args.diff_scope {
            CliDiffScope::Session => DiffScopeChoice::Session,
            CliDiffScope::Uncommitted => DiffScopeChoice::Uncommitted,
        };

        let task_ui_tx = backend.ui_tx.clone();
        let task_new_tx = backend.ui_tx.clone();
        let task_pane = cx.new(|cx| {
            TaskListPane::new(
                cx,
                Arc::new(move |sid| {
                    let _ = task_ui_tx.try_send(BackendMsg::SelectSession(sid));
                }),
                Arc::new(move || {
                    let _ = task_new_tx.try_send(BackendMsg::OpenNewSessionModal);
                }),
            )
        });

        let session_slot: Arc<Mutex<Option<String>>> =
            Arc::new(Mutex::new(args.session_id.clone()));

        let backend_for_send = backend.clone();
        let sid_for_send = session_slot.clone();
        let backend_for_interrupt = backend.clone();
        let sid_for_interrupt = session_slot.clone();
        let backend_for_stop = backend.clone();
        let sid_for_stop = session_slot.clone();
        let thread_pane = cx.new(|cx| {
            ThreadPane::new(
                cx,
                Arc::new(move |text| {
                    if let Some(sid) = sid_for_send.lock().expect("sid").clone() {
                        backend_for_send.send_message(sid, text);
                    }
                }),
                Arc::new(move || {
                    if let Some(sid) = sid_for_interrupt.lock().expect("sid").clone() {
                        backend_for_interrupt.interrupt_session(sid);
                    }
                }),
                Arc::new(move || {
                    if let Some(sid) = sid_for_stop.lock().expect("sid").clone() {
                        backend_for_stop.stop_session(sid);
                    }
                }),
            )
        });

        let backend_for_decide = backend.clone();
        let backend_for_dismiss = backend.clone();
        let jump_ui_tx = backend.ui_tx.clone();
        let inbox_pane = cx.new(|cx| {
            InboxPane::new(
                cx,
                Arc::new(move |item, approve| {
                    backend_for_decide.decide_inbox(item, approve);
                }),
                Arc::new(move |id| {
                    backend_for_dismiss.dismiss_inbox(id);
                }),
                Arc::new(move |sid| {
                    let _ = jump_ui_tx.try_send(BackendMsg::SelectSession(sid));
                }),
            )
        });

        let bot_select_tx = backend.ui_tx.clone();
        let backend_for_bot_run = backend.clone();
        let backend_for_bot_state = backend.clone();
        let backend_for_bot_estop = backend.clone();
        let backend_for_bot_refresh = backend.clone();
        let backend_for_bot_web = backend.clone();
        let backend_for_bot_genui = backend.clone();
        let bot_web_err_tx = backend.ui_tx.clone();
        let bots_pane = cx.new(|cx| {
            BotsPane::new(
                cx,
                BotsPaneCallbacks {
                    on_select_bot: Arc::new(move |bot_id| {
                        let _ = bot_select_tx.try_send(BackendMsg::SelectBot(bot_id));
                    }),
                    on_run_prompt: Arc::new(move |bot_id, prompt| {
                        backend_for_bot_run.run_bot_prompt(bot_id, prompt);
                    }),
                    on_toggle_state: Arc::new(move |bot_id, next_state| {
                        backend_for_bot_state.toggle_bot_state(bot_id, next_state);
                    }),
                    on_toggle_estop: Arc::new(move |active| {
                        backend_for_bot_estop.toggle_bots_estop(active);
                    }),
                    on_refresh: Arc::new(move || {
                        backend_for_bot_refresh.refresh_bots();
                    }),
                    on_open_web_bots: Arc::new(move || {
                        let Some(base_url) = backend_for_bot_web.current_base_url() else {
                            let _ = bot_web_err_tx.try_send(BackendMsg::BotsError(Some(
                                "Not connected to Desk server".to_string(),
                            )));
                            return;
                        };
                        let url = format!("{base_url}/bots");
                        if let Err(err) = open_in_browser(&url) {
                            let _ = bot_web_err_tx
                                .try_send(BackendMsg::BotsError(Some(err.to_string())));
                        }
                    }),
                    on_submit_genui: Arc::new(move |bot_id, block_id, values| {
                        backend_for_bot_genui.submit_bot_genui(bot_id, block_id, values);
                    }),
                },
            )
        });

        let diff_backend = backend.clone();
        let sid_for_diff = session_slot.clone();
        let diff_gen = Arc::new(AtomicU64::new(0));
        let diff_gen_cb = diff_gen.clone();
        let diff_pane = cx.new(|cx| {
            DiffPane::new(
                cx,
                initial_diff_scope,
                Arc::new(move |scope_choice, turn_id| {
                    if let Some(sid) = sid_for_diff.lock().expect("sid").clone() {
                        let attach_gen = diff_gen_cb.fetch_add(1, Ordering::Relaxed) + 1;
                        let scope = to_proto_scope(scope_choice, turn_id);
                        diff_backend.request_diff(sid, attach_gen, scope);
                    }
                }),
            )
        });

        let backend_for_modal = backend.clone();
        let modal_close_tx = backend.ui_tx.clone();
        let new_session_modal = cx.new(|cx| {
            NewSessionModal::new(
                cx,
                Arc::new(move |submit| {
                    backend_for_modal.start_session(submit);
                }),
                Arc::new(move || {
                    let _ = modal_close_tx
                        .try_send(BackendMsg::SessionStarted(Ok(StartSessionOutcome::Skipped)));
                }),
            )
        });

        let center_mode = if args.pty_id.is_some() {
            CenterMode::Terminal
        } else {
            CenterMode::Thread
        };

        let bench_enabled = bench.lock().expect("bench").has_output_path();
        let thread_gen = Arc::new(AtomicU64::new(0));
        let initial_show_diff = args.bench_report.is_some();

        let mut app = Self {
            args: args.clone(),
            task_pane,
            thread_pane,
            inbox_pane,
            bots_pane,
            diff_pane,
            new_session_modal,
            show_new_session_modal: false,
            pending_modal_focus: false,
            terminal_tabs: Vec::new(),
            active_tab_id: None,
            next_tab_id: 1,
            next_attach_gen: 1,
            thread_gen,
            diff_gen,
            center_mode,
            last_session_mode: center_mode,
            show_diff_pane: initial_show_diff,
            diff_manual_override: None,
            diff_file_count: 0,
            theme_mode: ThemeMode::Dark,
            backend: backend.clone(),
            bench: bench.clone(),
            bench_enabled,
            first_pty_output_marked: false,
            pty_marker_marked: false,
            task_ready_scheduled: false,
            pending_task_ready_seq: None,
            diff_loaded_scheduled: false,
            pending_diff_loaded: None,
            active_session_id: args.session_id.clone(),
            active_bot_id: None,
            bots_count: 0,
            bots_estop: false,
            initial_session_loaded: args.session_id.is_some(),
            pty_bootstrap_done: false,
            server_error: initial_server_error.clone(),
            is_standalone_server: initial_is_standalone,
        };

        if let Some(sid) = args.session_id.clone()
            && initial_server_error.is_none()
        {
            app.load_session_surfaces(&sid, cx);
        }

        if initial_server_error.is_none() {
            app.backend.refresh_bots();
        }

        if initial_server_error.is_none()
            && (args.pty_id.is_some() || args.session_id.is_some() || app.has_default_binding())
        {
            app.bootstrap_terminal_tabs(args.session_id.as_deref(), cx);
        } else {
            app.ensure_placeholder_tab(cx);
        }

        match app.center_mode {
            CenterMode::Thread => app.thread_pane.read(cx).focus_handle.focus(window),
            CenterMode::Terminal => {
                if let Some(tab) = app.active_tab() {
                    tab.pane.read(cx).focus_handle.focus(window);
                }
            }
            CenterMode::Inbox => app.inbox_pane.read(cx).focus_handle.focus(window),
            CenterMode::Bots => {
                app.bots_pane
                    .update(cx, |p, cx| p.focus_composer(window, cx));
            }
        }

        cx.spawn(async move |this, cx| {
            while let Ok(msg) = ui_rx.recv().await {
                let updated = this.update(cx, |app, cx| {
                    app.handle_backend_msg(msg, &session_slot, cx);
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

        app
    }

    fn alloc_pty_gen(&mut self) -> u64 {
        let attach_gen = self.next_attach_gen;
        self.next_attach_gen += 1;
        attach_gen
    }

    fn alloc_tab(
        &mut self,
        label: String,
        slot_key: Option<String>,
        save_default: bool,
        target_pty_id: Option<String>,
        attach_gen: u64,
        cx: &mut Context<Self>,
    ) -> u64 {
        let tab_id = self.next_tab_id;
        self.next_tab_id += 1;

        let pty_input_tx = self.backend.pty_cmd_tx.clone();
        let pty_resize_tx = self.backend.pty_cmd_tx.clone();
        let retry_ui_tx = self.backend.ui_tx.clone();
        let theme_mode = self.theme_mode;

        let pane = cx.new(|cx| {
            let mut pane = TerminalPane::new(
                cx,
                Arc::new(move |data| {
                    let _ = pty_input_tx.send(PtyCommand::Input { tab_id, data });
                }),
                Arc::new(move |cols, rows| {
                    let _ = pty_resize_tx.send(PtyCommand::Resize { tab_id, cols, rows });
                }),
                Arc::new(move || {
                    let _ = retry_ui_tx.try_send(BackendMsg::RetryTerminalTab(tab_id));
                }),
            );
            pane.theme_mode = theme_mode;
            pane
        });

        self.terminal_tabs.push(TerminalTabEntry {
            tab_id,
            attach_gen,
            label,
            slot_key,
            save_default,
            target_pty_id,
            pane,
        });
        if self.active_tab_id.is_none() {
            self.active_tab_id = Some(tab_id);
        }
        self.bench
            .lock()
            .expect("bench")
            .set_terminal_tab_count(self.terminal_tabs.len());
        tab_id
    }

    fn has_default_binding(&self) -> bool {
        if self.args.session_id.is_some() {
            return false;
        }
        self.backend
            .binding_store()
            .and_then(|s| s.get("default").ok().flatten())
            .is_some()
    }

    fn ensure_placeholder_tab(&mut self, cx: &mut Context<Self>) {
        if self.terminal_tabs.is_empty() {
            let attach_gen = self.alloc_pty_gen();
            let tab_id = self.alloc_tab("PTY 1".to_string(), None, false, None, attach_gen, cx);
            self.active_tab_id = Some(tab_id);
        }
    }

    fn clear_empty_placeholder(&mut self, cx: &mut Context<Self>) {
        let only_empty_placeholder = self.terminal_tabs.len() == 1
            && self.terminal_tabs[0].target_pty_id.is_none()
            && self.terminal_tabs[0].pane.read(cx).state.pty_id.is_none();
        if only_empty_placeholder {
            self.terminal_tabs.clear();
            self.active_tab_id = None;
        }
    }

    fn bootstrap_terminal_tabs(&mut self, session_id: Option<&str>, cx: &mut Context<Self>) {
        if self.pty_bootstrap_done {
            return;
        }
        self.pty_bootstrap_done = true;

        if let Some(explicit_pty_id) = self.args.pty_id.clone() {
            self.clear_empty_placeholder(cx);
            let attach_gen = self.alloc_pty_gen();
            let slot_key = session_id.map(|sid| format!("session:{sid}:tab-0"));
            let tab_id = self.alloc_tab(
                short_pty_label(&explicit_pty_id),
                slot_key.clone(),
                true,
                Some(explicit_pty_id.clone()),
                attach_gen,
                cx,
            );
            self.active_tab_id = Some(tab_id);
            let _ = self.backend.pty_cmd_tx.send(PtyCommand::AttachExisting {
                tab_id,
                attach_gen,
                pty_id: explicit_pty_id,
                slot_key,
                session_id: session_id.map(str::to_string),
                save_default: true,
            });
            return;
        }

        if let Some(store) = self.backend.binding_store()
            && let Ok(all) = store.list()
        {
            let mut matched: Vec<(String, desk_protocol::PtyBinding)> = Vec::new();
            if let Some(sid) = session_id {
                let prefix = format!("session:{sid}:");
                for (k, v) in &all {
                    if k.starts_with(&prefix) {
                        matched.push((k.clone(), v.clone()));
                    }
                }
            }
            if matched.is_empty()
                && self.args.session_id.is_none()
                && let Some(def) = all.get("default")
            {
                let slot = session_id
                    .map(|sid| format!("session:{sid}:tab-0"))
                    .or_else(|| Some("default".to_string()));
                matched.push((slot.unwrap_or_else(|| "default".to_string()), def.clone()));
            }

            if !matched.is_empty() {
                self.clear_empty_placeholder(cx);
                for (ix, (slot_key, binding)) in matched.into_iter().enumerate() {
                    let save_default = ix == 0;
                    let attach_gen = self.alloc_pty_gen();
                    let tab_id = self.alloc_tab(
                        short_pty_label(&binding.pty_id),
                        Some(slot_key.clone()),
                        save_default,
                        Some(binding.pty_id.clone()),
                        attach_gen,
                        cx,
                    );
                    if ix == 0 {
                        self.active_tab_id = Some(tab_id);
                    }
                    let _ = self.backend.pty_cmd_tx.send(PtyCommand::AttachExisting {
                        tab_id,
                        attach_gen,
                        pty_id: binding.pty_id,
                        slot_key: Some(slot_key),
                        session_id: binding
                            .session_id
                            .or_else(|| session_id.map(str::to_string)),
                        save_default,
                    });
                }
                return;
            }
        }

        self.ensure_placeholder_tab(cx);
    }

    fn open_new_terminal_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.terminal_tabs.len() == 1
            && self.terminal_tabs[0].target_pty_id.is_none()
            && self.terminal_tabs[0].pane.read(cx).state.pty_id.is_none()
        {
            let attach_gen = self.alloc_pty_gen();
            let tab_id = self.terminal_tabs[0].tab_id;
            let sid = self.active_session_id.clone();
            let slot_key = sid
                .as_deref()
                .map(|s| format!("session:{s}:tab-{tab_id}"))
                .or_else(|| Some("default".to_string()));
            self.terminal_tabs[0].attach_gen = attach_gen;
            self.terminal_tabs[0].slot_key = slot_key.clone();
            self.terminal_tabs[0].save_default = true;
            let _ = self.backend.pty_cmd_tx.send(PtyCommand::OpenNew {
                tab_id,
                attach_gen,
                session_id: sid,
                slot_key,
                save_default: true,
            });
            self.center_mode = CenterMode::Terminal;
            self.last_session_mode = CenterMode::Terminal;
            self.terminal_tabs[0]
                .pane
                .read(cx)
                .focus_handle
                .focus(window);
            cx.notify();
            return;
        }

        let sid = self.active_session_id.clone();
        let next_id = self.next_tab_id;
        let attach_gen = self.alloc_pty_gen();
        let slot_key = sid.as_deref().map(|s| format!("session:{s}:tab-{next_id}"));
        let tab_id = self.alloc_tab(
            format!("PTY {next_id}"),
            slot_key.clone(),
            false,
            None,
            attach_gen,
            cx,
        );
        self.active_tab_id = Some(tab_id);
        self.center_mode = CenterMode::Terminal;
        self.last_session_mode = CenterMode::Terminal;
        let _ = self.backend.pty_cmd_tx.send(PtyCommand::OpenNew {
            tab_id,
            attach_gen,
            session_id: sid,
            slot_key,
            save_default: false,
        });
        if let Some(tab) = self.active_tab() {
            tab.pane.read(cx).focus_handle.focus(window);
        }
        cx.notify();
    }

    fn detach_terminal_tab(&mut self, tab_id: u64, cx: &mut Context<Self>) {
        let Some(pos) = self.terminal_tabs.iter().position(|t| t.tab_id == tab_id) else {
            return;
        };
        let removed = self.terminal_tabs.remove(pos);
        let attach_gen = self.alloc_pty_gen();
        let _ = self.backend.pty_cmd_tx.send(PtyCommand::DetachTab {
            tab_id,
            attach_gen,
            remove_slot: removed.slot_key,
        });
        if self.active_tab_id == Some(tab_id) {
            self.active_tab_id = self.terminal_tabs.first().map(|t| t.tab_id);
        }
        self.ensure_placeholder_tab(cx);
        self.bench
            .lock()
            .expect("bench")
            .set_terminal_tab_count(self.terminal_tabs.len());
        cx.notify();
    }

    fn kill_active_pty(&mut self, cx: &mut Context<Self>) {
        let Some(tab_id) = self.active_tab_id else {
            return;
        };
        let attach_gen = self.alloc_pty_gen();
        let Some(tab) = self.terminal_tabs.iter_mut().find(|t| t.tab_id == tab_id) else {
            return;
        };
        tab.attach_gen = attach_gen;
        let remove_slot = tab.slot_key.clone();
        tab.pane.update(cx, |pane, cx| {
            pane.state.conn_state = TerminalConnState::Disconnected;
            pane.state.attached = false;
            cx.notify();
        });
        let _ = self.backend.pty_cmd_tx.send(PtyCommand::KillTab {
            tab_id,
            attach_gen,
            remove_slot,
        });
    }

    fn active_tab(&self) -> Option<&TerminalTabEntry> {
        self.active_tab_id
            .and_then(|id| self.terminal_tabs.iter().find(|t| t.tab_id == id))
    }

    fn open_new_session_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_new_session_modal = true;
        self.new_session_modal.update(cx, |modal, cx| {
            modal.state.error_message = None;
            modal.state.submitting = false;
            modal.focus_handle.focus(window);
            cx.notify();
        });
        cx.notify();
    }

    fn load_session_surfaces(&mut self, sid: &str, cx: &mut Context<Self>) {
        let d_gen = self.diff_gen.fetch_add(1, Ordering::Relaxed) + 1;
        let t_gen = self.thread_gen.fetch_add(1, Ordering::Relaxed) + 1;
        self.diff_file_count = 0;
        self.diff_manual_override = None;
        if !self.bench_enabled {
            self.show_diff_pane = false;
        }
        let scope_choice = self.diff_pane.update(cx, |pane, cx| {
            pane.begin_session_load(sid);
            cx.notify();
            pane.scope
        });
        self.thread_pane.update(cx, |pane, cx| {
            pane.begin_session_load(sid);
            cx.notify();
        });
        self.backend
            .request_diff(sid.to_string(), d_gen, to_proto_scope(scope_choice, None));
        self.backend.request_thread(sid.to_string(), t_gen);
    }

    fn handle_backend_msg(
        &mut self,
        msg: BackendMsg,
        session_slot: &Arc<Mutex<Option<String>>>,
        cx: &mut Context<Self>,
    ) {
        match msg {
            BackendMsg::ServerReady {
                auto_discovered,
                is_standalone,
            } => {
                self.server_error = None;
                self.is_standalone_server = is_standalone;
                self.bench
                    .lock()
                    .expect("bench")
                    .mark_auto_discovered(auto_discovered);
                let sid_copy = self.active_session_id.clone();
                self.bootstrap_terminal_tabs(sid_copy.as_deref(), cx);
                self.backend.refresh_bots();
                cx.notify();
            }
            BackendMsg::ServerDiscoveryFailed(err) => {
                self.server_error = Some(err);
                cx.notify();
            }
            BackendMsg::StateUpdated(state) => {
                self.apply_desk_state(*state, session_slot, cx);
            }
            BackendMsg::StateError(err) => {
                self.task_pane.update(cx, |pane, cx| {
                    pane.error_message = Some(err);
                    cx.notify();
                });
            }
            BackendMsg::RealtimeResynced => {
                if let Some(sid) = self.active_session_id.clone() {
                    let t_gen = self.thread_gen.fetch_add(1, Ordering::Relaxed) + 1;
                    self.backend.request_thread(sid, t_gen);
                }
            }
            BackendMsg::SelectSession(sid) => {
                let changed = self.active_session_id.as_deref() != Some(sid.as_str());
                self.active_session_id = Some(sid.clone());
                *session_slot.lock().expect("sid") = Some(sid.clone());
                self.task_pane.update(cx, |pane, cx| {
                    pane.active_session_id = Some(sid.clone());
                    cx.notify();
                });
                if changed {
                    self.load_session_surfaces(&sid, cx);
                    if !self.pty_bootstrap_done {
                        self.bootstrap_terminal_tabs(Some(&sid), cx);
                    }
                } else {
                    let t_gen = self.thread_gen.fetch_add(1, Ordering::Relaxed) + 1;
                    self.backend.request_thread(sid, t_gen);
                }
                if matches!(self.center_mode, CenterMode::Inbox | CenterMode::Bots) {
                    self.center_mode = CenterMode::Thread;
                    self.last_session_mode = CenterMode::Thread;
                }
                cx.notify();
            }
            BackendMsg::SessionTranscriptChanged(sid) => {
                if self.active_session_id.as_deref() == Some(sid.as_str()) {
                    let t_gen = self.thread_gen.fetch_add(1, Ordering::Relaxed) + 1;
                    self.backend.request_thread(sid, t_gen);
                }
            }
            BackendMsg::ThreadLoaded {
                session_id,
                generation,
                result,
            } => {
                if self.active_session_id.as_deref() != Some(session_id.as_str())
                    || generation != self.thread_gen.load(Ordering::Relaxed)
                {
                    return;
                }
                match result {
                    Ok((title, status, items, raw_count)) => {
                        self.thread_pane.update(cx, |pane, cx| {
                            pane.session_id = Some(session_id.clone());
                            pane.session_title = title;
                            pane.session_status = status;
                            pane.set_items(session_id, items);
                            pane.error_message = None;
                            cx.notify();
                        });
                        self.bench
                            .lock()
                            .expect("bench")
                            .mark_thread_loaded(raw_count);
                    }
                    Err(err) => {
                        self.thread_pane.update(cx, |pane, cx| {
                            pane.loading = false;
                            pane.error_message = Some(err);
                            cx.notify();
                        });
                    }
                }
            }
            BackendMsg::MessageSent {
                session_id,
                draft,
                result,
            } => {
                let is_active = self.active_session_id.as_deref() == Some(session_id.as_str());
                self.thread_pane.update(cx, |pane, cx| {
                    pane.sending = false;
                    if let Err(err) = &result {
                        if is_active {
                            pane.restore_failed_draft(&draft);
                        }
                        pane.error_message = Some(err.clone());
                    }
                    cx.notify();
                });
                if result.is_ok() && is_active {
                    let t_gen = self.thread_gen.fetch_add(1, Ordering::Relaxed) + 1;
                    self.backend.request_thread(session_id, t_gen);
                }
            }
            BackendMsg::InboxActionResult(result) => {
                self.inbox_pane.update(cx, |pane, cx| {
                    pane.busy_item_id = None;
                    pane.error_message = result.err();
                    cx.notify();
                });
            }
            BackendMsg::OpenNewSessionModal => {
                self.show_new_session_modal = true;
                self.pending_modal_focus = true;
                self.new_session_modal.update(cx, |modal, cx| {
                    modal.state.error_message = None;
                    modal.state.submitting = false;
                    cx.notify();
                });
                cx.notify();
            }
            BackendMsg::SessionStarted(result) => match result {
                Ok(StartSessionOutcome::Started { session_id, .. })
                | Ok(StartSessionOutcome::Queued { session_id, .. })
                | Ok(StartSessionOutcome::Joined { session_id }) => {
                    self.show_new_session_modal = false;
                    self.new_session_modal.update(cx, |m, _| {
                        m.state.clear_after_submit();
                    });
                    self.active_session_id = Some(session_id.clone());
                    *session_slot.lock().expect("sid") = Some(session_id.clone());
                    self.task_pane.update(cx, |pane, cx| {
                        pane.active_session_id = Some(session_id.clone());
                        cx.notify();
                    });
                    self.center_mode = CenterMode::Thread;
                    self.last_session_mode = CenterMode::Thread;
                    self.load_session_surfaces(&session_id, cx);
                    cx.notify();
                }
                Ok(StartSessionOutcome::Skipped) => {
                    self.show_new_session_modal = false;
                    self.new_session_modal.update(cx, |m, _| {
                        m.state.submitting = false;
                    });
                    cx.notify();
                }
                Ok(StartSessionOutcome::Conflict {
                    existing,
                    conflict_id,
                }) => {
                    let first = existing.first();
                    let msg = format_conflict_feedback(
                        first
                            .map(|w| w.purpose.as_str())
                            .unwrap_or("Overlapping work"),
                        first.and_then(|w| w.session_id.as_deref()),
                        conflict_id
                            .as_deref()
                            .or_else(|| first.map(|w| w.kind.as_str())),
                    );
                    self.new_session_modal.update(cx, |m, cx| {
                        m.state.submitting = false;
                        m.state.error_message = Some(msg);
                        cx.notify();
                    });
                }
                Err(err) => {
                    self.new_session_modal.update(cx, |m, cx| {
                        m.state.submitting = false;
                        m.state.error_message = Some(err);
                        cx.notify();
                    });
                }
            },
            BackendMsg::RetryTerminalTab(tab_id) => {
                let attach_gen = self.alloc_pty_gen();
                let Some(tab) = self.terminal_tabs.iter_mut().find(|t| t.tab_id == tab_id) else {
                    return;
                };
                let Some(pty_id) = tab.target_pty_id.clone() else {
                    tab.pane.update(cx, |pane, cx| {
                        pane.state.conn_state = TerminalConnState::Error(
                            "No target ptyId bound to this tab".to_string(),
                        );
                        cx.notify();
                    });
                    return;
                };
                tab.attach_gen = attach_gen;
                let slot_key = tab.slot_key.clone();
                let save_default = tab.save_default;
                let session_id = self.active_session_id.clone();
                tab.pane.update(cx, |pane, cx| {
                    pane.state.reset_terminal();
                    pane.state.conn_state = TerminalConnState::Connecting;
                    cx.notify();
                });
                let _ = self.backend.pty_cmd_tx.send(PtyCommand::AttachExisting {
                    tab_id,
                    attach_gen,
                    pty_id,
                    slot_key,
                    session_id,
                    save_default,
                });
            }
            BackendMsg::PtyConnecting { tab_id, attach_gen } => {
                if let Some(tab) = self
                    .terminal_tabs
                    .iter()
                    .find(|t| t.tab_id == tab_id && t.attach_gen == attach_gen)
                {
                    tab.pane.update(cx, |pane, cx| {
                        pane.state.conn_state = TerminalConnState::Connecting;
                        cx.notify();
                    });
                }
            }
            BackendMsg::PtyAttachFailed {
                tab_id,
                attach_gen,
                error,
            } => {
                if let Some(tab) = self
                    .terminal_tabs
                    .iter()
                    .find(|t| t.tab_id == tab_id && t.attach_gen == attach_gen)
                {
                    tab.pane.update(cx, |pane, cx| {
                        pane.state.attached = false;
                        pane.state.conn_state = TerminalConnState::Error(error);
                        cx.notify();
                    });
                }
            }
            BackendMsg::PtyEvent {
                tab_id,
                attach_gen,
                event,
            } => {
                self.handle_pty_event(tab_id, attach_gen, event, cx);
            }
            BackendMsg::PtyKillCompleted { tab_id, error } => {
                if let Some(err) = error {
                    if let Some(tab) = self.terminal_tabs.iter().find(|t| t.tab_id == tab_id) {
                        tab.pane.update(cx, |pane, cx| {
                            pane.state.conn_state = TerminalConnState::Error(err);
                            cx.notify();
                        });
                    }
                    return;
                }
                if let Some(pos) = self.terminal_tabs.iter().position(|t| t.tab_id == tab_id) {
                    self.terminal_tabs.remove(pos);
                    if self.active_tab_id == Some(tab_id) {
                        self.active_tab_id = self.terminal_tabs.first().map(|t| t.tab_id);
                    }
                    self.ensure_placeholder_tab(cx);
                    self.bench
                        .lock()
                        .expect("bench")
                        .set_terminal_tab_count(self.terminal_tabs.len());
                    cx.notify();
                }
            }
            BackendMsg::DiffLoaded {
                session_id,
                generation,
                result,
            } => {
                if self.active_session_id.as_deref() != Some(session_id.as_str())
                    || generation != self.diff_gen.load(Ordering::Relaxed)
                {
                    return;
                }
                match result {
                    Ok(diff) => {
                        let (file_count, line_count) = self.diff_pane.update(cx, |pane, cx| {
                            pane.apply_result(session_id, diff);
                            let fc = pane.files.len();
                            let lc = pane.line_count;
                            cx.notify();
                            (fc, lc)
                        });
                        self.diff_file_count = file_count;
                        self.show_diff_pane = should_show_diff_after_load(
                            self.bench_enabled,
                            self.diff_manual_override,
                            file_count,
                        );
                        if !self.diff_loaded_scheduled {
                            self.diff_loaded_scheduled = true;
                            self.pending_diff_loaded = Some((file_count, line_count));
                        }
                        cx.notify();
                    }
                    Err(err) => {
                        self.diff_pane.update(cx, |pane, cx| {
                            pane.loading = false;
                            pane.error_message = Some(err);
                            cx.notify();
                        });
                    }
                }
            }
            BackendMsg::SelectBot(bot_id) => {
                self.active_bot_id = Some(bot_id.clone());
                self.backend.load_bot_scope(bot_id);
                cx.notify();
            }
            BackendMsg::BotsLoaded { estop, bots } => {
                self.bots_estop = estop;
                self.bots_count = bots.len();
                let next_selected = self
                    .active_bot_id
                    .as_ref()
                    .filter(|id| bots.iter().any(|b| &b.bot_id == *id))
                    .cloned()
                    .or_else(|| {
                        bots.iter()
                            .find(|b| b.is_primary())
                            .map(|b| b.bot_id.clone())
                    })
                    .or_else(|| bots.first().map(|b| b.bot_id.clone()));
                self.active_bot_id = next_selected.clone();
                let views: Vec<BotListItemView> =
                    bots.into_iter().map(bot_summary_to_view).collect();
                self.bots_pane.update(cx, |pane, cx| {
                    pane.set_estop(estop, cx);
                    pane.set_bots(views, next_selected, cx);
                    pane.set_error(None, cx);
                });
                cx.notify();
            }
            BackendMsg::BotScopeLoaded {
                bot_id,
                runs,
                walkthrough,
                genui_blocks,
            } => {
                let run_views: Vec<BotRunItemView> =
                    runs.into_iter().map(bot_run_to_view).collect();
                let walkthrough_view = walkthrough.map(walkthrough_to_view);
                self.bots_pane.update(cx, |pane, cx| {
                    pane.set_runs(&bot_id, run_views, cx);
                    pane.set_walkthrough(&bot_id, walkthrough_view, cx);
                    pane.set_genui_blocks(&bot_id, genui_blocks, cx);
                });
                cx.notify();
            }
            BackendMsg::BotGenUiBlockChanged(bot_id) => {
                if self.active_bot_id.is_none()
                    || self.active_bot_id.as_deref() == Some(bot_id.as_str())
                {
                    self.backend.load_bot_scope(bot_id);
                } else {
                    self.backend.refresh_bot_scope(bot_id);
                }
            }
            BackendMsg::BotsBusy(busy) => {
                self.bots_pane.update(cx, |pane, cx| {
                    pane.set_busy(busy, cx);
                });
            }
            BackendMsg::BotsError(error) => {
                self.bots_pane.update(cx, |pane, cx| {
                    pane.set_error(error, cx);
                });
            }
            BackendMsg::BotsActionResult(result) => {
                self.bots_pane.update(cx, |pane, cx| {
                    pane.set_busy(false, cx);
                    pane.set_error(result.err(), cx);
                });
            }
        }
    }

    fn apply_desk_state(
        &mut self,
        state: DeskState,
        session_slot: &Arc<Mutex<Option<String>>>,
        cx: &mut Context<Self>,
    ) {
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
        let mut project_options = Vec::new();
        let mut provider_ids = Vec::new();

        if let Some(snap) = &state.snapshot {
            for p in &snap.projects {
                if p.archived_at.is_none() {
                    project_options.push(ProjectOption {
                        id: p.id.clone(),
                        name: p.name.clone(),
                    });
                }
            }
            for prov in &snap.runner.providers {
                provider_ids.push(prov.id.clone());
            }
            if let Some(af) = &snap.af {
                for r in &af.runs {
                    runs.push(TaskRunItem {
                        run_id: r.run.clone(),
                        card_state: r.card_state.clone(),
                        desired: r.desired.clone().unwrap_or_else(|| "-".to_string()),
                        worktree: r.worktree.clone().unwrap_or_else(|| "-".to_string()),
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

        let inbox_views: Vec<InboxItemView> = state
            .inbox
            .iter()
            .map(|item| InboxItemView {
                id: item.id.clone(),
                kind: item.kind.as_str().to_string(),
                status: match item.status {
                    InboxItemStatus::Open => "open",
                    InboxItemStatus::Resolved => "resolved",
                    InboxItemStatus::Dismissed => "dismissed",
                    InboxItemStatus::Unknown => "unknown",
                }
                .to_string(),
                priority: format!("{:?}", item.priority).to_lowercase(),
                title: item.title.clone(),
                body: item.body.clone().unwrap_or_default(),
                session_id: item.session_id.clone(),
                request_id: item.request_id.clone(),
            })
            .collect();

        let open_inbox_count = self.inbox_pane.update(cx, |pane, cx| {
            pane.set_items(inbox_views);
            cx.notify();
            pane.open_count()
        });
        self.bench
            .lock()
            .expect("bench")
            .set_inbox_open_count(open_inbox_count);

        self.new_session_modal.update(cx, |modal, _| {
            modal.state.sync_options(project_options, provider_ids);
        });

        if self.active_session_id.is_none()
            && let Some(first_session) = sessions.first()
        {
            let sid = first_session.id.clone();
            self.active_session_id = Some(sid.clone());
            *session_slot.lock().expect("sid") = Some(sid.clone());
            if !self.initial_session_loaded {
                self.initial_session_loaded = true;
                self.load_session_surfaces(&sid, cx);
            }
            if !self.pty_bootstrap_done {
                self.bootstrap_terminal_tabs(Some(&sid), cx);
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
            if !self.task_ready_scheduled {
                self.task_ready_scheduled = true;
                self.pending_task_ready_seq = Some(seq);
            } else {
                self.bench.lock().expect("bench").update_seq(seq);
            }
        } else {
            self.bench.lock().expect("bench").update_seq(seq);
        }
        cx.notify();
    }

    fn handle_pty_event(
        &mut self,
        tab_id: u64,
        attach_gen: u64,
        event: PtyEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self
            .terminal_tabs
            .iter_mut()
            .find(|t| t.tab_id == tab_id && t.attach_gen == attach_gen)
        else {
            return;
        };
        match event {
            PtyEvent::Opened {
                pty_id,
                pid,
                attached,
            } => {
                tab.label = short_pty_label(&pty_id);
                tab.target_pty_id = Some(pty_id.clone());
                self.bench
                    .lock()
                    .expect("bench")
                    .mark_pty_attached(&pty_id, pid as i64, attached);
                tab.pane.update(cx, |pane, cx| {
                    pane.state.reset_terminal();
                    pane.state.pty_id = Some(pty_id);
                    pane.state.pid = Some(pid as i64);
                    pane.state.attached = attached;
                    pane.state.conn_state = TerminalConnState::Attached;
                    cx.notify();
                });
            }
            PtyEvent::Output { data, .. } => {
                tab.pane.update(cx, |pane, cx| {
                    pane.state.feed_output(&data);
                    cx.notify();
                });
                if self.bench_enabled && (!self.first_pty_output_marked || !self.pty_marker_marked)
                {
                    let mut tracker = self.bench.lock().expect("bench");
                    let found = tracker.check_marker_in_text(&data);
                    tracker.mark_pty_output(found);
                    self.first_pty_output_marked = true;
                    if found || tracker.is_marker_seen() {
                        self.pty_marker_marked = true;
                    }
                }
            }
            PtyEvent::ScrollbackBoundary { .. } => {}
            PtyEvent::Exited { exit_code, .. } => {
                tab.pane.update(cx, |pane, cx| {
                    pane.state.exited_code = Some(exit_code);
                    cx.notify();
                });
            }
            PtyEvent::Error { message } => {
                tab.pane.update(cx, |pane, cx| {
                    pane.state.conn_state = TerminalConnState::Error(message);
                    cx.notify();
                });
            }
            PtyEvent::Closed => {
                tab.pane.update(cx, |pane, cx| {
                    if !matches!(pane.state.conn_state, TerminalConnState::Error(_)) {
                        pane.state.conn_state = TerminalConnState::Disconnected;
                    }
                    cx.notify();
                });
            }
        }
    }
}

fn short_pty_label(pty_id: &str) -> String {
    if pty_id.chars().count() <= 14 {
        pty_id.to_string()
    } else {
        let prefix: String = pty_id.chars().take(13).collect();
        format!("{prefix}…")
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

fn bot_summary_to_view(bot: BotSummary) -> BotListItemView {
    let is_primary = bot.is_primary();
    let name = if !bot.display_name.trim().is_empty() {
        bot.display_name
    } else if !bot.slug.trim().is_empty() {
        bot.slug
    } else {
        bot.bot_id.clone()
    };
    BotListItemView {
        bot_id: bot.bot_id,
        name,
        role: bot.role,
        origin_template_id: bot.origin_template_id,
        state: bot.state,
        autonomy_level: bot.autonomy_level,
        exec_tier: bot.exec_tier,
        is_primary,
    }
}

fn bot_run_to_view(run: BotRunSummary) -> BotRunItemView {
    BotRunItemView {
        run_id: run.run_id,
        state: run.state,
        prompt: run.prompt,
        summary: run.summary,
        created_at: run.created_at,
    }
}

fn walkthrough_to_view(graph: WalkthroughGraph) -> BotWalkthroughView {
    let total_node_count = graph.total_node_count.max(graph.nodes.len());
    let nodes = graph
        .nodes
        .into_iter()
        .map(|node| BotWalkthroughNodeView {
            node_id: node.node_id,
            label: node.label,
            kind: node.kind,
            summary: node.summary,
            file_paths: node.file_paths,
        })
        .collect();
    BotWalkthroughView {
        total_node_count,
        nodes,
    }
}

impl DeskApp {
    fn activate_sessions_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let target = match self.last_session_mode {
            CenterMode::Terminal => CenterMode::Terminal,
            _ => CenterMode::Thread,
        };
        self.center_mode = target;
        match target {
            CenterMode::Terminal => {
                if let Some(tab) = self.active_tab() {
                    tab.pane.read(cx).focus_handle.focus(window);
                }
            }
            _ => {
                self.thread_pane.read(cx).focus_handle.focus(window);
            }
        }
        cx.notify();
    }

    fn switch_session_submode(
        &mut self,
        target: CenterMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.center_mode = target;
        if matches!(target, CenterMode::Thread | CenterMode::Terminal) {
            self.last_session_mode = target;
        }
        match target {
            CenterMode::Thread => self.thread_pane.read(cx).focus_handle.focus(window),
            CenterMode::Terminal => {
                if let Some(tab) = self.active_tab() {
                    tab.pane.read(cx).focus_handle.focus(window);
                }
            }
            CenterMode::Inbox => self.inbox_pane.read(cx).focus_handle.focus(window),
            CenterMode::Bots => {
                self.focus_bots(window, cx);
                return;
            }
        }
        cx.notify();
    }

    fn toggle_diff_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = !self.show_diff_pane;
        self.show_diff_pane = next;
        self.diff_manual_override = Some(next);
        if next {
            self.diff_pane.read(cx).focus_handle.focus(window);
        }
        cx.notify();
    }

    fn focus_bots(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.center_mode = CenterMode::Bots;
        self.bots_pane
            .update(cx, |pane, cx| pane.focus_composer(window, cx));
        self.backend.refresh_bots();
        cx.notify();
    }

    fn open_web_ui(&mut self, path_suffix: Option<&str>, cx: &mut Context<Self>) {
        let Some(base_url) = self.backend.current_base_url() else {
            self.server_error = Some("Not connected to Desk server".to_string());
            cx.notify();
            return;
        };
        let target = match path_suffix {
            Some(suffix) => format!("{base_url}{suffix}"),
            None => format!("{base_url}/"),
        };
        if let Err(err) = open_in_browser(&target) {
            self.server_error = Some(err.to_string());
            cx.notify();
        }
    }

    fn toggle_theme(&mut self, cx: &mut Context<Self>) {
        self.theme_mode = self.theme_mode.toggle();
        let mode = self.theme_mode;
        self.task_pane.update(cx, |p, cx| {
            p.theme_mode = mode;
            cx.notify();
        });
        self.thread_pane.update(cx, |p, cx| {
            p.theme_mode = mode;
            cx.notify();
        });
        self.inbox_pane.update(cx, |p, cx| {
            p.theme_mode = mode;
            cx.notify();
        });
        self.bots_pane.update(cx, |p, cx| {
            p.set_theme(mode, cx);
        });
        self.diff_pane.update(cx, |p, cx| {
            p.theme_mode = mode;
            cx.notify();
        });
        self.new_session_modal.update(cx, |p, cx| {
            p.theme_mode = mode;
            cx.notify();
        });
        for tab in &self.terminal_tabs {
            tab.pane.update(cx, |p, cx| {
                p.theme_mode = mode;
                cx.notify();
            });
        }
        cx.notify();
    }

    fn active_session_title(&self, cx: &App) -> Option<String> {
        let thread_title = self.thread_pane.read(cx).session_title.clone();
        if is_human_readable_title(&thread_title, self.active_session_id.as_deref()) {
            return Some(thread_title);
        }
        let sid = self.active_session_id.as_deref()?;
        self.task_pane
            .read(cx)
            .sessions
            .iter()
            .find(|s| s.id == sid)
            .map(|s| s.title.clone())
            .filter(|title| is_human_readable_title(title, Some(sid)))
    }

    fn render_nav_rail(
        &self,
        palette: &'static ThemePalette,
        inbox_count: usize,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let sessions_active = matches!(self.center_mode, CenterMode::Thread | CenterMode::Terminal);
        let bots_active = self.center_mode == CenterMode::Bots;
        let inbox_active = self.center_mode == CenterMode::Inbox;
        let theme_icon = match self.theme_mode {
            ThemeMode::Dark => IconName::Sun,
            ThemeMode::Light => IconName::Moon,
        };

        let brand_tile = div()
            .id("nav-brand-tile")
            .size(px(34.0))
            .rounded(px(radius::MD))
            .bg(rgb(palette.brand_tile_bg))
            .border_1()
            .border_color(rgba(palette.border_strong))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .on_click(cx.listener(|this, _, window, cx| {
                this.activate_sessions_view(window, cx);
            }))
            .child(icon_svg(
                IconName::BrandMark,
                22.0,
                Hsla::from(rgb(palette.brand_amber)),
            ));

        let sessions_btn = render_rail_nav_button(
            "nav-rail-sessions",
            IconName::Sessions,
            "세션",
            sessions_active,
            None,
            palette,
        )
        .on_click(cx.listener(|this, _, window, cx| {
            this.activate_sessions_view(window, cx);
        }));

        let bots_badge = bots_rail_badge(self.bots_estop, self.bots_count, palette);
        let bots_btn = render_rail_nav_button(
            "nav-rail-bots",
            IconName::Bots,
            "봇",
            bots_active,
            bots_badge,
            palette,
        )
        .on_click(cx.listener(|this, _, window, cx| {
            this.focus_bots(window, cx);
        }));

        let inbox_badge = inbox_rail_badge(inbox_count, palette);
        let inbox_btn = render_rail_nav_button(
            "nav-rail-inbox",
            IconName::Inbox,
            "대기함",
            inbox_active,
            inbox_badge,
            palette,
        )
        .on_click(cx.listener(|this, _, window, cx| {
            this.switch_session_submode(CenterMode::Inbox, window, cx);
        }));

        let web_btn =
            render_rail_utility_button("nav-rail-web", IconName::ExternalLink, "웹 열기", palette)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.open_web_ui(None, cx);
                }));

        let theme_btn = render_rail_utility_button("nav-rail-theme", theme_icon, "테마", palette)
            .on_click(cx.listener(|this, _, _, cx| {
                this.toggle_theme(cx);
            }));

        div()
            .w(px(NAV_RAIL_WIDTH_PX))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_between()
            .py(px(10.0))
            .bg(rgb(palette.surface_sunk))
            .border_r_1()
            .border_color(rgba(palette.border_subtle))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(8.0))
                    .child(brand_tile)
                    .child(
                        div()
                            .w(px(28.0))
                            .h(px(1.0))
                            .my(px(2.0))
                            .bg(rgba(palette.border_subtle)),
                    )
                    .child(sessions_btn)
                    .child(bots_btn)
                    .child(inbox_btn),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(6.0))
                    .child(web_btn)
                    .child(theme_btn),
            )
    }

    fn render_top_header(
        &self,
        palette: &'static ThemePalette,
        inbox_count: usize,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let session_title = self.active_session_title(cx);
        let context_label = resolve_context_label(
            self.center_mode,
            session_title.as_deref(),
            self.active_session_id.as_deref(),
            inbox_count,
        );
        let in_sessions = matches!(self.center_mode, CenterMode::Thread | CenterMode::Terminal);
        let in_terminal = self.center_mode == CenterMode::Terminal;
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);

        let left = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .min_w_0()
            .flex_1()
            .overflow_hidden()
            .child(
                div()
                    .text_size(px(13.5))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(palette.text_primary))
                    .whitespace_nowrap()
                    .child("AgentFlow"),
            )
            .child(
                div()
                    .px(px(6.0))
                    .py(px(1.0))
                    .rounded_full()
                    .bg(rgb(palette.surface_elevated))
                    .border_1()
                    .border_color(rgba(palette.border_subtle))
                    .font_family("Menlo")
                    .text_size(px(10.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.text_tertiary))
                    .whitespace_nowrap()
                    .child("v2"),
            )
            .child(
                div()
                    .w(px(1.0))
                    .h(px(14.0))
                    .flex_shrink_0()
                    .bg(rgba(palette.border_strong)),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(palette.text_secondary))
                    .child(context_label),
            );

        let mut right = div().flex().items_center().gap(px(8.0)).flex_shrink_0();

        if in_sessions {
            let thread_active = self.center_mode == CenterMode::Thread;
            let term_active = self.center_mode == CenterMode::Terminal;

            let segmented = div()
                .flex()
                .items_center()
                .gap(px(2.0))
                .p(px(2.0))
                .rounded(px(radius::MD))
                .bg(rgb(palette.surface_sunk))
                .border_1()
                .border_color(rgba(palette.border_subtle))
                .child(
                    div()
                        .id("header-mode-thread")
                        .flex()
                        .items_center()
                        .gap(px(5.0))
                        .px(px(9.0))
                        .py(px(4.0))
                        .rounded(px(radius::SM))
                        .cursor_pointer()
                        .bg(if thread_active {
                            rgb(palette.surface_elevated)
                        } else {
                            rgb(palette.surface_sunk)
                        })
                        .border_1()
                        .border_color(if thread_active {
                            rgba(palette.border_strong)
                        } else {
                            rgba(0x00000000)
                        })
                        .text_size(px(11.5))
                        .font_weight(if thread_active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if thread_active {
                            rgb(palette.text_primary)
                        } else {
                            rgb(palette.text_tertiary)
                        })
                        .whitespace_nowrap()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.switch_session_submode(CenterMode::Thread, window, cx);
                        }))
                        .child(icon_svg(
                            IconName::Sessions,
                            13.0,
                            Hsla::from(if thread_active {
                                rgb(palette.text_primary)
                            } else {
                                rgb(palette.text_tertiary)
                            }),
                        ))
                        .child("스레드"),
                )
                .child(
                    div()
                        .id("header-mode-terminal")
                        .flex()
                        .items_center()
                        .gap(px(5.0))
                        .px(px(9.0))
                        .py(px(4.0))
                        .rounded(px(radius::SM))
                        .cursor_pointer()
                        .bg(if term_active {
                            rgb(palette.surface_elevated)
                        } else {
                            rgb(palette.surface_sunk)
                        })
                        .border_1()
                        .border_color(if term_active {
                            rgba(palette.border_strong)
                        } else {
                            rgba(0x00000000)
                        })
                        .text_size(px(11.5))
                        .font_weight(if term_active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if term_active {
                            rgb(palette.text_primary)
                        } else {
                            rgb(palette.text_tertiary)
                        })
                        .whitespace_nowrap()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.switch_session_submode(CenterMode::Terminal, window, cx);
                        }))
                        .child(icon_svg(
                            IconName::Terminal,
                            13.0,
                            Hsla::from(if term_active {
                                rgb(palette.text_primary)
                            } else {
                                rgb(palette.text_tertiary)
                            }),
                        ))
                        .child("터미널"),
                );

            right = right.child(segmented);

            if in_terminal {
                right = right
                    .child(
                        div()
                            .id("new-terminal-btn")
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .px(px(9.0))
                            .py(px(5.0))
                            .rounded(px(radius::SM))
                            .bg(rgb(palette.surface_elevated))
                            .hover(|s| s.bg(rgb(palette.surface_popover)))
                            .border_1()
                            .border_color(rgba(palette.border_strong))
                            .text_size(px(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.text_primary))
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_new_terminal_tab(window, cx);
                            }))
                            .child(icon_svg(
                                IconName::Plus,
                                12.0,
                                Hsla::from(rgb(palette.text_primary)),
                            ))
                            .child("터미널"),
                    )
                    .child(
                        div()
                            .id("kill-pty-btn")
                            .px(px(8.0))
                            .py(px(5.0))
                            .rounded(px(radius::SM))
                            .bg(danger_bg)
                            .border_1()
                            .border_color(danger_border)
                            .text_size(px(11.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(danger_fg)
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.kill_active_pty(cx);
                            }))
                            .child("종료"),
                    );
            }

            let diff_open = self.show_diff_pane;
            let diff_count = self.diff_file_count;
            let diff_fg = if diff_open {
                rgb(palette.text_primary)
            } else {
                rgb(palette.text_secondary)
            };
            let diff_toggle = div()
                .id("header-toggle-diff-btn")
                .flex()
                .items_center()
                .gap(px(5.0))
                .px(px(9.0))
                .py(px(5.0))
                .rounded(px(radius::SM))
                .bg(if diff_open {
                    rgb(palette.surface_popover)
                } else {
                    rgb(palette.surface_elevated)
                })
                .hover(|s| s.bg(rgb(palette.surface_popover)))
                .border_1()
                .border_color(if diff_open {
                    palette.active_border()
                } else {
                    rgba(palette.border_strong)
                })
                .text_size(px(11.5))
                .font_weight(if diff_open {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(diff_fg)
                .whitespace_nowrap()
                .cursor_pointer()
                .on_click(cx.listener(|this, _, window, cx| {
                    this.toggle_diff_pane(window, cx);
                }))
                .child(icon_svg(IconName::PanelRight, 13.0, Hsla::from(diff_fg)))
                .child("변경 사항")
                .when(diff_count > 0, |d| {
                    d.child(
                        div()
                            .px(px(5.0))
                            .py(px(0.5))
                            .rounded_full()
                            .bg(palette.tint_bg(palette.running))
                            .font_family("Menlo")
                            .text_size(px(10.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.running))
                            .child(diff_count.to_string()),
                    )
                });
            right = right.child(diff_toggle);
        }

        div()
            .h(px(TOP_HEADER_HEIGHT_PX))
            .w_full()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .px(px(14.0))
            .bg(rgb(palette.surface_card))
            .border_b_1()
            .border_color(rgba(palette.border_subtle))
            .child(left)
            .child(right)
    }

    fn render_server_error_banner(
        &self,
        err: &str,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let (action_bg, action_fg) = primary_action_style(palette, true);
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);

        div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .px(px(14.0))
            .py(px(7.0))
            .bg(danger_bg)
            .border_b_1()
            .border_color(danger_border)
            .text_xs()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.0))
                    .min_w_0()
                    .flex_1()
                    .overflow_hidden()
                    .child(icon_svg(IconName::Alert, 14.0, Hsla::from(danger_fg)))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_color(danger_fg)
                            .child(format!("Desk 서버 연결 오류: {err}")),
                    ),
            )
            .child(
                div()
                    .id("retry-server-btn")
                    .px(px(10.0))
                    .py(px(4.0))
                    .rounded(px(radius::SM))
                    .bg(action_bg)
                    .text_color(action_fg)
                    .font_weight(FontWeight::SEMIBOLD)
                    .whitespace_nowrap()
                    .flex_shrink_0()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.server_error = None;
                        this.backend.retry_discovery(this.args.clone());
                        cx.notify();
                    }))
                    .child("다시 연결"),
            )
    }

    fn render_terminal_tab_strip(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let active_tab_id = self.active_tab_id;
        let (danger_fg, _, _) = danger_pill_colors(palette);

        let mut pty_tabs = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .px(px(12.0))
            .py(px(5.0))
            .bg(rgb(palette.surface_sunk))
            .border_b_1()
            .border_color(rgba(palette.border_subtle))
            .overflow_hidden();

        for tab in &self.terminal_tabs {
            let tid = tab.tab_id;
            let is_active = active_tab_id == Some(tid);
            pty_tabs = pty_tabs.child(
                div()
                    .id(("pty-tab", tid as usize))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .px(px(9.0))
                    .py(px(3.0))
                    .rounded(px(radius::SM))
                    .text_xs()
                    .font_family("Menlo")
                    .cursor_pointer()
                    .bg(if is_active {
                        rgb(palette.surface_elevated)
                    } else {
                        rgb(palette.surface_card)
                    })
                    .border_1()
                    .border_color(if is_active {
                        palette.active_border()
                    } else {
                        rgba(palette.border_subtle)
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.active_tab_id = Some(tid);
                        if let Some(t) = this.active_tab() {
                            t.pane.read(cx).focus_handle.focus(window);
                        }
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_color(if is_active {
                                rgb(palette.text_primary)
                            } else {
                                rgb(palette.text_tertiary)
                            })
                            .child(tab.label.clone()),
                    )
                    .child(
                        div()
                            .id(("pty-tab-close", tid as usize))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(rgb(palette.text_disabled))
                            .hover(|s| s.text_color(danger_fg))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.detach_terminal_tab(tid, cx);
                            }))
                            .child(icon_svg(
                                IconName::Close,
                                11.0,
                                Hsla::from(rgb(palette.text_disabled)),
                            )),
                    ),
            );
        }

        pty_tabs
    }

    fn render_mode_body(
        &self,
        palette: &'static ThemePalette,
        active_pane: Option<Entity<TerminalPane>>,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        match self.center_mode {
            CenterMode::Bots => div()
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_hidden()
                .child(self.bots_pane.clone()),
            CenterMode::Inbox => div()
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_hidden()
                .child(self.inbox_pane.clone()),
            CenterMode::Thread | CenterMode::Terminal => {
                let mut center = div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .overflow_hidden();

                if self.center_mode == CenterMode::Terminal {
                    center = center.child(self.render_terminal_tab_strip(palette, cx));
                    if let Some(pane) = active_pane {
                        center = center.child(div().flex_1().min_h_0().w_full().child(pane));
                    }
                } else {
                    center = center.child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .child(self.thread_pane.clone()),
                    );
                }

                let mut row = div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .flex_row()
                    .overflow_hidden()
                    .child(
                        div()
                            .w(px(TASK_PANE_WIDTH_PX))
                            .h_full()
                            .flex_shrink_0()
                            .child(self.task_pane.clone()),
                    )
                    .child(center);

                if self.show_diff_pane {
                    row = row.child(
                        div()
                            .w(px(DIFF_PANE_WIDTH_PX))
                            .h_full()
                            .flex_shrink_0()
                            .child(self.diff_pane.clone()),
                    );
                }

                row
            }
        }
    }

    fn render_status_bar(&self, palette: &'static ThemePalette) -> gpui::Div {
        let has_error = self.server_error.is_some();
        let dot_color = if has_error {
            rgb(palette.needs)
        } else {
            rgb(palette.done)
        };
        let status_copy = status_bar_connection_copy(has_error, self.is_standalone_server);

        div()
            .h(px(STATUS_BAR_HEIGHT_PX))
            .w_full()
            .flex_shrink_0()
            .px(px(12.0))
            .bg(rgb(palette.surface_sunk))
            .border_t_1()
            .border_color(rgba(palette.border_subtle))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .flex_shrink_0()
                    .child(div().size(px(6.0)).rounded_full().bg(dot_color))
                    .child(
                        div()
                            .text_size(px(10.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.text_secondary))
                            .whitespace_nowrap()
                            .child(status_copy),
                    ),
            )
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(10.5))
                    .text_color(rgb(palette.text_tertiary))
                    .child("단일 코어 원장 검증됨 · UI는 상태를 임의로 만들지 않습니다"),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .font_family("Menlo")
                    .text_size(px(10.0))
                    .text_color(rgb(palette.text_disabled))
                    .whitespace_nowrap()
                    .child("⌘K 검색 · ⌘N 새 세션 · ⌘6 봇"),
            )
    }
}

#[derive(Debug, Clone, PartialEq)]
struct RailNavBadge {
    bg: gpui::Rgba,
    fg: gpui::Rgba,
    border: Option<gpui::Rgba>,
    text: Option<String>,
}

fn bots_rail_badge(
    estop: bool,
    count: usize,
    palette: &'static ThemePalette,
) -> Option<RailNavBadge> {
    if estop {
        return Some(RailNavBadge {
            bg: rgb(palette.failed),
            fg: rgb(palette.bg),
            border: None,
            text: None,
        });
    }
    if count > 0 {
        return Some(RailNavBadge {
            bg: rgb(palette.s3),
            fg: rgb(palette.text_primary),
            border: Some(rgba(palette.border_strong)),
            text: Some(count.min(99).to_string()),
        });
    }
    None
}

fn inbox_rail_badge(count: usize, palette: &'static ThemePalette) -> Option<RailNavBadge> {
    if count == 0 {
        return None;
    }
    Some(RailNavBadge {
        bg: rgb(palette.needs),
        fg: rgb(palette.ember_ink),
        border: None,
        text: Some(count.min(99).to_string()),
    })
}

fn render_rail_nav_button(
    id: &'static str,
    icon: IconName,
    label: &'static str,
    active: bool,
    badge: Option<RailNavBadge>,
    palette: &'static ThemePalette,
) -> gpui::Stateful<gpui::Div> {
    let icon_color = if active {
        rgb(palette.text_primary)
    } else {
        rgb(palette.text_tertiary)
    };
    let text_color = if active {
        rgb(palette.text_primary)
    } else {
        rgb(palette.text_disabled)
    };

    let mut btn = div()
        .id(id)
        .relative()
        .w(px(44.0))
        .py(px(6.0))
        .rounded(px(radius::MD))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(3.0))
        .cursor_pointer()
        .bg(if active {
            rgb(palette.surface_elevated)
        } else {
            rgb(palette.surface_sunk)
        })
        .hover(|s| s.bg(rgb(palette.surface_elevated)))
        .border_1()
        .border_color(if active {
            rgba(palette.border_strong)
        } else {
            rgba(0x00000000)
        })
        .when(active, |d| {
            d.child(
                div()
                    .absolute()
                    .left(px(-6.0))
                    .top(px(9.0))
                    .bottom(px(9.0))
                    .w(px(3.0))
                    .rounded_full()
                    .bg(rgb(palette.brand_amber)),
            )
        })
        .child(icon_svg(icon, 17.0, Hsla::from(icon_color)))
        .child(
            div()
                .text_size(px(9.5))
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(text_color)
                .whitespace_nowrap()
                .child(label),
        );

    if let Some(badge) = badge {
        btn = btn.child(match badge.text {
            Some(text) => div()
                .absolute()
                .top(px(2.0))
                .right(px(2.0))
                .min_w(px(14.0))
                .h(px(14.0))
                .px(px(3.0))
                .rounded_full()
                .bg(badge.bg)
                .when_some(badge.border, |d, b| d.border_1().border_color(b))
                .flex()
                .items_center()
                .justify_center()
                .font_family("Menlo")
                .text_size(px(8.5))
                .font_weight(FontWeight::BOLD)
                .text_color(badge.fg)
                .child(text),
            None => div()
                .absolute()
                .top(px(4.0))
                .right(px(5.0))
                .size(px(7.0))
                .rounded_full()
                .bg(badge.bg),
        });
    }

    btn
}

fn render_rail_utility_button(
    id: &'static str,
    icon: IconName,
    label: &'static str,
    palette: &'static ThemePalette,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .w(px(44.0))
        .py(px(5.0))
        .rounded(px(radius::MD))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(2.0))
        .cursor_pointer()
        .bg(rgb(palette.surface_sunk))
        .hover(|s| s.bg(rgb(palette.surface_elevated)))
        .child(icon_svg(icon, 15.0, Hsla::from(rgb(palette.text_tertiary))))
        .child(
            div()
                .text_size(px(9.0))
                .text_color(rgb(palette.text_disabled))
                .whitespace_nowrap()
                .child(label),
        )
}

fn looks_like_uuid(raw: &str) -> bool {
    let bytes = raw.trim().as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    for (idx, b) in bytes.iter().enumerate() {
        if matches!(idx, 8 | 13 | 18 | 23) {
            if *b != b'-' {
                return false;
            }
        } else if !b.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

fn is_human_readable_title(candidate: &str, active_session_id: Option<&str>) -> bool {
    let trimmed = candidate.trim();
    if trimmed.is_empty() || trimmed == "선택된 세션 없음" {
        return false;
    }
    if active_session_id.is_some_and(|sid| sid == trimmed) {
        return false;
    }
    if looks_like_uuid(trimmed) {
        return false;
    }
    if trimmed.starts_with('/') || trimmed.contains("(pid ") {
        return false;
    }
    true
}

fn resolve_context_label(
    mode: CenterMode,
    session_title: Option<&str>,
    active_session_id: Option<&str>,
    inbox_count: usize,
) -> String {
    match mode {
        CenterMode::Bots => "Bot Workspace".to_string(),
        CenterMode::Inbox => {
            if inbox_count > 0 {
                format!("당신 차례 · {inbox_count}건")
            } else {
                "당신 차례".to_string()
            }
        }
        CenterMode::Thread | CenterMode::Terminal => {
            if let Some(title) = session_title
                && is_human_readable_title(title, active_session_id)
            {
                return title.trim().to_string();
            }
            if active_session_id.is_some() {
                "새 세션".to_string()
            } else {
                "세션 선택".to_string()
            }
        }
    }
}

fn status_bar_connection_copy(has_error: bool, is_standalone: bool) -> &'static str {
    if has_error {
        "연결 대기"
    } else if is_standalone {
        "준비됨 · 단독 서버"
    } else {
        "준비됨 · 서버 연결됨"
    }
}

fn should_show_diff_after_load(
    bench_enabled: bool,
    manual_override: Option<bool>,
    file_count: usize,
) -> bool {
    if bench_enabled {
        return true;
    }
    if let Some(manual) = manual_override {
        return manual;
    }
    file_count > 0
}

impl Render for DeskApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.pending_modal_focus {
            self.pending_modal_focus = false;
            self.new_session_modal.read(cx).focus_handle.focus(window);
        }
        if let Some(seq) = self.pending_task_ready_seq.take() {
            let bench_ref = self.bench.clone();
            window.on_next_frame(move |_, _| {
                bench_ref.lock().expect("bench").mark_task_list_ready(seq);
            });
        }
        if let Some((fc, lc)) = self.pending_diff_loaded.take() {
            let bench_ref = self.bench.clone();
            window.on_next_frame(move |_, _| {
                bench_ref.lock().expect("bench").mark_diff_loaded(fc, lc);
            });
        }
        let palette = ThemePalette::for_mode(self.theme_mode);
        let active_pane = self.active_tab().map(|t| t.pane.clone());
        let inbox_count = self.inbox_pane.read(cx).open_count();

        let mut workspace_col = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(self.render_top_header(palette, inbox_count, cx));

        if let Some(err) = self.server_error.clone() {
            workspace_col = workspace_col.child(self.render_server_error_banner(&err, palette, cx));
        }

        workspace_col = workspace_col.child(self.render_mode_body(palette, active_pane, cx));

        let mut root = div()
            .id("desk-app-root")
            .on_action(cx.listener(|this, _: &FocusTasks, window, cx| {
                if matches!(this.center_mode, CenterMode::Inbox | CenterMode::Bots) {
                    this.center_mode = this.last_session_mode;
                }
                this.task_pane.update(cx, |p, _| {
                    p.filter_focused = false;
                });
                this.task_pane.read(cx).focus_handle.focus(window);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &FocusThread, window, cx| {
                this.switch_session_submode(CenterMode::Thread, window, cx);
            }))
            .on_action(cx.listener(|this, _: &FocusTerminal, window, cx| {
                this.switch_session_submode(CenterMode::Terminal, window, cx);
            }))
            .on_action(cx.listener(|this, _: &FocusDiff, window, cx| {
                if matches!(this.center_mode, CenterMode::Inbox | CenterMode::Bots) {
                    this.center_mode = this.last_session_mode;
                }
                this.show_diff_pane = true;
                this.diff_manual_override = Some(true);
                this.diff_pane.read(cx).focus_handle.focus(window);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &FocusInbox, window, cx| {
                this.switch_session_submode(CenterMode::Inbox, window, cx);
            }))
            .on_action(cx.listener(|this, _: &FocusBots, window, cx| {
                this.focus_bots(window, cx);
            }))
            .on_action(cx.listener(|this, _: &FocusSearch, window, cx| {
                if matches!(this.center_mode, CenterMode::Inbox | CenterMode::Bots) {
                    this.center_mode = this.last_session_mode;
                }
                this.task_pane.update(cx, |p, cx| {
                    p.focus_filter(window, cx);
                });
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleTheme, _, cx| {
                this.toggle_theme(cx);
            }))
            .on_action(cx.listener(|this, _: &OpenWebUi, _, cx| {
                this.open_web_ui(None, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenNewSession, window, cx| {
                this.open_new_session_modal(window, cx);
            }))
            .on_action(|_: &CloseWindow, window, _| {
                window.remove_window();
            })
            .on_action(cx.listener(|this, _: &QuitApp, _, cx| {
                this.bench.lock().expect("bench").flush();
                this.backend.shutdown_managed_server();
                this.backend.shutdown();
                cx.quit();
            }))
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(palette.bg))
            .text_color(rgb(palette.fg))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .flex_row()
                    .overflow_hidden()
                    .child(self.render_nav_rail(palette, inbox_count, cx))
                    .child(workspace_col),
            )
            .child(self.render_status_bar(palette));

        if self.show_new_session_modal {
            root = root.child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(rgba(palette.scrim))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(self.new_session_modal.clone()),
            );
        }

        root
    }
}

fn main() -> Result<()> {
    let app_started_at = Instant::now();
    let args = Args::parse();
    let runtime = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?,
    );

    let resolved = resolve_connection_sync(&runtime, &args)?;
    let bench = Arc::new(Mutex::new(BenchTracker::start_from(
        app_started_at,
        args.bench_report.clone(),
        args.pty_marker.clone(),
    )));

    let (ui_tx, ui_rx) = async_channel::unbounded();
    let backend = Arc::new(BackendController::new(runtime, ui_tx));

    let (initial_server_error, initial_is_standalone) = match resolved {
        ResolvedConnection::Connected(conn) => {
            let is_standalone = conn.managed_pid.is_some();
            bench
                .lock()
                .expect("bench")
                .mark_auto_discovered(conn.auto_discovered);
            backend.set_managed_server(conn.managed_server);
            backend.bind_store(conn.state_file.as_deref())?;
            backend.connect_client(conn.client);
            (None, is_standalone)
        }
        ResolvedConnection::DiscoveryFailed { error } => {
            if args.bench_report.is_some() {
                bail!("No running Desk server found: {error}");
            }
            (Some(error), false)
        }
    };

    let backend_for_quit = backend.clone();
    let bench_for_quit = bench.clone();
    let args_clone = args.clone();

    Application::new()
        .with_assets(DeskAssets)
        .run(move |cx: &mut App| {
            cx.bind_keys([
                KeyBinding::new("cmd-1", FocusTasks, None),
                KeyBinding::new("cmd-2", FocusThread, None),
                KeyBinding::new("cmd-3", FocusTerminal, None),
                KeyBinding::new("cmd-4", FocusDiff, None),
                KeyBinding::new("cmd-5", FocusInbox, None),
                KeyBinding::new("cmd-6", FocusBots, None),
                KeyBinding::new("cmd-k", FocusSearch, None),
                KeyBinding::new("cmd-shift-t", ToggleTheme, None),
                KeyBinding::new("cmd-shift-w", OpenWebUi, None),
                KeyBinding::new("cmd-n", OpenNewSession, None),
                KeyBinding::new("cmd-w", CloseWindow, None),
                KeyBinding::new("cmd-q", QuitApp, None),
                KeyBinding::new("cmd-v", PasteClipboard, Some("TerminalPane")),
                KeyBinding::new("cmd-v", ComposerPaste, Some("ThreadPane")),
                KeyBinding::new("cmd-v", BotsComposerPaste, Some("BotsPane")),
                KeyBinding::new("cmd-v", NewSessionPaste, Some("NewSessionModal")),
                KeyBinding::new("cmd-v", TaskFilterPaste, Some("TaskListPane")),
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

            let bounds = Bounds::centered(None, size(px(1440.0), px(900.0)), cx);
            let backend_win = backend.clone();
            let bench_win = bench.clone();
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    ..Default::default()
                },
                move |window, cx| {
                    cx.activate(true);
                    let bench_for_frame = bench_win.clone();
                    window.on_next_frame(move |_, _| {
                        bench_for_frame.lock().expect("bench").mark_window_open();
                    });
                    cx.new(|cx| {
                        DeskApp::new(
                            window,
                            cx,
                            &args_clone,
                            backend_win,
                            bench_win,
                            ui_rx,
                            initial_server_error,
                            initial_is_standalone,
                        )
                    })
                },
            )
            .expect("open window");
        });

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_label_hides_raw_uuids_paths_and_pids() {
        let uuid = "73faf05a-3725-4d86-9b4a-2546bb927fdf";
        assert!(looks_like_uuid(uuid));
        assert!(!looks_like_uuid("결제 웹훅 재시도"));

        assert_eq!(
            resolve_context_label(CenterMode::Bots, Some("anything"), Some(uuid), 3),
            "Bot Workspace"
        );
        assert_eq!(
            resolve_context_label(CenterMode::Inbox, None, None, 0),
            "당신 차례"
        );
        assert_eq!(
            resolve_context_label(CenterMode::Inbox, None, None, 2),
            "당신 차례 · 2건"
        );
        assert_eq!(
            resolve_context_label(CenterMode::Thread, Some(uuid), Some(uuid), 0),
            "새 세션"
        );
        assert_eq!(
            resolve_context_label(
                CenterMode::Thread,
                Some("/Users/namdoo/.agentflow (pid 1234)"),
                Some(uuid),
                0,
            ),
            "새 세션"
        );
        assert_eq!(
            resolve_context_label(CenterMode::Thread, Some("결제 웹훅 정리"), Some(uuid), 0),
            "결제 웹훅 정리"
        );
        assert_eq!(
            resolve_context_label(CenterMode::Terminal, None, None, 0),
            "세션 선택"
        );
    }

    #[test]
    fn status_bar_and_diff_visibility_rules_match_v2_shell_spec() {
        assert_eq!(
            status_bar_connection_copy(false, true),
            "준비됨 · 단독 서버"
        );
        assert_eq!(
            status_bar_connection_copy(false, false),
            "준비됨 · 서버 연결됨"
        );
        assert_eq!(status_bar_connection_copy(true, true), "연결 대기");
        assert_eq!(status_bar_connection_copy(true, false), "연결 대기");

        assert!(should_show_diff_after_load(true, None, 0));
        assert!(should_show_diff_after_load(true, Some(false), 0));
        assert!(!should_show_diff_after_load(false, None, 0));
        assert!(should_show_diff_after_load(false, None, 3));
        assert!(should_show_diff_after_load(false, Some(true), 0));
        assert!(!should_show_diff_after_load(false, Some(false), 5));
    }

    #[test]
    fn rail_badges_use_high_contrast_foreground_in_dark_and_light_modes() {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let palette = ThemePalette::for_mode(mode);

            assert_eq!(bots_rail_badge(false, 0, palette), None);

            let bots = bots_rail_badge(false, 4, palette).expect("bots count badge");
            assert_eq!(bots.bg, rgb(palette.s3));
            assert_eq!(bots.fg, rgb(palette.text_primary));
            assert_eq!(bots.border, Some(rgba(palette.border_strong)));
            assert_eq!(bots.text.as_deref(), Some("4"));
            assert_ne!(bots.fg, bots.bg);

            let estop = bots_rail_badge(true, 4, palette).expect("estop dot");
            assert_eq!(estop.bg, rgb(palette.failed));
            assert_eq!(estop.text, None);

            assert_eq!(inbox_rail_badge(0, palette), None);
            let inbox = inbox_rail_badge(12, palette).expect("inbox badge");
            assert_eq!(inbox.bg, rgb(palette.needs));
            assert_eq!(inbox.fg, rgb(palette.ember_ink));
            assert_eq!(inbox.text.as_deref(), Some("12"));
            assert_ne!(inbox.fg, inbox.bg);
        }
    }
}
