use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, Mutex};

use desk_protocol::{
    BiometricChallengeResponse, ChannelActionTicket, ChannelIngressResponse, ChannelPairingRecord,
    ConfirmChannelPairingBody, CreateChannelTicketRequest, DeskClient, InboundEmailPreviewRequest,
    InboundEmailPreviewResponse, InboundTestRequest, InboundTestResponse,
    RequestChannelPairingBody,
};
use gpui::{
    App, Bounds, ClipboardItem, ContentMask, Context, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, FocusHandle, Focusable, FontWeight, Hsla, InteractiveElement, IntoElement,
    KeyDownEvent, MouseButton, ParentElement, Pixels, Point, SharedString, Styled, TextRun,
    UTF16Selection, UnderlineStyle, Window, actions, div, prelude::*, px, rgb, rgba, size,
};
use tokio::runtime::Runtime;

use crate::composer::{ComposerBuffer, CursorBlink, floor_char_boundary};
use crate::icons::{IconName, icon_svg};
use crate::theme::{
    MONO_FONT_FAMILY, StatusTone, ThemeMode, ThemePalette, card_surface, channels_ops,
    danger_pill_colors, is_primary_shortcut_modifier, neutral_chip, primary_action_style, radius,
    space, status_pill, type_scale, well_surface,
};

actions!(desk_channels_ops, [ChannelsOpsPaste, ChannelsOpsCopy]);

const PAIRING_PROVIDERS: [&str; 6] = [
    "telegram", "slack", "discord", "whatsapp", "matrix", "webhook",
];

const INBOUND_PROVIDERS: [&str; 4] = ["telegram", "slack", "discord", "whatsapp"];

const CHANNEL_SCOPES: [&str; 4] = ["board:read", "request:start", "action:approve", "run:abort"];

/// Sub-tab selector shared with `ConnectionsPane`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ChannelsOpsTab {
    #[default]
    Pairings,
    Tickets,
    Inbound,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum ChannelsFieldKey {
    PairSender,
    PairDisplayName,
    PairProjects,
    ConfirmCode(String),
    TicketRecordId,
    TicketChannelId,
    TicketProject,
    TicketRun,
    TicketActionKey,
    TicketChoiceIndex,
    EmailMessageId,
    EmailFrom,
    EmailTo,
    EmailSubject,
    EmailBody,
    InboundSender,
    InboundChannel,
    InboundText,
}

/// Partitioned pairing lists combining explicit `pending` entries with `status == "pending"` items.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PartitionedPairings {
    pub pending: Vec<ChannelPairingRecord>,
    pub paired: Vec<ChannelPairingRecord>,
}

/// Separates pending confirmations from active or revoked channel pairings.
pub fn partition_pairings(
    pairings: &[ChannelPairingRecord],
    pending: &[ChannelPairingRecord],
) -> PartitionedPairings {
    let mut out = PartitionedPairings {
        pending: pending.to_vec(),
        paired: Vec::new(),
    };
    for item in pairings {
        if item.is_pending() {
            let eid = item.effective_id();
            if !out.pending.iter().any(|p| p.effective_id() == eid) {
                out.pending.push(item.clone());
            }
        } else {
            out.paired.push(item.clone());
        }
    }
    out
}

/// Summarizes channel ingress and status responses into display badges.
pub fn summarize_ingress_status(
    ingress: Option<&ChannelIngressResponse>,
    status: Option<&ChannelIngressResponse>,
) -> (bool, usize, bool) {
    let ok = ingress.is_some_and(|r| r.ok) || status.is_some_and(|r| r.ok);
    let channel_count = ingress
        .map(|r| r.channels.len())
        .filter(|n| *n > 0)
        .or_else(|| status.map(|r| r.channels.len()))
        .unwrap_or(0);
    let email_approval_enabled = ingress.is_some_and(|r| r.email_approval_enabled)
        || status.is_some_and(|r| r.email_approval_enabled);
    (ok, channel_count, email_approval_enabled)
}

/// Validates and builds a pairing request payload.
pub fn build_pairing_request(
    provider: &str,
    sender_id: &str,
    display_name: &str,
    scopes: &[String],
    projects_csv: &str,
) -> Result<RequestChannelPairingBody, String> {
    let sender = sender_id.trim();
    let name = display_name.trim();
    if sender.is_empty() || name.is_empty() || scopes.is_empty() {
        return Err(
            "프로바이더, 발신자 ID, 표시 이름, 권한 스코프 1개 이상이 필요합니다.".to_string(),
        );
    }
    let allowed_projects = projects_csv
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    Ok(RequestChannelPairingBody {
        provider: provider.to_string(),
        sender_id: sender.to_string(),
        display_name: name.to_string(),
        requested_scopes: scopes.to_vec(),
        allowed_projects,
    })
}

pub fn build_pairing_confirm_body(
    pairing_id: &str,
    confirmation_code: &str,
) -> Result<ConfirmChannelPairingBody, String> {
    let pid = pairing_id.trim();
    if pid.is_empty() {
        return Err("페어링 ID가 비어 있습니다.".to_string());
    }
    let code = confirmation_code.trim();
    if code.is_empty() {
        return Err("8자리 확인 코드를 입력해 주세요.".to_string());
    }
    Ok(ConfirmChannelPairingBody {
        id: pid.to_string(),
        pairing_id: pid.to_string(),
        confirmation_code: code.to_string(),
        confirmed_human: true,
    })
}

/// Input fields for validating and constructing a `CreateChannelTicketRequest`.
pub struct TicketCreateInput<'a> {
    pub record_id: &'a str,
    pub provider: &'a str,
    pub channel_id: &'a str,
    pub project: &'a str,
    pub run: &'a str,
    pub action_key: &'a str,
    pub is_decide: bool,
    pub choice_index_text: &'a str,
}

struct ChannelFieldSpec {
    id: ElementId,
    key: ChannelsFieldKey,
    label: &'static str,
    placeholder: &'static str,
}

/// Validates and builds a ticket creation request payload.
pub fn build_ticket_create_request(
    input: TicketCreateInput<'_>,
) -> Result<CreateChannelTicketRequest, String> {
    let rec = input.record_id.trim();
    let ch = input.channel_id.trim();
    let proj = input.project.trim();
    let run_id = input.run.trim();
    let key = input.action_key.trim();
    if ch.is_empty() || proj.is_empty() || run_id.is_empty() || key.is_empty() {
        return Err("채널 ID, 프로젝트, 실행 ID, 액션 키를 모두 입력해 주세요.".to_string());
    }
    let op = if input.is_decide { "decide" } else { "approve" };
    let choice_index = if input.is_decide {
        Some(input.choice_index_text.trim().parse::<u32>().unwrap_or(0))
    } else {
        None
    };
    Ok(CreateChannelTicketRequest {
        record_id: if rec.is_empty() {
            "manual-record".to_string()
        } else {
            rec.to_string()
        },
        provider: input.provider.to_string(),
        channel_id: ch.to_string(),
        project: proj.to_string(),
        run: run_id.to_string(),
        action_key: key.to_string(),
        op: op.to_string(),
        choice_index,
    })
}

/// Native GPUI sub-views for channel pairings, action tickets, and inbound inspection.
pub struct ChannelsOpsView {
    pub focus_handle: FocusHandle,
    pub theme_mode: ThemeMode,
    pub active_tab: ChannelsOpsTab,
    client_slot: Option<Arc<Mutex<Option<DeskClient>>>>,
    runtime: Option<Arc<Runtime>>,
    pairings: Vec<ChannelPairingRecord>,
    pending_pairings: Vec<ChannelPairingRecord>,
    tickets: Vec<ChannelActionTicket>,
    selected_ticket_id: Option<String>,
    ingress: Option<ChannelIngressResponse>,
    status_summary: Option<ChannelIngressResponse>,
    issued_pairing_token: Option<(String, String)>,
    biometric_challenge: Option<BiometricChallengeResponse>,
    email_preview_result: Option<InboundEmailPreviewResponse>,
    inbound_test_result: Option<InboundTestResponse>,
    loading: bool,
    busy: bool,
    error_message: Option<String>,
    status_banner: Option<String>,
    pair_provider_idx: usize,
    pair_sender: ComposerBuffer,
    pair_display_name: ComposerBuffer,
    pair_scopes: Vec<String>,
    pair_projects_csv: ComposerBuffer,
    confirm_codes: HashMap<String, ComposerBuffer>,
    ticket_record_id: ComposerBuffer,
    ticket_provider_idx: usize,
    ticket_channel_id: ComposerBuffer,
    ticket_project: ComposerBuffer,
    ticket_run: ComposerBuffer,
    ticket_action_key: ComposerBuffer,
    ticket_op_decide: bool,
    ticket_choice_index: ComposerBuffer,
    email_message_id: ComposerBuffer,
    email_from: ComposerBuffer,
    email_to: ComposerBuffer,
    email_subject: ComposerBuffer,
    email_body: ComposerBuffer,
    inbound_provider_idx: usize,
    inbound_sender: ComposerBuffer,
    inbound_channel: ComposerBuffer,
    inbound_text: ComposerBuffer,
    active_field: Option<ChannelsFieldKey>,
    cursor_blink: CursorBlink,
    caret_visible: bool,
    field_geometry: HashMap<ChannelsFieldKey, (Bounds<Pixels>, Pixels)>,
    request_generation: u64,
}

