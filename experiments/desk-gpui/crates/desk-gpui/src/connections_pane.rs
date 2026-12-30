use crate::theme::{dim, opacity};
use crate::ui_components::{
    render_fill_column_dense, render_fill_column_wide, render_fixed_column_md,
};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use desk_protocol::{
    ConnectionsCapabilitiesResponse, ConnectorGateState, ConnectorTransportMode, DeskClient,
    ExternalConnectorKind, ExternalConnectorState, ExternalConnectorStatus, HostMode,
    McpConnectorSummary, UnifiedConnectorsResponse,
};
use gpui::{
    Context, Entity, FocusHandle, Focusable, FontWeight, Hsla, InteractiveElement, IntoElement,
    ParentElement, Render, ScrollHandle, SharedString, Styled, Window, div, prelude::*, px, rgb,
    rgba,
};

use crate::channels_ops_view::{ChannelsOpsTab, ChannelsOpsView};
use crate::personal_connections_view::PersonalConnectionsView;

use crate::icons::{IconName, icon_svg};
use crate::theme::{
    StatusTone, ThemeMode, ThemePalette, border, danger_pill_colors, primary_action_style, radius,
    space, status_pill, type_scale,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ConnectionsTab {
    #[default]
    Connectors,
    Pairings,
    Tickets,
    Inbound,
}

impl ConnectionsTab {
    pub const ALL: [Self; 4] = [
        Self::Connectors,
        Self::Pairings,
        Self::Tickets,
        Self::Inbound,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Connectors => "커넥터",
            Self::Pairings => "페어링",
            Self::Tickets => "티켓",
            Self::Inbound => "수신 관리",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectorSectionGroup {
    Messenger,
    EmailSocial,
}

#[derive(Clone)]
pub struct ConnectionsPaneCallbacks {
    pub on_refresh: Arc<dyn Fn() + Send + Sync>,
    pub on_open_wizard: Arc<dyn Fn(Option<ExternalConnectorKind>) + Send + Sync>,
    pub on_open_mobile_pairing: Arc<dyn Fn() + Send + Sync>,
    pub on_test_connector: Arc<dyn Fn(String) + Send + Sync>,
    pub on_sync_connector: Arc<dyn Fn(String) + Send + Sync>,
    pub on_delete_connector: Arc<dyn Fn(String) + Send + Sync>,
}

pub struct ConnectionsPane {
    unlink_target: Option<ExternalConnectorStatus>,
    unlink_focus: crate::ui_components::decision::DecisionFocus,
    pub focus_handle: FocusHandle,
    pub theme_mode: ThemeMode,
    pub active_tab: ConnectionsTab,
    pub ops_view: Entity<ChannelsOpsView>,
    pub personal_view: Entity<PersonalConnectionsView>,
    _ops_observer: gpui::Subscription,
    pub connectors: Vec<ExternalConnectorStatus>,
    pub mcp_connectors: Vec<McpConnectorSummary>,
    pub connections_capabilities: Option<ConnectionsCapabilitiesResponse>,
    pub gate: ConnectorGateState,
    pub host_mode: HostMode,
    pub estop_active: bool,
    pub loading: bool,
    pub busy: bool,
    pub error_message: Option<String>,
    pub status_banner: Option<String>,
    scroll: ScrollHandle,
    callbacks: ConnectionsPaneCallbacks,
    pub(crate) layout_probe: Option<crate::ui_components::ChildLayoutProbe>,
}

impl Focusable for ConnectionsPane {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

pub fn connector_kind_group(kind: ExternalConnectorKind) -> ConnectorSectionGroup {
    match kind {
        ExternalConnectorKind::Slack
        | ExternalConnectorKind::Telegram
        | ExternalConnectorKind::Discord
        | ExternalConnectorKind::Whatsapp => ConnectorSectionGroup::Messenger,
        ExternalConnectorKind::Gmail
        | ExternalConnectorKind::ImapSmtp
        | ExternalConnectorKind::X
        | ExternalConnectorKind::Threads
        | ExternalConnectorKind::Linkedin => ConnectorSectionGroup::EmailSocial,
    }
}

fn account_caption<'a>(
    label: Option<&str>,
    kind: ExternalConnectorKind,
    id: &str,
    ids: impl Iterator<Item = &'a str>,
) -> String {
    if let Some(name) = label.map(str::trim).filter(|text| !text.is_empty()) {
        return name.to_owned();
    }
    let number = ids.filter(|candidate| *candidate < id).count() + 1;
    format!("{} · 연결 {number}", connector_kind_label(kind))
}

pub fn connector_kind_label(kind: ExternalConnectorKind) -> &'static str {
    match kind {
        ExternalConnectorKind::Slack => "Slack",
        ExternalConnectorKind::Telegram => "Telegram",
        ExternalConnectorKind::Discord => "Discord",
        ExternalConnectorKind::Whatsapp => "WhatsApp",
        ExternalConnectorKind::Gmail => "Gmail",
        ExternalConnectorKind::ImapSmtp => "IMAP (읽기 전용)",
        ExternalConnectorKind::X => "X",
        ExternalConnectorKind::Threads => "Threads",
        ExternalConnectorKind::Linkedin => "LinkedIn",
    }
}

pub fn transport_mode_label(mode: ConnectorTransportMode) -> &'static str {
    mode.korean_badge()
}

pub fn connector_state_badge(state: ExternalConnectorState) -> (&'static str, StatusTone) {
    match state {
        ExternalConnectorState::Connected => ("연결됨", StatusTone::Done),
        ExternalConnectorState::Reconnecting => ("다시 연결 중", StatusTone::Needs),
        ExternalConnectorState::Paused => ("일시 중지", StatusTone::Failed),
        ExternalConnectorState::Error => ("오류", StatusTone::Failed),
        ExternalConnectorState::Disconnected => ("미연결", StatusTone::Idle),
    }
}

pub fn is_connector_gate_blocked(
    gate: &ConnectorGateState,
    host_mode: HostMode,
    estop_active: bool,
) -> bool {
    gate.blocked || estop_active || gate.estop || host_mode != HostMode::Normal
}

pub fn gate_block_reason(
    gate: &ConnectorGateState,
    host_mode: HostMode,
    estop_active: bool,
) -> Option<String> {
    if !is_connector_gate_blocked(gate, host_mode, estop_active) {
        return None;
    }
    if estop_active || gate.estop {
        return Some(
            "전체 봇 멈춤이 켜져 있어 외부 연결 수정·동기화·발송이 모두 잠겼습니다.".to_string(),
        );
    }
    if host_mode != HostMode::Normal || !gate.host_mode.is_empty() && gate.host_mode != "normal" {
        return Some("재개 대기 중에는 외부 연결 작업이 차단됩니다.".to_string());
    }
    Some(
        gate.code
            .as_deref()
            .filter(|r| !r.trim().is_empty())
            .map(|c| format!("보안 게이트({c})에 의해 연결 작업이 잠겼습니다."))
            .unwrap_or_else(|| "보안 게이트에 의해 연결 작업이 잠겼습니다.".to_string()),
    )
}

impl ConnectionsPane {
    pub fn new(cx: &mut Context<Self>, callbacks: ConnectionsPaneCallbacks) -> Self {
        let ops_view = cx.new(ChannelsOpsView::new);
        let _ops_observer = cx.observe(&ops_view, |_, _, cx| cx.notify());
        let pane = cx.weak_entity();
        let pane_sync = cx.weak_entity();
        let pane_linked = cx.weak_entity();
        ops_view.update(cx, |ops, _| {
            ops.set_find_connectors(Rc::new(move |_, cx| {
                let _ = pane.update(cx, |pane, cx| {
                    pane.active_tab = ConnectionsTab::Connectors;
                    cx.notify();
                });
            }));
            ops.set_on_connectors_changed(Rc::new(move |resp, cx| {
                let _ = pane_sync.update(cx, |pane, cx| {
                    pane.apply_connectors_from_ops(resp, cx);
                });
            }));
            ops.set_on_personal_linked(Rc::new(move |cx| {
                let _ = pane_linked.update(cx, |pane, cx| {
                    pane.personal_view.update(cx, |personal, cx| {
                        personal.reload(cx);
                    });
                });
            }));
        });
        let personal_view = cx.new(PersonalConnectionsView::new);
        Self {
            focus_handle: cx.focus_handle(),
            unlink_target: None,
            unlink_focus: crate::ui_components::decision::DecisionFocus::new(cx, 1),
            theme_mode: ThemeMode::Dark,
            active_tab: ConnectionsTab::Connectors,
            ops_view,
            personal_view,
            _ops_observer,
            connectors: Vec::new(),
            mcp_connectors: Vec::new(),
            connections_capabilities: None,
            gate: ConnectorGateState::default(),
            host_mode: HostMode::Normal,
            estop_active: false,
            loading: false,
            busy: false,
            error_message: None,
            status_banner: None,
            scroll: ScrollHandle::new(),
            callbacks,
            layout_probe: None,
        }
    }

    fn probe_children(&self, tag: &'static str, el: gpui::Div) -> gpui::Div {
        if let Some(probe) = &self.layout_probe {
            let cap = Rc::clone(probe);
            el.on_children_prepainted(move |children, _, _| {
                let mut sink = cap.borrow_mut();
                for (ix, child) in children.iter().enumerate() {
                    sink.push((format!("{tag}[{ix}]"), *child));
                }
            })
        } else {
            el
        }
    }

    pub fn set_capabilities(
        &mut self,
        capabilities: Option<desk_protocol::Capabilities>,
        cx: &mut Context<Self>,
    ) {
        self.personal_view.update(cx, |personal, cx| {
            personal.set_personal_action_capability(capabilities.as_ref(), cx);
        });
        self.ops_view.update(cx, |ops, cx| {
            ops.set_capabilities(capabilities, cx);
        });
    }

    pub fn set_connections_capabilities(
        &mut self,
        capabilities: Option<ConnectionsCapabilitiesResponse>,
        cx: &mut Context<Self>,
    ) {
        if self.connections_capabilities != capabilities {
            self.connections_capabilities = capabilities.clone();
            self.ops_view.update(cx, |ops, cx| {
                ops.set_connections_capabilities(capabilities, cx);
            });
            cx.notify();
        }
    }

    pub fn set_backend_context(
        &mut self,
        client_slot: Arc<Mutex<Option<DeskClient>>>,
        runtime: Arc<tokio::runtime::Runtime>,
        cx: &mut Context<Self>,
    ) {
        self.ops_view.update(cx, |ops, cx| {
            ops.set_backend_context(client_slot.clone(), runtime.clone(), cx);
        });
        self.personal_view.update(cx, |personal, cx| {
            personal.set_backend_context(client_slot, runtime, cx);
        });
    }

    pub fn reload_ops(&mut self, cx: &mut Context<Self>) {
        self.ops_view.update(cx, |ops, cx| {
            ops.reload_all(cx);
        });
        self.personal_view.update(cx, |personal, cx| {
            personal.reload(cx);
        });
    }

    fn apply_connectors_from_ops(
        &mut self,
        resp: UnifiedConnectorsResponse,
        cx: &mut Context<Self>,
    ) {
        self.connectors = resp.connectors;
        self.mcp_connectors = resp.mcp_connectors;
        self.gate = resp.gate;
        let blocked = is_connector_gate_blocked(&self.gate, self.host_mode, self.estop_active);
        self.personal_view.update(cx, |personal, cx| {
            personal.set_gate_blocked(blocked, cx);
        });
        cx.notify();
    }

    pub fn apply_response(&mut self, resp: UnifiedConnectorsResponse, cx: &mut Context<Self>) {
        self.connectors = resp.connectors;
        self.mcp_connectors = resp.mcp_connectors;
        self.gate = resp.gate;
        self.loading = false;
        self.busy = false;
        self.error_message = None;
        let runtime_blocked = self.estop_active || self.host_mode != HostMode::Normal;
        let blocked = is_connector_gate_blocked(&self.gate, self.host_mode, self.estop_active);
        let ops_connectors = self.connectors.clone();
        let ops_gate = self.gate.clone();
        self.ops_view.update(cx, |ops, cx| {
            ops.set_connectors_snapshot(ops_connectors, ops_gate, runtime_blocked, cx);
        });
        self.personal_view.update(cx, |personal, cx| {
            personal.set_gate_blocked(blocked, cx);
        });
        cx.notify();
    }

    pub fn set_personal_action_capability(
        &mut self,
        caps: Option<&desk_protocol::Capabilities>,
        cx: &mut Context<Self>,
    ) {
        self.personal_view.update(cx, |personal, cx| {
            personal.set_personal_action_capability(caps, cx);
        });
    }

    pub fn set_runtime_safety(
        &mut self,
        host_mode: HostMode,
        estop_active: bool,
        cx: &mut Context<Self>,
    ) {
        self.host_mode = host_mode;
        self.estop_active = estop_active;
        let runtime_blocked = self.estop_active || self.host_mode != HostMode::Normal;
        let blocked = is_connector_gate_blocked(&self.gate, self.host_mode, self.estop_active);
        let ops_connectors = self.connectors.clone();
        let ops_gate = self.gate.clone();
        self.ops_view.update(cx, |ops, cx| {
            ops.set_connectors_snapshot(ops_connectors, ops_gate, runtime_blocked, cx);
        });
        self.personal_view.update(cx, |personal, cx| {
            personal.set_gate_blocked(blocked, cx);
        });
        cx.notify();
    }

    fn render_gate_banner(&self, palette: &'static ThemePalette) -> Option<gpui::Div> {
        let reason = gate_block_reason(&self.gate, self.host_mode, self.estop_active)?;
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        Some(
            div()
                .w_full()
                .max_w(px(dim::legacy::D860))
                .relative()
                .rounded(px(radius::XL))
                .bg(danger_bg)
                .border_1()
                .border_color(danger_border)
                .px(px(space::S4U))
                .py(px(space::S3U))
                .flex()
                .items_center()
                .gap(px(space::S2_5U))
                .child(icon_svg(IconName::Shield, 15.0, Hsla::from(danger_fg)))
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .gap(px(space::S0_5U))
                        .child(
                            div()
                                .text_size(px(type_scale::UI))
                                .font_weight(FontWeight::BOLD)
                                .text_color(danger_fg)
                                .child("외부 채널 연결이 안전 잠금 상태입니다"),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T11_5))
                                .text_color(rgb(palette.fg2))
                                .child(reason),
                        ),
                ),
        )
    }

    fn identifier(&self, item: &ExternalConnectorStatus) -> String {
        account_caption(
            item.account_label.as_deref(),
            item.kind,
            &item.id,
            self.connectors.iter().map(|c| c.id.as_str()),
        )
    }

    fn can_unlink(&self, target: &ExternalConnectorStatus) -> bool {
        self.active_tab == ConnectionsTab::Connectors
            && !self.busy
            && !self.loading
            && !is_connector_gate_blocked(&self.gate, self.host_mode, self.estop_active)
            && !target.id.trim().is_empty()
            && self
                .connectors
                .iter()
                .filter(|item| item.id == target.id)
                .map(|item| {
                    (
                        &item.kind,
                        &item.credential_fingerprint,
                        &item.account_label,
                        &item.label,
                    )
                })
                .eq(std::iter::once((
                    &target.kind,
                    &target.credential_fingerprint,
                    &target.account_label,
                    &target.label,
                )))
    }

    fn finish_unlink(&mut self, confirm: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.unlink_target.take() else {
            return;
        };
        if self.unlink_focus.is_focused(window) {
            self.focus_handle.focus(window);
            if confirm && self.can_unlink(&target) {
                (self.callbacks.on_delete_connector)(target.id);
            }
        }
        cx.notify();
    }

    fn render_connector_card(
        &self,
        ix: usize,
        item: &ExternalConnectorStatus,
        gate_blocked: bool,
        cx: &mut Context<Self>,
        palette: &'static ThemePalette,
    ) -> gpui::Div {
        let (state_label, state_tone) = connector_state_badge(item.state);
        let controls_enabled = !gate_blocked && !self.busy;
        let can_unlink = self.can_unlink(item);
        let on_test = self.callbacks.on_test_connector.clone();
        let on_sync = self.callbacks.on_sync_connector.clone();
        let target = item.clone();
        let on_reconfigure = self.callbacks.on_open_wizard.clone();
        let id_test = item.id.clone();
        let id_sync = item.id.clone();

        let kind = item.kind;
        let can_sync = matches!(
            item.kind,
            ExternalConnectorKind::Gmail | ExternalConnectorKind::ImapSmtp
        );
        let can_tg_toggle = crate::channels_ops_view::is_switchable_telegram_connector(item);
        let tg_auto_receive = item.auto_receive.unwrap_or(false);
        let tg_badge = can_tg_toggle
            .then(|| crate::channels_ops_view::telegram_receive_badge(item, gate_blocked))
            .flatten();
        let can_personal_link = crate::channels_ops_view::is_linkable_personal_connector(item);
        let ops_view_ref = self.ops_view.read(cx);
        let tg_busy = ops_view_ref.telegram_toggle_busy();
        let tg_err = ops_view_ref
            .telegram_toggle_error(&item.id)
            .map(str::to_string);
        let link_busy = ops_view_ref.personal_link_busy(&item.id);
        let any_link_busy = ops_view_ref.any_personal_link_busy();
        let link_msg = ops_view_ref
            .personal_link_message(&item.id)
            .map(|(ok, s)| (ok, s.to_string()));
        let ops_for_tg = self.ops_view.clone();
        let ops_for_link = self.ops_view.clone();
        let id_tg = item.id.clone();
        let id_link = item.id.clone();
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);

        let mut meta_parts = vec![transport_mode_label(item.transport_mode).to_string()];
        meta_parts.push(self.identifier(item));
        if let Some(fp) = item
            .credential_fingerprint
            .as_deref()
            .filter(|s| !s.is_empty())
        {
            meta_parts.push(format!("키 #{fp}"));
        }
        if item.bound_bot_count > 0 {
            meta_parts.push(format!("연결 봇 {}개", item.bound_bot_count));
        }

        let mut card = div()
            .relative()
            .w_full()
            .rounded(px(radius::XL))
            .bg(rgb(palette.s1))
            .border_1()
            .border_color(rgba(palette.line))
            .shadow(palette.lift_1())
            .px(px(space::S4U))
            .py(px(space::legacy::PX13))
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2_5U))
                    .child(
                        render_fill_column_dense()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(space::S2U))
                                    .child(
                                        div()
                                            .text_size(px(type_scale::legacy::T13_5))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(palette.fg))
                                            .child(format!(
                                                "{} · {}",
                                                connector_kind_label(item.kind),
                                                item.label
                                            )),
                                    )
                                    .child(status_pill(palette, "●", state_label, state_tone)),
                            )
                            .when_some(
                                crate::connections_hub::connector_capability_label_with_capabilities(
                                    item,
                                    self.connections_capabilities.as_ref(),
                                ),
                                |col, cap| {
                                    let show_approval_lock = kind == ExternalConnectorKind::Gmail
                                        && crate::connections_hub::connector_supports_outbound_send_with_capabilities(
                                            item,
                                            self.connections_capabilities.as_ref(),
                                        );
                                    col.child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .items_center()
                                            .gap(px(space::S1_5U))
                                            .child(status_pill(palette, "●", cap, StatusTone::Idle))
                                            .when(show_approval_lock, |row| {
                                                row.child(status_pill(
                                                    palette,
                                                    "●",
                                                    crate::connections_hub::GMAIL_APPROVAL_LOCK_LABEL,
                                                    StatusTone::Idle,
                                                ))
                                            }),
                                    )
                                },
                            )
                            .when_some(tg_badge, |row, (icon, label, tone)| {
                                row.child(status_pill(palette, icon, label, tone))
                            })
                            .child(
                                div()
                                    .text_size(px(type_scale::legacy::T11_5))
                                    .text_color(rgb(palette.fg3))
                                    .child(meta_parts.join(" · ")),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(space::S1_5U))
                            .flex_shrink_0()
                            .when(can_sync, |row| {
                                row.child(render_action_pill(
                                    SharedString::from(format!("conn-sync-{ix}")),
                                    "동기화",
                                    controls_enabled,
                                    palette,
                                    move || on_sync(id_sync.clone()),
                                ))
                            })
                            .when(can_tg_toggle, |row| {
                                let ops_for_tg = ops_for_tg.clone();
                                let id_tg = id_tg.clone();
                                let label = if tg_auto_receive {
                                    "수신 끄기"
                                } else {
                                    "수신 켜기"
                                };
                                row.child(render_action_pill_ev(
                                    SharedString::from(format!("conn-tg-recv-{ix}")),
                                    label,
                                    controls_enabled && !tg_busy,
                                    palette,
                                    cx.listener(move |_, _, _, cx| {
                                        ops_for_tg.update(cx, |ops, cx| {
                                            ops.toggle_telegram_auto_receive(
                                                id_tg.clone(),
                                                !tg_auto_receive,
                                                cx,
                                            );
                                        });
                                    }),
                                ))
                            })
                            .when(can_personal_link, |row| {
                                let ops_for_link = ops_for_link.clone();
                                let id_link = id_link.clone();
                                row.child(render_action_pill_ev(
                                    SharedString::from(format!("conn-personal-link-{ix}")),
                                    if link_busy {
                                        "연결 중…"
                                    } else {
                                        "개인 연결"
                                    },
                                    controls_enabled && !any_link_busy,
                                    palette,
                                    cx.listener(move |_, _, _, cx| {
                                        ops_for_link.update(cx, |ops, cx| {
                                            ops.link_personal_connector(id_link.clone(), kind, cx);
                                        });
                                    }),
                                ))
                            })
                            .child(render_action_pill(
                                SharedString::from(format!("conn-test-{ix}")),
                                "연결 확인",
                                controls_enabled,
                                palette,
                                move || on_test(id_test.clone()),
                            ))
                            .child(render_action_pill(
                                SharedString::from(format!("conn-edit-{ix}")),
                                "재설정",
                                controls_enabled,
                                palette,
                                move || on_reconfigure(Some(kind)),
                            ))
                            .child(
                                div()
                                    .id(SharedString::from(format!("conn-del-{ix}")))
                                    .px(px(space::legacy::PX9))
                                    .py(px(space::legacy::PX5))
                                    .rounded(px(radius::MD))
                                    .bg(danger_bg)
                                    .border_1()
                                    .border_color(danger_border)
                                    .text_size(px(type_scale::legacy::T11_5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(danger_fg)
                                    .when(can_unlink, |d| {
                                        d.cursor_pointer().on_click(cx.listener(
                                            move |this, _, window, cx| {
                                                if this.can_unlink(&target) {
                                                    this.unlink_target = Some(target.clone());
                                                    this.unlink_focus.root.focus(window);
                                                    cx.notify();
                                                }
                                            },
                                        ))
                                    })
                                    .when(!can_unlink, |d| d.opacity(opacity::MUTED))
                                    .child("해제"),
                            ),
                    ),
            );

        if let Some(err) = tg_err.as_deref() {
            card = card.child(
                div()
                    .px(px(space::S2_5U))
                    .py(px(space::S1_5U))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.sunk))
                    .border_1()
                    .border_color(danger_border)
                    .text_size(px(type_scale::XS2))
                    .text_color(danger_fg)
                    .child(format!("수신 설정 변경 실패: {err}")),
            );
        }

        if let Some((ok, msg)) = link_msg.as_ref() {
            card = card.child(if *ok {
                div().child(status_pill(palette, "✓", msg.clone(), StatusTone::Done))
            } else {
                div()
                    .px(px(space::S2_5U))
                    .py(px(space::S1_5U))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.sunk))
                    .border_1()
                    .border_color(danger_border)
                    .text_size(px(type_scale::XS2))
                    .text_color(danger_fg)
                    .child(msg.clone())
            });
        }

        if let Some(err) = item.last_error.as_deref().filter(|s| !s.is_empty()) {
            card = card.child(
                div()
                    .px(px(space::S2_5U))
                    .py(px(space::S1_5U))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.sunk))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .text_size(px(type_scale::XS2))
                    .text_color(danger_fg)
                    .child(format!("최근 오류: {err}")),
            );
        }

        card
    }

    fn render_section(
        &self,
        header: (&'static str, &'static str),
        items: &[&ExternalConnectorStatus],
        default_kind: ExternalConnectorKind,
        gate_blocked: bool,
        cx: &mut Context<Self>,
        palette: &'static ThemePalette,
    ) -> gpui::Div {
        let (title, subtitle) = header;
        let on_add = self.callbacks.on_open_wizard.clone();
        let (action_bg, action_fg) = primary_action_style(palette, !gate_blocked && !self.busy);
        let mut section = render_fixed_column_md().child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(space::S3U))
                .child(
                    render_fill_column_wide()
                        .child(
                            div()
                                .text_size(px(type_scale::BODY))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(palette.fg))
                                .child(title),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T11_5))
                                .text_color(rgb(palette.fg3))
                                .child(subtitle),
                        ),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("conn-add-{title}")))
                        .flex_shrink_0()
                        .px(px(space::legacy::PX11))
                        .py(px(space::S1_5U))
                        .rounded(px(radius::MD))
                        .bg(action_bg)
                        .shadow(palette.lift_1())
                        .text_size(px(type_scale::legacy::T11_5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(action_fg)
                        .whitespace_nowrap()
                        .when(!gate_blocked && !self.busy, |d| {
                            d.cursor_pointer()
                                .on_click(move |_, _, _| on_add(Some(default_kind)))
                        })
                        .child("+ 연결하기"),
                ),
        );

        if items.is_empty() {
            section = section.child(
                div()
                    .w_full()
                    .rounded(px(radius::XL))
                    .bg(rgb(palette.sunk))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .px(px(space::S4U))
                    .py(px(space::S3_5U))
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(rgb(palette.fg3))
                    .child("연결된 계정이 없습니다. 상단 '+ 연결하기'를 눌러 외부 포트를 열지 않고 안전하게 연결하세요."),
            );
        } else {
            for (ix, item) in items.iter().enumerate() {
                section =
                    section.child(self.render_connector_card(ix, item, gate_blocked, cx, palette));
            }
        }
        section
    }
}