impl Focusable for ChannelsOpsView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

fn seeded_buffer(initial: &str) -> ComposerBuffer {
    let mut buf = ComposerBuffer::new();
    buf.replace_text_in_range(None, initial);
    buf
}

impl ChannelsOpsView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            theme_mode: ThemeMode::Dark,
            active_tab: ChannelsOpsTab::Pairings,
            client_slot: None,
            runtime: None,
            pairings: Vec::new(),
            pending_pairings: Vec::new(),
            tickets: Vec::new(),
            selected_ticket_id: None,
            ingress: None,
            status_summary: None,
            issued_pairing_token: None,
            biometric_challenge: None,
            email_preview_result: None,
            inbound_test_result: None,
            loading: false,
            busy: false,
            error_message: None,
            status_banner: None,
            pair_provider_idx: 0,
            pair_sender: ComposerBuffer::new(),
            pair_display_name: ComposerBuffer::new(),
            pair_scopes: vec!["board:read".to_string()],
            pair_projects_csv: ComposerBuffer::new(),
            confirm_codes: HashMap::new(),
            ticket_record_id: ComposerBuffer::new(),
            ticket_provider_idx: 0,
            ticket_channel_id: seeded_buffer("chat-1"),
            ticket_project: ComposerBuffer::new(),
            ticket_run: ComposerBuffer::new(),
            ticket_action_key: ComposerBuffer::new(),
            ticket_op_decide: false,
            ticket_choice_index: seeded_buffer("0"),
            email_message_id: seeded_buffer("msg-preview-1"),
            email_from: seeded_buffer("operator@example.com"),
            email_to: seeded_buffer("desk@localhost"),
            email_subject: seeded_buffer("실행 상태 요약 요청"),
            email_body: seeded_buffer("최근 실행 상태를 확인해 주세요."),
            inbound_provider_idx: 0,
            inbound_sender: seeded_buffer("tg_operator"),
            inbound_channel: seeded_buffer("chat-1"),
            inbound_text: seeded_buffer("/board"),
            active_field: None,
            cursor_blink: CursorBlink::default(),
            caret_visible: false,
            field_geometry: HashMap::new(),
            request_generation: 0,
        }
    }

    pub fn set_backend_context(
        &mut self,
        client_slot: Arc<Mutex<Option<DeskClient>>>,
        runtime: Arc<Runtime>,
        cx: &mut Context<Self>,
    ) {
        self.client_slot = Some(client_slot);
        self.runtime = Some(runtime);
        self.reload_all(cx);
    }

    pub fn set_active_tab(&mut self, tab: ChannelsOpsTab, cx: &mut Context<Self>) {
        self.active_tab = tab;
        self.error_message = None;
        cx.notify();
    }

    pub fn set_snapshot_data(
        &mut self,
        pairings: Vec<ChannelPairingRecord>,
        pending: Vec<ChannelPairingRecord>,
        tickets: Vec<ChannelActionTicket>,
        ingress: Option<ChannelIngressResponse>,
        cx: &mut Context<Self>,
    ) {
        let partitioned = partition_pairings(&pairings, &pending);
        self.pairings = partitioned.paired;
        self.pending_pairings = partitioned.pending;
        self.tickets = tickets;
        self.selected_ticket_id = self.tickets.first().map(|t| t.action_id.clone());
        self.ingress = ingress;
        cx.notify();
    }

    fn current_client(&self) -> Result<DeskClient, String> {
        let slot = self
            .client_slot
            .as_ref()
            .ok_or_else(|| "서버 연결이 아직 초기화되지 않았습니다.".to_string())?;
        let guard = slot
            .lock()
            .map_err(|_| "클라이언트 잠금 오류".to_string())?;
        guard
            .as_ref()
            .cloned()
            .ok_or_else(|| "실행 중인 AgentFlow 서버에 연결되어 있지 않습니다.".to_string())
    }

    fn spawn_backend_task<T, F, A>(&mut self, cx: &mut Context<Self>, work: F, apply: A)
    where
        T: Send + 'static,
        F: std::future::Future<Output = Result<T, String>> + Send + 'static,
        A: FnOnce(&mut Self, Result<T, String>, &mut Context<Self>) + 'static,
    {
        let Some(runtime) = self.runtime.clone() else {
            self.error_message = Some("백엔드 런타임이 준비되지 않았습니다.".to_string());
            cx.notify();
            return;
        };
        let (tx, rx) = async_channel::bounded::<Result<T, String>>(1);
        runtime.spawn(async move {
            let outcome = work.await;
            let _ = tx.send(outcome).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(result) = rx.recv().await {
                let _ = this.update(cx, |view, cx| {
                    apply(view, result, cx);
                });
            }
        })
        .detach();
    }

    pub fn reload_all(&mut self, cx: &mut Context<Self>) {
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        self.loading = true;
        self.error_message = None;
        self.request_generation = self.request_generation.wrapping_add(1);
        let req_gen = self.request_generation;
        cx.notify();

        self.spawn_backend_task(
            cx,
            async move {
                let (pairings_res, tickets_res, ingress_res, status_res) = tokio::join!(
                    client.get_channel_pairings(),
                    client.list_channel_tickets(),
                    client.get_channel_ingress(),
                    client.get_channel_status(),
                );
                let pairings = pairings_res.map_err(|e| e.to_string())?;
                let tickets = tickets_res.map_err(|e| e.to_string())?;
                let ingress = ingress_res.ok();
                let status = status_res.ok();
                Ok((pairings, tickets, ingress, status))
            },
            move |view, result, cx| {
                if view.request_generation != req_gen {
                    return;
                }
                view.loading = false;
                match result {
                    Ok((pairings_resp, tickets_resp, ingress, status)) => {
                        view.set_snapshot_data(
                            pairings_resp.pairings,
                            pairings_resp.pending,
                            tickets_resp.tickets,
                            ingress,
                            cx,
                        );
                        if view.ticket_record_id.text().trim().is_empty()
                            && let Some(first_active) =
                                view.pairings.iter().find(|p| !p.is_revoked())
                        {
                            view.ticket_record_id
                                .replace_text_in_range(None, first_active.effective_id());
                        }
                        view.status_summary = status;
                    }
                    Err(err) => {
                        view.error_message = Some(err);
                    }
                }
                cx.notify();
            },
        );
    }

    fn active_composer(&self) -> Option<&ComposerBuffer> {
        match self.active_field.as_ref()? {
            ChannelsFieldKey::PairSender => Some(&self.pair_sender),
            ChannelsFieldKey::PairDisplayName => Some(&self.pair_display_name),
            ChannelsFieldKey::PairProjects => Some(&self.pair_projects_csv),
            ChannelsFieldKey::ConfirmCode(id) => self.confirm_codes.get(id),
            ChannelsFieldKey::TicketRecordId => Some(&self.ticket_record_id),
            ChannelsFieldKey::TicketChannelId => Some(&self.ticket_channel_id),
            ChannelsFieldKey::TicketProject => Some(&self.ticket_project),
            ChannelsFieldKey::TicketRun => Some(&self.ticket_run),
            ChannelsFieldKey::TicketActionKey => Some(&self.ticket_action_key),
            ChannelsFieldKey::TicketChoiceIndex => Some(&self.ticket_choice_index),
            ChannelsFieldKey::EmailMessageId => Some(&self.email_message_id),
            ChannelsFieldKey::EmailFrom => Some(&self.email_from),
            ChannelsFieldKey::EmailTo => Some(&self.email_to),
            ChannelsFieldKey::EmailSubject => Some(&self.email_subject),
            ChannelsFieldKey::EmailBody => Some(&self.email_body),
            ChannelsFieldKey::InboundSender => Some(&self.inbound_sender),
            ChannelsFieldKey::InboundChannel => Some(&self.inbound_channel),
            ChannelsFieldKey::InboundText => Some(&self.inbound_text),
        }
    }

    fn active_composer_mut(&mut self) -> Option<&mut ComposerBuffer> {
        let key = self.active_field.clone()?;
        match key {
            ChannelsFieldKey::PairSender => Some(&mut self.pair_sender),
            ChannelsFieldKey::PairDisplayName => Some(&mut self.pair_display_name),
            ChannelsFieldKey::PairProjects => Some(&mut self.pair_projects_csv),
            ChannelsFieldKey::ConfirmCode(id) => Some(self.confirm_codes.entry(id).or_default()),
            ChannelsFieldKey::TicketRecordId => Some(&mut self.ticket_record_id),
            ChannelsFieldKey::TicketChannelId => Some(&mut self.ticket_channel_id),
            ChannelsFieldKey::TicketProject => Some(&mut self.ticket_project),
            ChannelsFieldKey::TicketRun => Some(&mut self.ticket_run),
            ChannelsFieldKey::TicketActionKey => Some(&mut self.ticket_action_key),
            ChannelsFieldKey::TicketChoiceIndex => Some(&mut self.ticket_choice_index),
            ChannelsFieldKey::EmailMessageId => Some(&mut self.email_message_id),
            ChannelsFieldKey::EmailFrom => Some(&mut self.email_from),
            ChannelsFieldKey::EmailTo => Some(&mut self.email_to),
            ChannelsFieldKey::EmailSubject => Some(&mut self.email_subject),
            ChannelsFieldKey::EmailBody => Some(&mut self.email_body),
            ChannelsFieldKey::InboundSender => Some(&mut self.inbound_sender),
            ChannelsFieldKey::InboundChannel => Some(&mut self.inbound_channel),
            ChannelsFieldKey::InboundText => Some(&mut self.inbound_text),
        }
    }

    fn focus_field(&mut self, key: ChannelsFieldKey, window: &mut Window, cx: &mut Context<Self>) {
        if let ChannelsFieldKey::ConfirmCode(ref id) = key {
            self.confirm_codes.entry(id.clone()).or_default();
        }
        self.active_field = Some(key);
        self.focus_handle.focus(window);
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        cx.notify();
    }

    fn on_paste(&mut self, _: &ChannelsOpsPaste, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        let Some(text) = item.text() else {
            return;
        };
        let single_line = text.replace(['\r', '\n'], " ");
        if let Some(buf) = self.active_composer_mut() {
            buf.replace_text_in_range(None, &single_line);
            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
            cx.notify();
        }
    }

    fn on_copy(&mut self, _: &ChannelsOpsCopy, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(buf) = self.active_composer() else {
            return;
        };
        let range = buf.selected_range();
        let text = if !range.is_empty() {
            buf.text()[range].to_string()
        } else {
            buf.text().to_string()
        };
        if !text.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.active_field.is_none() {
            return;
        }
        if is_primary_shortcut_modifier(&event.keystroke.modifiers) {
            match event.keystroke.key.as_str() {
                "a" | "A" => {
                    if let Some(buf) = self.active_composer_mut() {
                        buf.select_all();
                        cx.notify();
                    }
                    cx.stop_propagation();
                    return;
                }
                "v" | "V" => {
                    if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                        let single = text.replace(['\r', '\n'], " ");
                        if let Some(buf) = self.active_composer_mut() {
                            buf.replace_text_in_range(None, &single);
                            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                            cx.notify();
                        }
                    }
                    cx.stop_propagation();
                    return;
                }
                "c" | "C" => {
                    if let Some(buf) = self.active_composer() {
                        let sel = buf.selected_range();
                        let copied = if sel.is_empty() {
                            buf.text().to_string()
                        } else {
                            buf.text()[sel].to_string()
                        };
                        if !copied.is_empty() {
                            cx.write_to_clipboard(ClipboardItem::new_string(copied));
                        }
                    }
                    cx.stop_propagation();
                    return;
                }
                _ => {}
            }
        }

        let handled = match event.keystroke.key.as_str() {
            "backspace" => self
                .active_composer_mut()
                .is_some_and(ComposerBuffer::backspace),
            "delete" => self
                .active_composer_mut()
                .is_some_and(ComposerBuffer::delete),
            "left" => {
                if let Some(buf) = self.active_composer_mut() {
                    buf.move_left();
                    true
                } else {
                    false
                }
            }
            "right" => {
                if let Some(buf) = self.active_composer_mut() {
                    buf.move_right();
                    true
                } else {
                    false
                }
            }
            "home" => {
                if let Some(buf) = self.active_composer_mut() {
                    buf.move_home();
                    true
                } else {
                    false
                }
            }
            "end" => {
                if let Some(buf) = self.active_composer_mut() {
                    buf.move_end();
                    true
                } else {
                    false
                }
            }
            "escape" => {
                self.active_field = None;
                true
            }
            _ => false,
        };
        if handled {
            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
            cx.notify();
            cx.stop_propagation();
        }
    }

    fn submit_pairing_request(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let provider = PAIRING_PROVIDERS[self.pair_provider_idx % PAIRING_PROVIDERS.len()];
        let body = match build_pairing_request(
            provider,
            self.pair_sender.text(),
            self.pair_display_name.text(),
            &self.pair_scopes,
            self.pair_projects_csv.text(),
        ) {
            Ok(b) => b,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        self.busy = true;
        self.error_message = None;
        self.status_banner = None;
        cx.notify();

        self.spawn_backend_task(
            cx,
            async move {
                client
                    .request_channel_pairing(&body)
                    .await
                    .map_err(|e| e.to_string())
            },
            |view, result, cx| {
                view.busy = false;
                match result {
                    Ok(resp) => {
                        view.pair_sender.clear();
                        view.pair_display_name.clear();
                        view.pair_projects_csv.clear();
                        let created_id = resp
                            .id
                            .or_else(|| resp.pending.map(|p| p.effective_id().to_string()))
                            .unwrap_or_else(|| "신규 요청".to_string());
                        view.status_banner = Some(match resp.confirmation_code {
                            Some(code) if !code.trim().is_empty() => format!(
                                "페어링 요청을 생성했습니다 ({created_id}). 확인 코드: {}",
                                code.trim()
                            ),
                            _ => format!("페어링 요청을 생성했습니다 ({created_id})."),
                        });
                        view.reload_all(cx);
                    }
                    Err(err) => {
                        view.error_message = Some(err);
                    }
                }
                cx.notify();
            },
        );
    }

    fn confirm_pairing(&mut self, pairing_id: String, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let code = self
            .confirm_codes
            .get(&pairing_id)
            .map(|b| b.text().trim().to_string())
            .unwrap_or_default();
        let body = match build_pairing_confirm_body(&pairing_id, &code) {
            Ok(b) => b,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        self.busy = true;
        self.error_message = None;
        self.status_banner = None;
        cx.notify();

        self.spawn_backend_task(
            cx,
            async move {
                client
                    .confirm_channel_pairing(&body)
                    .await
                    .map_err(|e| e.to_string())
            },
            move |view, result, cx| {
                view.busy = false;
                match result {
                    Ok(resp) => {
                        view.confirm_codes.remove(&pairing_id);
                        if let Some(token) = resp.token {
                            let label = resp
                                .record
                                .map(|r| r.effective_display_name())
                                .unwrap_or_else(|| pairing_id.clone());
                            view.issued_pairing_token = Some((label, token));
                        }
                        view.status_banner = Some(format!(
                            "채널 페어링을 로컬에서 승인했습니다 ({pairing_id})."
                        ));
                        view.reload_all(cx);
                    }
                    Err(err) => {
                        view.error_message = Some(err);
                    }
                }
                cx.notify();
            },
        );
    }

    fn revoke_pairing(&mut self, pairing_id: String, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        self.busy = true;
        self.error_message = None;
        cx.notify();

        self.spawn_backend_task(
            cx,
            async move {
                client
                    .delete_channel_pairing(&pairing_id)
                    .await
                    .map_err(|e| e.to_string())
            },
            |view, result, cx| {
                view.busy = false;
                match result {
                    Ok(_) => {
                        view.status_banner = Some("페어링을 해제했습니다.".to_string());
                        view.reload_all(cx);
                    }
                    Err(err) => {
                        view.error_message = Some(err);
                    }
                }
                cx.notify();
            },
        );
    }

    fn submit_issue_ticket(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let provider = PAIRING_PROVIDERS[self.ticket_provider_idx % PAIRING_PROVIDERS.len()];
        let req = match build_ticket_create_request(TicketCreateInput {
            record_id: self.ticket_record_id.text(),
            provider,
            channel_id: self.ticket_channel_id.text(),
            project: self.ticket_project.text(),
            run: self.ticket_run.text(),
            action_key: self.ticket_action_key.text(),
            is_decide: self.ticket_op_decide,
            choice_index_text: self.ticket_choice_index.text(),
        }) {
            Ok(r) => r,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        self.busy = true;
        self.error_message = None;
        self.status_banner = None;
        cx.notify();

        let issue_payload = serde_json::to_value(&req).unwrap_or_else(|_| serde_json::json!({}));
        self.spawn_backend_task(
            cx,
            async move {
                let channel_res = client
                    .create_channel_ticket(&req)
                    .await
                    .map_err(|e| e.to_string())?;
                let bot_res = client
                    .issue_bot_ticket(&issue_payload)
                    .await
                    .map_err(|e| e.to_string())?;
                Ok((channel_res, bot_res))
            },
            |view, result, cx| {
                view.busy = false;
                match result {
                    Ok((ch_resp, bot_resp)) => {
                        view.ticket_action_key.clear();
                        if let Some(t) = ch_resp.ticket {
                            view.selected_ticket_id = Some(t.action_id.clone());
                            view.status_banner =
                                Some(format!("ActionTicket을 발급했습니다 ({}).", t.action_id));
                        } else if bot_resp.ok || ch_resp.ok {
                            view.status_banner =
                                Some("티켓 발급 요청이 서버에 반영되었습니다.".to_string());
                        }
                        view.reload_all(cx);
                    }
                    Err(err) => {
                        view.error_message = Some(err);
                    }
                }
                cx.notify();
            },
        );
    }

    fn dispatch_selected_or_form_ticket(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        let selected = self
            .selected_ticket_id
            .as_deref()
            .and_then(|id| self.tickets.iter().find(|t| t.action_id == id))
            .or_else(|| self.tickets.first());
        let payload = if let Some(ticket) = selected {
            serde_json::json!({
                "kind": "ticket",
                "ticketId": ticket.action_id,
                "provider": ticket.provider,
                "channelId": ticket.channel_id,
                "project": ticket.project,
                "run": ticket.run,
                "actionKey": ticket.action_key,
                "challenge": self.biometric_challenge.as_ref().map(|c| c.challenge.clone()),
            })
        } else {
            serde_json::json!({
                "kind": "ticket",
                "provider": PAIRING_PROVIDERS[self.ticket_provider_idx % PAIRING_PROVIDERS.len()],
                "channelId": self.ticket_channel_id.text().trim(),
                "project": self.ticket_project.text().trim(),
                "run": self.ticket_run.text().trim(),
                "actionKey": self.ticket_action_key.text().trim(),
                "challenge": self.biometric_challenge.as_ref().map(|c| c.challenge.clone()),
            })
        };
        self.busy = true;
        self.error_message = None;
        cx.notify();

        self.spawn_backend_task(
            cx,
            async move {
                client
                    .dispatch_bot_ticket(&payload)
                    .await
                    .map_err(|e| e.to_string())
            },
            |view, result, cx| {
                view.busy = false;
                match result {
                    Ok(_) => {
                        view.status_banner = Some("봇 티켓 전달을 실행했습니다.".to_string());
                        view.reload_all(cx);
                    }
                    Err(err) => {
                        view.error_message = Some(err);
                    }
                }
                cx.notify();
            },
        );
    }

    fn request_biometric_challenge(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        self.busy = true;
        self.error_message = None;
        cx.notify();

        self.spawn_backend_task(
            cx,
            async move {
                client
                    .create_ticket_biometric_challenge()
                    .await
                    .map_err(|e| e.to_string())
            },
            |view, result, cx| {
                view.busy = false;
                match result {
                    Ok(challenge) => {
                        view.status_banner = Some(format!(
                            "생체 인증 챌린지를 발급했습니다 (유효 {}초).",
                            challenge.expires_in_seconds
                        ));
                        view.biometric_challenge = Some(challenge);
                    }
                    Err(err) => {
                        view.error_message = Some(err);
                    }
                }
                cx.notify();
            },
        );
    }

    fn revoke_ticket(&mut self, action_id: String, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        self.busy = true;
        self.error_message = None;
        cx.notify();

        self.spawn_backend_task(
            cx,
            async move {
                client
                    .revoke_channel_ticket(&action_id)
                    .await
                    .map_err(|e| e.to_string())
            },
            |view, result, cx| {
                view.busy = false;
                match result {
                    Ok(_) => {
                        view.status_banner = Some("ActionTicket을 폐기했습니다.".to_string());
                        view.reload_all(cx);
                    }
                    Err(err) => {
                        view.error_message = Some(err);
                    }
                }
                cx.notify();
            },
        );
    }

    fn submit_email_preview(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let req = InboundEmailPreviewRequest {
            message_id: self.email_message_id.text().trim().to_string(),
            from: self.email_from.text().trim().to_string(),
            to: self.email_to.text().trim().to_string(),
            subject: self.email_subject.text().trim().to_string(),
            body_text: self.email_body.text().to_string(),
        };
        if req.from.is_empty() || req.subject.is_empty() {
            self.error_message =
                Some("보낸 사람(From)과 제목(Subject)을 입력해 주세요.".to_string());
            cx.notify();
            return;
        }
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        self.busy = true;
        self.error_message = None;
        cx.notify();

        self.spawn_backend_task(
            cx,
            async move {
                client
                    .preview_inbound_email(&req)
                    .await
                    .map_err(|e| e.to_string())
            },
            |view, result, cx| {
                view.busy = false;
                match result {
                    Ok(resp) => {
                        view.email_preview_result = Some(resp);
                        view.status_banner =
                            Some("수신 이메일 읽기 전용 미리보기를 생성했습니다.".to_string());
                    }
                    Err(err) => {
                        view.error_message = Some(err);
                    }
                }
                cx.notify();
            },
        );
    }

    fn submit_inbound_test(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let sender = self.inbound_sender.text().trim().to_string();
        let channel = self.inbound_channel.text().trim().to_string();
        if sender.is_empty() || channel.is_empty() {
            self.error_message = Some("발신자 ID와 채널 ID를 입력해 주세요.".to_string());
            cx.notify();
            return;
        }
        let provider =
            INBOUND_PROVIDERS[self.inbound_provider_idx % INBOUND_PROVIDERS.len()].to_string();
        let req = InboundTestRequest {
            provider,
            sender_id: sender,
            channel_id: channel,
            text: self.inbound_text.text().to_string(),
        };
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        self.busy = true;
        self.error_message = None;
        cx.notify();

        self.spawn_backend_task(
            cx,
            async move {
                client
                    .test_channel_inbound(&req)
                    .await
                    .map_err(|e| e.to_string())
            },
            |view, result, cx| {
                view.busy = false;
                match result {
                    Ok(resp) => {
                        view.inbound_test_result = Some(resp);
                        view.status_banner =
                            Some("수신 명령 허용 여부를 확인했습니다.".to_string());
                    }
                    Err(err) => {
                        view.error_message = Some(err);
                    }
                }
                cx.notify();
            },
        );
    }

    fn render_input_field(
        &self,
        spec: ChannelFieldSpec,
        palette: &'static ThemePalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let ChannelFieldSpec {
            id,
            key,
            label,
            placeholder,
        } = spec;
        let is_active = self.active_field.as_ref() == Some(&key);
        let is_focused = self.focus_handle.is_focused(window);
        let buf = match &key {
            ChannelsFieldKey::PairSender => &self.pair_sender,
            ChannelsFieldKey::PairDisplayName => &self.pair_display_name,
            ChannelsFieldKey::PairProjects => &self.pair_projects_csv,
            ChannelsFieldKey::ConfirmCode(pid) => {
                self.confirm_codes.get(pid).unwrap_or(&self.pair_sender)
            }
            ChannelsFieldKey::TicketRecordId => &self.ticket_record_id,
            ChannelsFieldKey::TicketChannelId => &self.ticket_channel_id,
            ChannelsFieldKey::TicketProject => &self.ticket_project,
            ChannelsFieldKey::TicketRun => &self.ticket_run,
            ChannelsFieldKey::TicketActionKey => &self.ticket_action_key,
            ChannelsFieldKey::TicketChoiceIndex => &self.ticket_choice_index,
            ChannelsFieldKey::EmailMessageId => &self.email_message_id,
            ChannelsFieldKey::EmailFrom => &self.email_from,
            ChannelsFieldKey::EmailTo => &self.email_to,
            ChannelsFieldKey::EmailSubject => &self.email_subject,
            ChannelsFieldKey::EmailBody => &self.email_body,
            ChannelsFieldKey::InboundSender => &self.inbound_sender,
            ChannelsFieldKey::InboundChannel => &self.inbound_channel,
            ChannelsFieldKey::InboundText => &self.inbound_text,
        };
        let empty_buf = ComposerBuffer::new();
        let buf_ref = match &key {
            ChannelsFieldKey::ConfirmCode(pid) => self.confirm_codes.get(pid).unwrap_or(&empty_buf),
            _ => buf,
        };
        let click_key = key.clone();
        div()
            .flex_1()
            .min_w(px(180.0))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .text_size(px(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(palette.fg3))
                    .child(label),
            )
            .child(
                div()
                    .id(id)
                    .w_full()
                    .min_w_0()
                    .h(px(34.0))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.sunk))
                    .border_1()
                    .border_color(if is_active {
                        palette.active_border()
                    } else {
                        rgba(palette.line2)
                    })
                    .overflow_hidden()
                    .cursor_text()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            this.focus_field(click_key.clone(), window, cx);
                        }),
                    )
                    .child(ChannelsTextInputHook {
                        view: cx.entity(),
                        key,
                        palette,
                        placeholder,
                        text: buf_ref.text().to_string(),
                        selected: buf_ref.selected_range(),
                        marked: buf_ref.marked_range(),
                        is_active,
                        focused: is_focused && self.caret_visible,
                    }),
            )
    }

    fn render_pairings_tab(
        &self,
        palette: &'static ThemePalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut root = div()
            .w_full()
            .max_w(px(channels_ops::MAX_WIDTH_PX))
            .flex()
            .flex_col()
            .gap(px(space::S3_5U));
        let (action_bg, action_fg) = primary_action_style(palette, !self.busy);
        let provider_label = PAIRING_PROVIDERS[self.pair_provider_idx % PAIRING_PROVIDERS.len()];

        if let Some((label, token)) = &self.issued_pairing_token {
            root = root.child(
                well_surface(palette)
                    .w_full()
                    .p(px(14.0))
                    .border_color(palette.tint_border(palette.done))
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(palette.done))
                                    .child(format!("{label} 페어링 토큰 발급됨 (1회만 표시)")),
                            )
                            .child(render_small_pill(
                                "pair-token-dismiss",
                                "닫기",
                                true,
                                palette,
                                cx.listener(|this, _, _, cx| {
                                    this.issued_pairing_token = None;
                                    cx.notify();
                                }),
                            )),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .px(px(10.0))
                            .py(px(6.0))
                            .rounded(px(radius::SM))
                            .bg(rgb(palette.s1))
                            .font_family(MONO_FONT_FAMILY)
                            .text_size(px(11.0))
                            .text_color(rgb(palette.fg))
                            .child(token.clone()),
                    ),
            );
        }

        let mut scope_chips = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S1_5U))
            .child(
                div()
                    .text_size(px(type_scale::legacy::T11_5))
                    .text_color(rgb(palette.fg3))
                    .child("허용 스코프:"),
            );
        for (ix, scope) in CHANNEL_SCOPES.iter().enumerate() {
            let active = self.pair_scopes.iter().any(|s| s == scope);
            let scope_owned = (*scope).to_string();
            scope_chips = scope_chips.child(
                div()
                    .id(("pair-scope", ix))
                    .flex_shrink_0()
                    .px(px(9.0))
                    .py(px(4.0))
                    .rounded(px(radius::PILL))
                    .bg(if active {
                        palette.tint_bg(palette.ember)
                    } else {
                        rgb(palette.s2)
                    })
                    .border_1()
                    .border_color(if active {
                        palette.tint_border(palette.ember)
                    } else {
                        rgba(palette.line2)
                    })
                    .text_size(px(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if active {
                        rgb(palette.ember)
                    } else {
                        rgb(palette.fg2)
                    })
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(pos) = this.pair_scopes.iter().position(|s| s == &scope_owned) {
                            this.pair_scopes.remove(pos);
                        } else {
                            this.pair_scopes.push(scope_owned.clone());
                        }
                        cx.notify();
                    }))
                    .child(*scope),
            );
        }

        let request_card = card_surface(palette)
            .w_full()
            .p(px(16.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(icon_svg(IconName::Plus, 14.0, Hsla::from(rgb(palette.fg3))))
                            .child(
                                div()
                                    .text_size(px(13.5))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(palette.fg))
                                    .child("채널 페어링 요청"),
                            ),
                    )
                    .child(render_small_pill(
                        "pair-cycle-provider",
                        &format!("프로바이더: {provider_label}"),
                        !self.busy,
                        palette,
                        cx.listener(|this, _, _, cx| {
                            this.pair_provider_idx =
                                (this.pair_provider_idx + 1) % PAIRING_PROVIDERS.len();
                            cx.notify();
                        }),
                    )),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(self.render_input_field(
                        ChannelFieldSpec {
                            id: "pair-sender-input".into(),
                            key: ChannelsFieldKey::PairSender,
                            label: "발신자 ID",
                            placeholder: "tg_user_42 / U012345",
                        },
                        palette,
                        window,
                        cx,
                    ))
                    .child(self.render_input_field(
                        ChannelFieldSpec {
                            id: "pair-display-name-input".into(),
                            key: ChannelsFieldKey::PairDisplayName,
                            label: "표시 이름",
                            placeholder: "운영자 휴대전화",
                        },
                        palette,
                        window,
                        cx,
                    ))
                    .child(self.render_input_field(
                        ChannelFieldSpec {
                            id: "pair-projects-input".into(),
                            key: ChannelsFieldKey::PairProjects,
                            label: "허용 프로젝트 (쉼표 구분, 선택)",
                            placeholder: "proj-core, proj-web",
                        },
                        palette,
                        window,
                        cx,
                    )),
            )
            .child(scope_chips)
            .child(
                div().w_full().flex().justify_end().child(
                    div()
                        .id("pair-submit-btn")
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
                        .when(!self.busy, |d| {
                            d.cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                                this.submit_pairing_request(cx);
                            }))
                        })
                        .child("페어링 요청 생성"),
                ),
            );
        root = root.child(request_card);

        if !self.pending_pairings.is_empty() {
            let mut pending_card = card_surface(palette)
                .w_full()
                .p(px(16.0))
                .border_color(palette.needs_rim_border())
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(
                    div()
                        .text_size(px(13.5))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(palette.fg))
                        .child(format!("로컬 확인 대기 ({})", self.pending_pairings.len())),
                );
            for (ix, item) in self.pending_pairings.iter().enumerate() {
                let pid = item.effective_id().to_string();
                let pid_confirm = pid.clone();
                let scopes = item.effective_scopes().join(", ");
                pending_card = pending_card.child(
                    well_surface(palette)
                        .w_full()
                        .p(px(12.0))
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(200.0))
                                .flex()
                                .flex_col()
                                .gap(px(3.0))
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.fg))
                                        .child(format!(
                                            "{} ({}:{})",
                                            item.effective_display_name(),
                                            item.effective_provider(),
                                            item.effective_sender_id()
                                        )),
                                )
                                .child(
                                    div()
                                        .font_family(MONO_FONT_FAMILY)
                                        .text_size(px(11.0))
                                        .text_color(rgb(palette.fg3))
                                        .child(format!("스코프: {scopes} · ID: {pid}")),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(8.0))
                                .child(div().w(px(channels_ops::CONFIRM_CODE_INPUT_W_PX)).child(
                                    self.render_input_field(
                                        ChannelFieldSpec {
                                            id: ("pair-confirm-code", ix).into(),
                                            key: ChannelsFieldKey::ConfirmCode(pid.clone()),
                                            label: "확인 코드",
                                            placeholder: "8자리 코드",
                                        },
                                        palette,
                                        window,
                                        cx,
                                    ),
                                ))
                                .child(
                                    div()
                                        .id(("pair-confirm-btn", ix))
                                        .px(px(11.0))
                                        .py(px(7.0))
                                        .rounded(px(radius::MD))
                                        .bg(action_bg)
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(action_fg)
                                        .whitespace_nowrap()
                                        .flex_shrink_0()
                                        .when(!self.busy, |d| {
                                            d.cursor_pointer().on_click(cx.listener(
                                                move |this, _, _, cx| {
                                                    this.confirm_pairing(pid_confirm.clone(), cx);
                                                },
                                            ))
                                        })
                                        .child("로컬 승인"),
                                ),
                        ),
                );
            }
            root = root.child(pending_card);
        }

        let mut paired_card = card_surface(palette)
            .w_full()
            .p(px(16.0))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(
                div()
                    .text_size(px(13.5))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(palette.fg))
                    .child(format!("페어링된 채널 ({})", self.pairings.len())),
            );
        if self.pairings.is_empty() {
            paired_card = paired_card.child(
                well_surface(palette)
                    .w_full()
                    .p(px(12.0))
                    .text_size(px(12.0))
                    .text_color(rgb(palette.fg3))
                    .child("등록된 채널 페어링이 없습니다. 위에서 요청을 만든 뒤 로컬 승인하세요."),
            );
        } else {
            let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
            for (ix, record) in self.pairings.iter().enumerate() {
                let revoked = record.is_revoked();
                let pid = record.effective_id().to_string();
                let pid_del = pid.clone();
                let scopes = record.effective_scopes().join(", ");
                let projects = record.effective_allowed_projects();
                let project_note = if projects.is_empty() {
                    "전체 프로젝트".to_string()
                } else {
                    projects.join(", ")
                };
                paired_card = paired_card.child(
                    well_surface(palette)
                        .w_full()
                        .p(px(12.0))
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(200.0))
                                .flex()
                                .flex_col()
                                .gap(px(4.0))
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .text_size(px(12.5))
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(rgb(palette.fg))
                                                .child(record.effective_display_name()),
                                        )
                                        .child(neutral_chip(
                                            palette,
                                            format!(
                                                "{}:{}",
                                                record.effective_provider(),
                                                record.effective_sender_id()
                                            ),
                                        ))
                                        .child(status_pill(
                                            palette,
                                            if revoked { "✕" } else { "✓" },
                                            if revoked { "해제됨" } else { "활성" },
                                            if revoked {
                                                StatusTone::Failed
                                            } else {
                                                StatusTone::Done
                                            },
                                        )),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(rgb(palette.fg3))
                                        .child(format!("스코프: {scopes} · {project_note}")),
                                ),
                        )
                        .when(!revoked, |row| {
                            row.child(
                                div()
                                    .id(("pair-revoke-btn", ix))
                                    .px(px(10.0))
                                    .py(px(5.5))
                                    .rounded(px(radius::MD))
                                    .bg(danger_bg)
                                    .border_1()
                                    .border_color(danger_border)
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(danger_fg)
                                    .whitespace_nowrap()
                                    .flex_shrink_0()
                                    .when(!self.busy, |d| {
                                        d.cursor_pointer().on_click(cx.listener(
                                            move |this, _, _, cx| {
                                                this.revoke_pairing(pid_del.clone(), cx);
                                            },
                                        ))
                                    })
                                    .child("해제"),
                            )
                        }),
                );
            }
        }
        root.child(paired_card)
    }

    fn render_tickets_tab(
        &self,
        palette: &'static ThemePalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut root = div()
            .w_full()
            .max_w(px(channels_ops::MAX_WIDTH_PX))
            .flex()
            .flex_col()
            .gap(px(space::S3_5U));
        let (action_bg, action_fg) = primary_action_style(palette, !self.busy);
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        let selected_ticket = self
            .selected_ticket_id
            .as_deref()
            .and_then(|id| self.tickets.iter().find(|t| t.action_id == id))
            .or_else(|| self.tickets.first());

        let mut queue_card = card_surface(palette)
            .w_full()
            .p(px(16.0))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(px(13.5))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(palette.fg))
                            .child(format!("ActionTicket 대기열 ({})", self.tickets.len())),
                    )
                    .child(render_small_pill(
                        "ticket-biometric-btn",
                        "생체 인증 챌린지 발급",
                        !self.busy,
                        palette,
                        cx.listener(|this, _, _, cx| {
                            this.request_biometric_challenge(cx);
                        }),
                    )),
            );

        if let Some(challenge) = &self.biometric_challenge {
            queue_card = queue_card.child(
                well_surface(palette)
                    .w_full()
                    .px(px(12.0))
                    .py(px(8.0))
                    .border_color(palette.tint_border(palette.done))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .font_family(MONO_FONT_FAMILY)
                            .text_size(px(11.0))
                            .text_color(rgb(palette.fg))
                            .child(format!("챌린지: {}", challenge.challenge)),
                    )
                    .child(status_pill(
                        palette,
                        "✓",
                        format!("{}초 유효", challenge.expires_in_seconds),
                        StatusTone::Done,
                    )),
            );
        }

        if self.tickets.is_empty() {
            queue_card = queue_card.child(
                well_surface(palette)
                    .w_full()
                    .p(px(12.0))
                    .text_size(px(12.0))
                    .text_color(rgb(palette.fg3))
                    .child("활성 ActionTicket이 없습니다. 아래에서 새 티켓을 발급하거나 봇 티켓을 전달하세요."),
            );
        } else {
            for (ix, ticket) in self.tickets.iter().enumerate() {
                let consumed = ticket.consumed_at.is_some();
                let is_selected = selected_ticket.is_some_and(|s| s.action_id == ticket.action_id);
                let tid = ticket.action_id.clone();
                queue_card = queue_card.child(
                    div()
                        .id(("ticket-row", ix))
                        .w_full()
                        .p(px(10.0))
                        .rounded(px(radius::LG))
                        .bg(if is_selected {
                            rgb(palette.s2)
                        } else {
                            rgb(palette.sunk)
                        })
                        .border_1()
                        .border_color(if is_selected {
                            palette.active_border()
                        } else {
                            rgba(palette.line)
                        })
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.selected_ticket_id = Some(tid.clone());
                            cx.notify();
                        }))
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(180.0))
                                .flex()
                                .flex_col()
                                .gap(px(3.0))
                                .child(
                                    div()
                                        .font_family(MONO_FONT_FAMILY)
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.fg))
                                        .child(ticket.action_id.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(rgb(palette.fg3))
                                        .child(format!(
                                            "{} · {}/{} · {}",
                                            ticket.provider, ticket.project, ticket.run, ticket.op
                                        )),
                                ),
                        )
                        .child(status_pill(
                            palette,
                            if consumed { "✓" } else { "●" },
                            if consumed { "사용됨" } else { "대기" },
                            if consumed {
                                StatusTone::Idle
                            } else {
                                StatusTone::Needs
                            },
                        )),
                );
            }
        }

        if let Some(ticket) = selected_ticket {
            let aid_revoke = ticket.action_id.clone();
            queue_card = queue_card.child(
                well_surface(palette)
                    .w_full()
                    .p(px(12.0))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(format!("선택된 티켓 상세 · {}", ticket.action_id)),
                            )
                            .when(ticket.consumed_at.is_none(), |row| {
                                row.child(
                                    div()
                                        .id("ticket-revoke-selected")
                                        .px(px(10.0))
                                        .py(px(5.0))
                                        .rounded(px(radius::MD))
                                        .bg(danger_bg)
                                        .border_1()
                                        .border_color(danger_border)
                                        .text_size(px(11.5))
                                        .text_color(danger_fg)
                                        .whitespace_nowrap()
                                        .when(!self.busy, |d| {
                                            d.cursor_pointer().on_click(cx.listener(
                                                move |this, _, _, cx| {
                                                    this.revoke_ticket(aid_revoke.clone(), cx);
                                                },
                                            ))
                                        })
                                        .child("티켓 폐기"),
                                )
                            }),
                    )
                    .child(
                        div()
                            .font_family(MONO_FONT_FAMILY)
                            .text_size(px(11.0))
                            .text_color(rgb(palette.fg2))
                            .child(format!(
                                "채널: {}:{} · 액션 키: {} · 명령: /approve {}",
                                ticket.provider,
                                ticket.channel_id,
                                ticket.action_key,
                                ticket.action_id
                            )),
                    ),
            );
        }
        root = root.child(queue_card);

        let ticket_provider = PAIRING_PROVIDERS[self.ticket_provider_idx % PAIRING_PROVIDERS.len()];
        let issue_card = card_surface(palette)
            .w_full()
            .p(px(16.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(px(13.5))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(palette.fg))
                            .child("채널 ActionTicket 발급 및 전달"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(6.0))
                            .child(render_small_pill(
                                "ticket-provider-cycle",
                                &format!("프로바이더: {ticket_provider}"),
                                !self.busy,
                                palette,
                                cx.listener(|this, _, _, cx| {
                                    this.ticket_provider_idx =
                                        (this.ticket_provider_idx + 1) % PAIRING_PROVIDERS.len();
                                    cx.notify();
                                }),
                            ))
                            .child(render_small_pill(
                                "ticket-op-toggle",
                                if self.ticket_op_decide {
                                    "작업: decide"
                                } else {
                                    "작업: approve"
                                },
                                !self.busy,
                                palette,
                                cx.listener(|this, _, _, cx| {
                                    this.ticket_op_decide = !this.ticket_op_decide;
                                    cx.notify();
                                }),
                            )),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(self.render_input_field(
                        ChannelFieldSpec {
                            id: "ticket-record-input".into(),
                            key: ChannelsFieldKey::TicketRecordId,
                            label: "페어링 레코드 ID",
                            placeholder: "pair-...",
                        },
                        palette,
                        window,
                        cx,
                    ))
                    .child(self.render_input_field(
                        ChannelFieldSpec {
                            id: "ticket-channel-input".into(),
                            key: ChannelsFieldKey::TicketChannelId,
                            label: "채널 / 채팅 ID",
                            placeholder: "chat-1 / C01234",
                        },
                        palette,
                        window,
                        cx,
                    ))
                    .child(self.render_input_field(
                        ChannelFieldSpec {
                            id: "ticket-project-input".into(),
                            key: ChannelsFieldKey::TicketProject,
                            label: "프로젝트 ID",
                            placeholder: "proj-core",
                        },
                        palette,
                        window,
                        cx,
                    ))
                    .child(self.render_input_field(
                        ChannelFieldSpec {
                            id: "ticket-run-input".into(),
                            key: ChannelsFieldKey::TicketRun,
                            label: "실행 ID",
                            placeholder: "run-101",
                        },
                        palette,
                        window,
                        cx,
                    ))
                    .child(self.render_input_field(
                        ChannelFieldSpec {
                            id: "ticket-action-key-input".into(),
                            key: ChannelsFieldKey::TicketActionKey,
                            label: "액션 키",
                            placeholder: "ak-approve-1",
                        },
                        palette,
                        window,
                        cx,
                    ))
                    .when(self.ticket_op_decide, |row| {
                        row.child(self.render_input_field(
                            ChannelFieldSpec {
                                id: "ticket-choice-input".into(),
                                key: ChannelsFieldKey::TicketChoiceIndex,
                                label: "선택지 인덱스",
                                placeholder: "0",
                            },
                            palette,
                            window,
                            cx,
                        ))
                    }),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(palette.fg3))
                            .child("발급된 코드는 1회용이며 지정한 발신자만 쓸 수 있고 만료되면 자동 차단됩니다."),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.0))
                            .child(render_small_pill(
                                "ticket-dispatch-btn",
                                "봇 티켓 전달",
                                !self.busy,
                                palette,
                                cx.listener(|this, _, _, cx| {
                                    this.dispatch_selected_or_form_ticket(cx);
                                }),
                            ))
                            .child(
                                div()
                                    .id("ticket-issue-submit")
                                    .px(px(13.0))
                                    .py(px(7.0))
                                    .rounded(px(radius::MD))
                                    .bg(action_bg)
                                    .shadow(palette.lift_1())
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(action_fg)
                                    .whitespace_nowrap()
                                    .flex_shrink_0()
                                    .when(!self.busy, |d| {
                                        d.cursor_pointer().on_click(cx.listener(
                                            |this, _, _, cx| {
                                                this.submit_issue_ticket(cx);
                                            },
                                        ))
                                    })
                                    .child("ActionTicket 발급"),
                            ),
                    ),
            );
        root.child(issue_card)
    }

    fn render_inbound_tab(
        &self,
        palette: &'static ThemePalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut root = div()
            .w_full()
            .max_w(px(channels_ops::MAX_WIDTH_PX))
            .flex()
            .flex_col()
            .gap(px(space::S3_5U));
        let (action_bg, action_fg) = primary_action_style(palette, !self.busy);
        let (ingress_ok, channel_count, email_approval_enabled) =
            summarize_ingress_status(self.ingress.as_ref(), self.status_summary.as_ref());

        let status_card = card_surface(palette)
            .w_full()
            .p(px(16.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(px(13.5))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(palette.fg))
                            .child("외부 수신 · 채널 상태"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(6.0))
                            .child(status_pill(
                                palette,
                                if ingress_ok { "✓" } else { "●" },
                                if ingress_ok {
                                    "보안 검사 정상"
                                } else {
                                    "확인 필요"
                                },
                                if ingress_ok {
                                    StatusTone::Done
                                } else {
                                    StatusTone::Idle
                                },
                            ))
                            .child(status_pill(
                                palette,
                                "🔒",
                                if email_approval_enabled {
                                    "이메일 승인 허용"
                                } else {
                                    "이메일 승인 차단"
                                },
                                if email_approval_enabled {
                                    StatusTone::Needs
                                } else {
                                    StatusTone::Sealed
                                },
                            )),
                    ),
            )
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(rgb(palette.fg3))
                    .child(format!(
                        "등록된 외부 채널 {}개 · 들어오는 이메일은 항상 읽기·초안 작성까지만 허용됩니다.",
                        channel_count
                    )),
            );
        root = root.child(status_card);

        let mut email_card = card_surface(palette)
            .w_full()
            .p(px(16.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(
                div()
                    .text_size(px(13.5))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(palette.fg))
                    .child("수신 이메일 미리보기"),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(self.render_input_field(
                        ChannelFieldSpec {
                            id: "email-msg-id-input".into(),
                            key: ChannelsFieldKey::EmailMessageId,
                            label: "메시지 ID",
                            placeholder: "msg-preview-1",
                        },
                        palette,
                        window,
                        cx,
                    ))
                    .child(self.render_input_field(
                        ChannelFieldSpec {
                            id: "email-from-input".into(),
                            key: ChannelsFieldKey::EmailFrom,
                            label: "보낸 사람 (From)",
                            placeholder: "operator@example.com",
                        },
                        palette,
                        window,
                        cx,
                    ))
                    .child(self.render_input_field(
                        ChannelFieldSpec {
                            id: "email-to-input".into(),
                            key: ChannelsFieldKey::EmailTo,
                            label: "받는 사람 (To)",
                            placeholder: "desk@localhost",
                        },
                        palette,
                        window,
                        cx,
                    ))
                    .child(self.render_input_field(
                        ChannelFieldSpec {
                            id: "email-subject-input".into(),
                            key: ChannelsFieldKey::EmailSubject,
                            label: "제목 (Subject)",
                            placeholder: "실행 상태 확인",
                        },
                        palette,
                        window,
                        cx,
                    )),
            )
            .child(self.render_input_field(
                ChannelFieldSpec {
                    id: "email-body-input".into(),
                    key: ChannelsFieldKey::EmailBody,
                    label: "이메일 본문",
                    placeholder: "본문을 입력하세요",
                },
                palette,
                window,
                cx,
            ))
            .child(
                div().w_full().flex().justify_end().child(
                    div()
                        .id("email-preview-submit")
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
                        .when(!self.busy, |d| {
                            d.cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                                this.submit_email_preview(cx);
                            }))
                        })
                        .child("이메일 미리보기 실행"),
                ),
            );
        if let Some(preview) = &self.email_preview_result {
            let formatted = serde_json::to_string_pretty(
                preview
                    .trigger
                    .as_ref()
                    .or(preview.preview.as_ref())
                    .unwrap_or(&serde_json::Value::Null),
            )
            .unwrap_or_default();
            email_card = email_card.child(
                well_surface(palette)
                    .w_full()
                    .p(px(space::S3U))
                    .flex()
                    .flex_col()
                    .gap(px(space::S1_5U))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(space::S1_5U))
                            .child(status_pill(
                                palette,
                                if preview.approval_allowed {
                                    "⚠"
                                } else {
                                    "🔒"
                                },
                                if preview.approval_allowed {
                                    "승인 허용"
                                } else {
                                    "승인 차단 (안전)"
                                },
                                if preview.approval_allowed {
                                    StatusTone::Needs
                                } else {
                                    StatusTone::Done
                                },
                            )),
                    )
                    .child(
                        div()
                            .font_family(MONO_FONT_FAMILY)
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg2))
                            .child(formatted),
                    ),
            );
        }
        root = root.child(email_card);

        let inbound_provider =
            INBOUND_PROVIDERS[self.inbound_provider_idx % INBOUND_PROVIDERS.len()];
        let mut tester_card = card_surface(palette)
            .w_full()
            .p(px(16.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(px(13.5))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(palette.fg))
                            .child("수신 명령 허용 여부 테스트"),
                    )
                    .child(render_small_pill(
                        "inbound-provider-cycle",
                        &format!("프로바이더: {inbound_provider}"),
                        !self.busy,
                        palette,
                        cx.listener(|this, _, _, cx| {
                            this.inbound_provider_idx =
                                (this.inbound_provider_idx + 1) % INBOUND_PROVIDERS.len();
                            cx.notify();
                        }),
                    )),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(self.render_input_field(
                        ChannelFieldSpec {
                            id: "inbound-sender-input".into(),
                            key: ChannelsFieldKey::InboundSender,
                            label: "발신자 ID",
                            placeholder: "tg_operator",
                        },
                        palette,
                        window,
                        cx,
                    ))
                    .child(self.render_input_field(
                        ChannelFieldSpec {
                            id: "inbound-channel-input".into(),
                            key: ChannelsFieldKey::InboundChannel,
                            label: "채널 ID",
                            placeholder: "chat-1",
                        },
                        palette,
                        window,
                        cx,
                    ))
                    .child(self.render_input_field(
                        ChannelFieldSpec {
                            id: "inbound-text-input".into(),
                            key: ChannelsFieldKey::InboundText,
                            label: "메시지 텍스트",
                            placeholder: "/board, /start proj Check, /approve act_1",
                        },
                        palette,
                        window,
                        cx,
                    )),
            )
            .child(
                div().w_full().flex().justify_end().child(
                    div()
                        .id("inbound-test-submit")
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
                        .when(!self.busy, |d| {
                            d.cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                                this.submit_inbound_test(cx);
                            }))
                        })
                        .child("허용 여부 확인"),
                ),
            );

        if let Some(test_res) = &self.inbound_test_result {
            let verdict_label = match test_res.would_allow {
                Some(true) => "허용됨",
                Some(false) => "차단 / 미신뢰",
                None => "서버 응답 확인",
            };
            let verdict_tone = match test_res.would_allow {
                Some(true) => StatusTone::Done,
                Some(false) => StatusTone::Failed,
                None => StatusTone::Idle,
            };
            let details = test_res
                .parsed_command
                .as_ref()
                .map(|v| serde_json::to_string_pretty(v).unwrap_or_default())
                .unwrap_or_else(|| {
                    format!(
                        "ok: {}, 반환 티켓 {}건",
                        test_res.ok,
                        test_res.tickets.len()
                    )
                });
            tester_card = tester_card.child(
                well_surface(palette)
                    .w_full()
                    .p(px(12.0))
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.0))
                            .child(status_pill(palette, "●", verdict_label, verdict_tone))
                            .when_some(test_res.sender_paired, |row, paired| {
                                row.child(neutral_chip(
                                    palette,
                                    if paired {
                                        "페어링된 발신자"
                                    } else {
                                        "미등록 발신자"
                                    },
                                ))
                            }),
                    )
                    .child(
                        div()
                            .font_family(MONO_FONT_FAMILY)
                            .text_size(px(11.0))
                            .text_color(rgb(palette.fg2))
                            .child(details),
                    ),
            );
        }
        root.child(tester_card)
    }

    pub fn render_tab_contents(
        &self,
        palette: &'static ThemePalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut col = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(space::S3_5U));

        if let Some(err) = self.error_message.as_deref() {
            let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
            col = col.child(
                div()
                    .w_full()
                    .max_w(px(860.0))
                    .px(px(14.0))
                    .py(px(10.0))
                    .rounded(px(radius::LG))
                    .bg(danger_bg)
                    .border_1()
                    .border_color(danger_border)
                    .text_size(px(12.0))
                    .text_color(danger_fg)
                    .child(err.to_string()),
            );
        }

        if let Some(msg) = self.status_banner.as_deref() {
            col = col.child(
                div()
                    .w_full()
                    .max_w(px(860.0))
                    .px(px(14.0))
                    .py(px(9.0))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(palette.active_border())
                    .text_size(px(12.0))
                    .text_color(rgb(palette.fg))
                    .child(msg.to_string()),
            );
        }

        let content = match self.active_tab {
            ChannelsOpsTab::Pairings => self.render_pairings_tab(palette, window, cx),
            ChannelsOpsTab::Tickets => self.render_tickets_tab(palette, window, cx),
            ChannelsOpsTab::Inbound => self.render_inbound_tab(palette, window, cx),
        };
        col.child(content)
    }
}

impl EntityInputHandler for ChannelsOpsView {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        self.active_composer_mut()?
            .text_for_range(range_utf16, adjusted_range)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.active_composer()?.selected_text_range_utf16(),
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.active_composer()?.marked_text_range_utf16()
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(buf) = self.active_composer_mut() {
            buf.unmark_text();
            cx.notify();
        }
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let single_line = text.replace(['\r', '\n'], " ");
        if let Some(buf) = self.active_composer_mut() {
            buf.replace_text_in_range(range_utf16, &single_line);
            self.error_message = None;
            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
            cx.notify();
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let single_line = new_text.replace(['\r', '\n'], " ");
        if let Some(buf) = self.active_composer_mut() {
            buf.replace_and_mark_text_in_range(range_utf16, &single_line, new_selected_range);
            self.error_message = None;
            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
            cx.notify();
        }
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let (bounds, caret_x) = self
            .active_field
            .as_ref()
            .and_then(|k| self.field_geometry.get(k).copied())
            .unwrap_or((element_bounds, element_bounds.left() + px(10.0)));
        Some(Bounds::new(
            gpui::point(caret_x, bounds.top() + px(8.0)),
            size(px(10.0), px(18.0)),
        ))
    }

    fn character_index_for_point(
        &mut self,
        _point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

impl Render for ChannelsOpsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = ThemePalette::for_mode(self.theme_mode);
        let is_focused = self.focus_handle.is_focused(window);
        let should_blink =
            is_focused && self.active_field.is_some() && !self.busy && window.is_window_active();
        self.caret_visible = CursorBlink::sync(self, |v| &mut v.cursor_blink, should_blink, cx);

        div()
            .id("channels-ops-view")
            .key_context("ChannelsOpsView")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_paste))
            .on_action(cx.listener(Self::on_copy))
            .on_key_down(cx.listener(Self::on_key_down))
            .w_full()
            .child(self.render_tab_contents(palette, window, cx))
    }
}