fn render_action_pill(
    id: SharedString,
    label: &'static str,
    enabled: bool,
    palette: &'static ThemePalette,
    on_click: impl Fn() + 'static,
) -> gpui::Stateful<gpui::Div> {
    render_action_pill_ev(id, label, enabled, palette, move |_, _, _| on_click())
}

fn render_action_pill_ev(
    id: SharedString,
    label: &'static str,
    enabled: bool,
    palette: &'static ThemePalette,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_shrink_0()
        .whitespace_nowrap()
        .px(px(space::S2_5U))
        .py(px(space::legacy::PX5))
        .rounded(px(radius::MD))
        .bg(rgb(palette.s2))
        .hover(|s| s.bg(rgb(palette.s3)))
        .border_1()
        .border_color(rgba(palette.line2))
        .text_size(px(type_scale::legacy::T11_5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(palette.fg2))
        .when(enabled, |d| d.cursor_pointer().on_click(on_click))
        .when(!enabled, |d| d.opacity(opacity::MUTED))
        .child(label)
}

impl Render for ConnectionsPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.ops_view.read(cx).theme_mode != self.theme_mode {
            let mode = self.theme_mode;
            self.ops_view.update(cx, |ops, cx| {
                ops.theme_mode = mode;
                cx.notify();
            });
        }
        if self.personal_view.read(cx).theme_mode != self.theme_mode {
            let mode = self.theme_mode;
            self.personal_view.update(cx, |personal, cx| {
                personal.theme_mode = mode;
                cx.notify();
            });
        }
        let palette = ThemePalette::for_mode(self.theme_mode);
        let gate_blocked = is_connector_gate_blocked(&self.gate, self.host_mode, self.estop_active);
        let (action_bg, action_fg) = primary_action_style(palette, !gate_blocked && !self.busy);
        let on_refresh = self.callbacks.on_refresh.clone();
        let on_open_wizard = self.callbacks.on_open_wizard.clone();
        let on_open_mobile_pairing = self.callbacks.on_open_mobile_pairing.clone();
        let on_open_mobile_pairing_card = self.callbacks.on_open_mobile_pairing.clone();
        let active_tab = self.active_tab;

        let messenger_items: Vec<&ExternalConnectorStatus> = self
            .connectors
            .iter()
            .filter(|c| connector_kind_group(c.kind) == ConnectorSectionGroup::Messenger)
            .collect();
        let email_social_items: Vec<&ExternalConnectorStatus> = self
            .connectors
            .iter()
            .filter(|c| connector_kind_group(c.kind) == ConnectorSectionGroup::EmailSocial)
            .collect();

        let header = self.probe_children(
            "connections-header",
            div()
                .w_full()
                .flex_shrink_0()
                .flex()
                .flex_wrap()
                .items_start()
                .justify_between()
                .gap(px(space::S3U))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(dim::legacy::D220))
                        .flex()
                        .flex_col()
                        .gap(px(space::S1U))
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T18))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(palette.fg))
                                .child("연결 · 채널"),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T12))
                                .text_color(rgb(palette.fg3))
                                .child("메신저·이메일·소셜 계정을 서버가 허용한 권한 범위 안에서 관리합니다. 외부 발송·게시는 항상 소유자 미리보기 승인 후에만 실행됩니다."),
                        ),
                )
                .child(self.probe_children(
                    "connections-header-actions",
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(space::S2U))
                        .child(render_action_pill(
                            SharedString::from("connections-mobile-pairing"),
                            "모바일 기기 연결",
                            true,
                            palette,
                            move || on_open_mobile_pairing(),
                        ))
                        .child(
                            div()
                                .id("connections-refresh")
                                .px(px(space::S2_5U))
                                .py(px(space::legacy::PX5))
                                .rounded(px(radius::MD))
                                .bg(rgb(palette.s2))
                                .hover(|s| s.bg(rgb(palette.s3)))
                                .border_1()
                                .border_color(rgba(palette.line2))
                                .text_size(px(type_scale::legacy::T11_5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(palette.fg2))
                                .whitespace_nowrap()
                                .flex_shrink_0()
                                .when(!self.loading, |d| {
                                    d.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                                        on_refresh();
                                        this.reload_ops(cx);
                                    }))
                                })
                                .when(self.loading, |d| d.opacity(opacity::MUTED))
                                .child("새로고침"),
                        )
                        .child(
                            div()
                                .id("connections-new-wizard")
                                .px(px(space::legacy::PX13))
                                .py(px(space::legacy::PX7))
                                .rounded(px(radius::MD))
                                .bg(action_bg)
                                .shadow(palette.lift_1())
                                .text_size(px(type_scale::legacy::T12))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(action_fg)
                                .whitespace_nowrap()
                                .flex_shrink_0()
                                .when(!gate_blocked && !self.busy, |d| {
                                    d.cursor_pointer().on_click(move |_, _, _| on_open_wizard(None))
                                })
                                .child("새 채널 연결"),
                        ),
                )),
        );

        let mut tab_strip = div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S1U))
            .border_b_1()
            .border_color(rgba(palette.line));
        for (ix, tab) in ConnectionsTab::ALL.iter().enumerate() {
            let selected = active_tab == *tab;
            let tab_val = *tab;
            tab_strip = tab_strip.child(
                div()
                    .id(("connections-tab", ix))
                    .flex_shrink_0()
                    .px(px(space::S3U))
                    .py(px(space::S2U))
                    .border_b(px(border::THICK))
                    .border_color(if selected {
                        Hsla::from(rgb(palette.ember))
                    } else {
                        Hsla::transparent_black()
                    })
                    .text_size(px(type_scale::UI))
                    .font_weight(if selected {
                        FontWeight::BOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(if selected {
                        rgb(palette.fg)
                    } else {
                        rgb(palette.fg3)
                    })
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.active_tab = tab_val;
                        match tab_val {
                            ConnectionsTab::Connectors => {}
                            ConnectionsTab::Pairings => {
                                this.ops_view.update(cx, |ops, cx| {
                                    ops.set_active_tab(ChannelsOpsTab::Pairings, cx);
                                    ops.reload_if_stale(cx);
                                });
                            }
                            ConnectionsTab::Tickets => {
                                this.ops_view.update(cx, |ops, cx| {
                                    ops.set_active_tab(ChannelsOpsTab::Tickets, cx);
                                    ops.reload_if_stale(cx);
                                });
                            }
                            ConnectionsTab::Inbound => {
                                this.ops_view.update(cx, |ops, cx| {
                                    ops.set_active_tab(ChannelsOpsTab::Inbound, cx);
                                    ops.reload_if_stale(cx);
                                });
                            }
                        }
                        cx.notify();
                    }))
                    .child(tab.label()),
            );
        }

        let mut body_col = div()
            .w_full()
            .max_w(px(dim::legacy::D960))
            .px(px(space::S6U))
            .py(px(space::legacy::PX22))
            .flex()
            .flex_col()
            .gap(px(space::legacy::PX18))
            .child(header)
            .child(self.probe_children("connections-tabs", tab_strip));

        if let Some(banner) = self.render_gate_banner(palette) {
            body_col = body_col.child(banner);
        }

        if active_tab != ConnectionsTab::Connectors {
            body_col = body_col.child(self.ops_view.clone());
            let scroll = crate::ui_components::render_centered_block_scroll_viewport(
                "connections-pane-scroll",
                &self.scroll,
                0.0,
                0.0,
                0.0,
                self.probe_children("connections-body-root", body_col),
            );
            return div()
                .id("connections-pane-root")
                .track_focus(&self.focus_handle)
                .flex_1()
                .min_w_0()
                .min_h_0()
                .h_full()
                .flex()
                .flex_col()
                .overflow_hidden()
                .bg(rgb(palette.bg))
                .child(scroll);
        }

        if let Some(err) = self.error_message.as_deref() {
            let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
            body_col = body_col.child(
                div()
                    .w_full()
                    .max_w(px(dim::legacy::D860))
                    .px(px(space::S3_5U))
                    .py(px(space::S2_5U))
                    .rounded(px(radius::LG))
                    .bg(danger_bg)
                    .border_1()
                    .border_color(danger_border)
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(danger_fg)
                    .child(err.to_string()),
            );
        }

        if let Some(msg) = self.status_banner.as_deref() {
            body_col = body_col.child(
                div()
                    .w_full()
                    .max_w(px(dim::legacy::D860))
                    .px(px(space::S3_5U))
                    .py(px(space::legacy::PX9))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(palette.active_border())
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(rgb(palette.fg))
                    .child(msg.to_string()),
            );
        }

        body_col = body_col
            .child(self.personal_view.clone())
            .child(self.render_section(
                (
                    "메신저 채널",
                    "외부 포트를 열지 않고 Socket Mode · Long-polling · Gateway WSS로 연결합니다.",
                ),
                &messenger_items,
                ExternalConnectorKind::Slack,
                gate_blocked,
                cx,
                palette,
            ))
            .child(self.render_section(
                (
                    "이메일 · 소셜",
                    "Gmail (수신·초안·승인 후 발송) · IMAP (읽기 전용 · SMTP 발송 미지원) · Threads (수신 · 승인 후 게시) · X · LinkedIn (메시지 수신 미지원 · 승인 후 게시)",
                ),
                &email_social_items,
                ExternalConnectorKind::Gmail,
                gate_blocked,
                cx,
                palette,
            ));

        let mut mcp_box = div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .child(
                div()
                    .text_size(px(type_scale::BODY))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(palette.fg))
                    .child("앱 커넥터 (MCP)"),
            );
        if self.mcp_connectors.is_empty() {
            mcp_box = mcp_box.child(
                div()
                    .w_full()
                    .rounded(px(radius::XL))
                    .bg(rgb(palette.sunk))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .px(px(space::S4U))
                    .py(px(space::S3U))
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(rgb(palette.fg3))
                    .child("봇별 MCP 커넥터가 아직 연결되지 않았습니다. 비밀 헤더는 시크릿에 암호화되어 보관됩니다."),
            );
        } else {
            for mcp in &self.mcp_connectors {
                mcp_box = mcp_box.child(
                    div()
                        .w_full()
                        .rounded(px(radius::XL))
                        .bg(rgb(palette.s1))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .px(px(space::S4U))
                        .py(px(space::S3U))
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(space::S0_5U))
                                .child(
                                    div()
                                        .text_size(px(type_scale::legacy::T13))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.fg))
                                        .child(format!(
                                            "{}{}",
                                            mcp.connector_id,
                                            if mcp.verified_read_only {
                                                " (읽기 전용)"
                                            } else {
                                                ""
                                            }
                                        )),
                                )
                                .child(
                                    div()
                                        .text_size(px(type_scale::XS2))
                                        .text_color(rgb(palette.fg3))
                                        .child(format!(
                                            "봇 {} · {}",
                                            mcp.bot_id,
                                            if mcp.has_vault_ref {
                                                "시크릿 키 연결됨"
                                            } else {
                                                "헤더 없음"
                                            }
                                        )),
                                ),
                        )
                        .child(status_pill(
                            palette,
                            "🔒",
                            "시크릿 보호됨",
                            StatusTone::Done,
                        )),
                );
            }
        }
        let mobile_pair_card = div()
            .w_full()
            .flex_shrink_0()
            .rounded(px(radius::XL))
            .bg(rgb(palette.s1))
            .border_1()
            .border_color(rgba(palette.line))
            .shadow(palette.lift_1())
            .px(px(space::S4U))
            .py(px(space::S3_5U))
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(space::S3U))
            .child(
                div()
                    .flex_1()
                    .min_w(px(dim::legacy::D220))
                    .flex()
                    .flex_col()
                    .gap(px(space::legacy::PX3))
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T13_5))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(palette.fg))
                            .child("모바일 기기 · 원격 연결"),
                    )
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T11_5))
                            .text_color(rgb(palette.fg3))
                            .child("QR 코드 스캔, Tailscale HTTPS, 페어링된 모바일 기기 목록 및 연결 해제를 관리합니다."),
                    ),
            )
            .child(render_action_pill(
                SharedString::from("connections-open-mobile-pairing-card"),
                "모바일 기기 연결",
                true,
                palette,
                move || on_open_mobile_pairing_card(),
            ));

        body_col = body_col.child(mobile_pair_card).child(mcp_box);

        let scroll = crate::ui_components::render_centered_block_scroll_viewport(
            "connections-pane-scroll",
            &self.scroll,
            0.0,
            0.0,
            0.0,
            self.probe_children("connections-body-root", body_col),
        );

        let mut root = div()
            .id("connections-pane-root")
            .track_focus(&self.focus_handle)
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(rgb(palette.bg))
            .child(scroll);
        if let Some(item) = &self.unlink_target {
            if self.can_unlink(item) && self.unlink_focus.is_focused(window) {
                let note =
                    "이 연결을 사용하는 봇은 해당 도구를 쓸 수 없습니다. 다른 연결은 유지됩니다.";
                let back = crate::ui_components::render_secondary_button(
                    "unlink-back",
                    "관리로 돌아가기",
                    palette,
                )
                .track_focus(&self.unlink_focus.extra[0])
                .focus(|s| s.shadow(palette.settings_outline(rgb(palette.ring).into())))
                .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        cx.stop_propagation();
                        window.prevent_default();
                        this.finish_unlink(false, window, cx);
                    }
                }))
                .on_click(cx.listener(|this, _, window, cx| this.finish_unlink(false, window, cx)));
                let content = div()
                    .flex()
                    .flex_col()
                    .gap(px(space::S3U))
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(palette.fg))
                            .child(item.label.clone()),
                    )
                    .child(self.identifier(item))
                    .child(
                        div()
                            .bg(rgb(palette.s2))
                            .p(px(space::legacy::PX15))
                            .rounded(px(radius::MD))
                            .child(note),
                    )
                    .child(back);
                root = root.child(
                    crate::ui_components::decision::Decision {
                        kind: crate::ui_components::decision::DecisionKind::Standard,
                        title: "연결을 해제할까요?",
                        submit: "연결 해제",
                        enabled: true,
                    }
                    .render(
                        content,
                        &self.unlink_focus,
                        palette,
                        Self::finish_unlink,
                        window,
                        cx,
                    ),
                );
            } else {
                self.finish_unlink(false, window, cx);
            }
        }
        root
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_messengers_separately_from_email_and_social() {
        assert_eq!(
            connector_kind_group(ExternalConnectorKind::Slack),
            ConnectorSectionGroup::Messenger
        );
        assert_eq!(
            connector_kind_group(ExternalConnectorKind::Telegram),
            ConnectorSectionGroup::Messenger
        );
        assert_eq!(
            connector_kind_group(ExternalConnectorKind::Discord),
            ConnectorSectionGroup::Messenger
        );
        assert_eq!(
            connector_kind_group(ExternalConnectorKind::Gmail),
            ConnectorSectionGroup::EmailSocial
        );
        assert_eq!(
            connector_kind_group(ExternalConnectorKind::ImapSmtp),
            ConnectorSectionGroup::EmailSocial
        );
        assert_eq!(
            connector_kind_group(ExternalConnectorKind::X),
            ConnectorSectionGroup::EmailSocial
        );
    }

    #[test]
    fn missing_accounts_are_distinct_without_showing_internal_ids() {
        let kind = ExternalConnectorKind::Gmail;
        let ids = ["hidden-a", "hidden-b"];
        let first = account_caption(None, kind, ids[0], ids.into_iter());
        let second = account_caption(Some("  "), kind, ids[1], ids.into_iter());
        assert_ne!(first, second);
        assert!(!first.contains("hidden") && !second.contains("hidden"));
        assert_eq!(
            first,
            account_caption(Some(""), kind, ids[0], ids.into_iter().rev())
        );
        assert_eq!(
            account_caption(Some("  개인  "), kind, ids[1], ids.into_iter()),
            "개인"
        );
    }

    #[test]
    fn gate_blocks_when_boot_hold_or_estop_active() {
        let normal = ConnectorGateState {
            blocked: false,
            host_mode: "normal".to_string(),
            estop: false,
            code: None,
        };
        assert!(!is_connector_gate_blocked(&normal, HostMode::Normal, false));
        assert!(is_connector_gate_blocked(
            &normal,
            HostMode::BootHold,
            false
        ));
        assert!(is_connector_gate_blocked(&normal, HostMode::Normal, true));
        let msg = gate_block_reason(&normal, HostMode::BootHold, false).expect("reason");
        assert!(msg.contains("재개 대기"));
    }

    #[test]
    fn imap_label_reports_read_only_without_smtp_claim() {
        let label = connector_kind_label(ExternalConnectorKind::ImapSmtp);
        assert_eq!(label, "IMAP (읽기 전용)");
        assert!(!label.contains("SMTP"));
        assert!(!crate::connections_hub::supports_outbound_send(
            ExternalConnectorKind::ImapSmtp
        ));
    }
}