fn render_small_pill(
    id: &'static str,
    label: &str,
    enabled: bool,
    palette: &'static ThemePalette,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .px(px(10.0))
        .py(px(5.0))
        .rounded(px(radius::MD))
        .bg(rgb(palette.s2))
        .hover(|s| s.bg(rgb(palette.s3)))
        .border_1()
        .border_color(rgba(palette.line2))
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(palette.fg2))
        .whitespace_nowrap()
        .flex_shrink_0()
        .when(enabled, |d| d.cursor_pointer().on_click(on_click))
        .when(!enabled, |d| d.opacity(0.45))
        .child(label.to_string())
}

struct ChannelsTextInputHook {
    view: Entity<ChannelsOpsView>,
    key: ChannelsFieldKey,
    palette: &'static ThemePalette,
    placeholder: &'static str,
    text: String,
    selected: Range<usize>,
    marked: Option<Range<usize>>,
    is_active: bool,
    focused: bool,
}

impl IntoElement for ChannelsTextInputHook {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl gpui::Element for ChannelsTextInputHook {
    type RequestLayoutState = ();
    type PrepaintState = Option<gpui::ShapedLine>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        let mut style = gpui::Style::default();
        style.size.width = gpui::relative(1.0).into();
        style.size.height = px(34.0).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let clean = self.text.replace('\n', " ");
        let display: SharedString = if clean.is_empty() {
            self.placeholder.into()
        } else {
            clean.clone().into()
        };
        let color = if clean.is_empty() {
            rgb(self.palette.fg4).into()
        } else {
            rgb(self.palette.fg).into()
        };
        let font = gpui::font(".SystemUIFont");
        let runs = if !clean.is_empty()
            && let Some(marked) = &self.marked
        {
            let m_start = floor_char_boundary(&display, marked.start);
            let m_end = floor_char_boundary(&display, marked.end);
            let mut r = Vec::new();
            if m_start > 0 {
                r.push(TextRun {
                    len: m_start,
                    font: font.clone(),
                    color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                });
            }
            if m_end > m_start {
                r.push(TextRun {
                    len: m_end - m_start,
                    font: font.clone(),
                    color: rgb(self.palette.fg).into(),
                    background_color: Some(rgba(self.palette.ime_bg).into()),
                    underline: Some(UnderlineStyle {
                        color: Some(rgb(self.palette.term_cursor).into()),
                        thickness: px(2.0),
                        wavy: false,
                    }),
                    strikethrough: None,
                });
            }
            if display.len() > m_end {
                r.push(TextRun {
                    len: display.len() - m_end,
                    font,
                    color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                });
            }
            r
        } else {
            vec![TextRun {
                len: display.len(),
                font,
                color,
                background_color: None,
                underline: None,
                strikethrough: None,
            }]
        };
        let shaped = window
            .text_system()
            .shape_line(display, px(12.0), &runs, None);
        let cursor_utf8 = if clean.is_empty() {
            0
        } else {
            floor_char_boundary(&clean, self.selected.end)
        };
        let caret_x = bounds.left() + px(10.0) + shaped.x_for_index(cursor_utf8);
        let key = self.key.clone();
        self.view.update(cx, |view, _| {
            view.field_geometry.insert(key, (bounds, caret_x));
        });
        Some(shaped)
    }

    fn paint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if self.is_active {
            let focus_handle = self.view.read(cx).focus_handle.clone();
            window.handle_input(
                &focus_handle,
                ElementInputHandler::new(bounds, self.view.clone()),
                cx,
            );
        }
        if let Some(line) = prepaint.take() {
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                let origin = gpui::point(bounds.left() + px(10.0), bounds.top() + px(8.0));
                let _ = line.paint(origin, px(18.0), window, cx);
                if self.is_active && self.focused {
                    let cursor_utf8 = if self.text.is_empty() {
                        0
                    } else {
                        self.selected.end.min(line.len())
                    };
                    let cx_pos = origin.x + line.x_for_index(cursor_utf8);
                    window.paint_quad(gpui::fill(
                        Bounds::new(gpui::point(cx_pos, origin.y), size(px(2.0), px(16.0))),
                        rgb(self.palette.term_cursor),
                    ));
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partitions_pending_and_paired_entries_without_duplicates() {
        let pending_entry = ChannelPairingRecord {
            id: "pair-1".to_string(),
            status: Some("pending".to_string()),
            ..Default::default()
        };
        let active_entry = ChannelPairingRecord {
            id: "pair-2".to_string(),
            status: Some("confirmed".to_string()),
            ..Default::default()
        };
        let partitioned = partition_pairings(
            &[pending_entry.clone(), active_entry],
            std::slice::from_ref(&pending_entry),
        );
        assert_eq!(partitioned.pending.len(), 1);
        assert_eq!(partitioned.paired.len(), 1);
        assert_eq!(partitioned.paired[0].effective_id(), "pair-2");
    }

    #[test]
    fn validates_pairing_and_ticket_inputs_with_clear_korean_messages() {
        assert!(
            build_pairing_request("telegram", "", "Name", &["board:read".to_string()], "").is_err()
        );
        let ok_req = build_pairing_request(
            "telegram",
            "tg_42",
            "Ops",
            &["board:read".to_string()],
            "proj-a, proj-b",
        )
        .unwrap();
        assert_eq!(ok_req.allowed_projects, vec!["proj-a", "proj-b"]);

        assert!(
            build_ticket_create_request(TicketCreateInput {
                record_id: "",
                provider: "slack",
                channel_id: "",
                project: "proj",
                run: "run",
                action_key: "ak",
                is_decide: false,
                choice_index_text: "0",
            })
            .is_err()
        );
        let ok_ticket = build_ticket_create_request(TicketCreateInput {
            record_id: "",
            provider: "slack",
            channel_id: "C123",
            project: "proj",
            run: "run-1",
            action_key: "ak-1",
            is_decide: true,
            choice_index_text: "2",
        })
        .unwrap();
        assert_eq!(ok_ticket.op, "decide");
        assert_eq!(ok_ticket.choice_index, Some(2));
    }

    #[test]
    fn channels_ops_view_source_has_no_raw_hex_or_forbidden_brands() {
        let prod_source = include_str!("channels_ops_view.rs")
            .split("#[cfg(test)]")
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        let forbidden = [
            concat!("or", "ca"),
            concat!("open", "bot"),
            concat!("code", "den"),
            concat!("open", "design"),
        ];
        for token in forbidden {
            assert!(!prod_source.contains(token), "forbidden token: {token}");
        }
        assert!(!prod_source.contains(concat!("rgb", "(0x")));
        assert!(!prod_source.contains(concat!("rgba", "(0x")));
        assert!(!prod_source.contains(concat!("local", "-ok")));
    }

    #[test]
    fn build_pairing_confirm_body_rejects_empty_code_without_bypass() {
        assert!(build_pairing_confirm_body("pair-1", "").is_err());
        assert!(build_pairing_confirm_body("pair-1", "   ").is_err());
        assert!(build_pairing_confirm_body("", "ABCD2345").is_err());
        let ok = build_pairing_confirm_body(" pair-1 ", " ABCD2345 ").unwrap();
        assert_eq!(ok.id, "pair-1");
        assert_eq!(ok.pairing_id, "pair-1");
        assert_eq!(ok.confirmation_code, "ABCD2345");
        assert!(ok.confirmed_human);
    }
}
