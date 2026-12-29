#[path = "webhook_ingress_card.rs"]
mod webhook_ingress_card;

use crate::theme::{border, component_size, dim, opacity};
use crate::ui_components::{
    render_wrap_row_between, render_wrap_row_between_fit, render_wrap_row_tight,
};
use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use desk_protocol::{
    BiometricChallengeResponse, Capabilities, CapabilityId, CapabilityState, ChannelActionTicket,
    ChannelIngressResponse, ChannelPairingRecord, ConfirmChannelPairingBody,
    ConnectionsCapabilitiesResponse, ConnectorGateState, ConnectorTransportMode,
    CreateChannelTicketRequest, DeskClient, DeskConfig, ExternalConnectorKind,
    ExternalConnectorState, ExternalConnectorStatus, InboundEmailPreviewRequest,
    InboundEmailPreviewResponse, InboundTestRequest, InboundTestResponse, OutboundSendPreviewInput,
    OutboundSendRequestBody, OutboundSendRequestResponse, RequestChannelPairingBody,
    UnifiedConnectorsResponse, personal_error_label_ko, personal_error_reason,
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
const CHANNELS_CACHE_TTL: Duration = Duration::from_secs(30);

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
    SendReqConnectorId,
    SendReqBotId,
    SendReqRunId,
    SendReqTargets,
    SendReqSubject,
    SendReqBody,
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

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum TicketsLoadState {
    #[default]
    Loaded,
    Unavailable(String),
    Failed(String),
}

#[derive(Debug, Clone, PartialEq)]
struct ChannelsReloadPayload {
    pairings: desk_protocol::ChannelPairingsResponse,
    tickets: Vec<ChannelActionTicket>,
    tickets_state: TicketsLoadState,
    ingress: Option<ChannelIngressResponse>,
    status: Option<ChannelIngressResponse>,
}

struct ChannelsSnapshotInput<'a> {
    pairings: &'a [ChannelPairingRecord],
    pending: &'a [ChannelPairingRecord],
    tickets: Vec<ChannelActionTicket>,
    tickets_state: TicketsLoadState,
    ingress: Option<ChannelIngressResponse>,
}

struct ChannelsSnapshotTarget<'a> {
    pairings: &'a mut Vec<ChannelPairingRecord>,
    pending_pairings: &'a mut Vec<ChannelPairingRecord>,
    tickets: &'a mut Vec<ChannelActionTicket>,
    tickets_state: &'a mut TicketsLoadState,
    selected_ticket_id: &'a mut Option<String>,
    ingress: &'a mut Option<ChannelIngressResponse>,
}

fn apply_snapshot_fields(target: ChannelsSnapshotTarget<'_>, input: ChannelsSnapshotInput<'_>) {
    let partitioned = partition_pairings(input.pairings, input.pending);
    *target.pairings = partitioned.paired;
    *target.pending_pairings = partitioned.pending;
    *target.tickets = input.tickets;
    *target.tickets_state = input.tickets_state;
    *target.selected_ticket_id = target.tickets.first().map(|t| t.action_id.clone());
    *target.ingress = input.ingress;
}

fn apply_post_snapshot_fields(
    pairings: &[ChannelPairingRecord],
    tickets_state_out: &mut TicketsLoadState,
    status_summary_out: &mut Option<ChannelIngressResponse>,
    ticket_record_id: &mut ComposerBuffer,
    error_message: &mut Option<String>,
    tickets_state: TicketsLoadState,
    status: Option<ChannelIngressResponse>,
) {
    *tickets_state_out = tickets_state;
    if let TicketsLoadState::Failed(ref err) = *tickets_state_out {
        *error_message = Some(err.clone());
    }
    if ticket_record_id.text().trim().is_empty()
        && let Some(first_active) = pairings.iter().find(|p| !p.is_revoked())
    {
        ticket_record_id.replace_text_in_range(None, first_active.effective_id());
    }
    *status_summary_out = status;
}

pub fn is_switchable_telegram_connector(connector: &ExternalConnectorStatus) -> bool {
    connector.kind == ExternalConnectorKind::Telegram
        && connector.transport_mode == ConnectorTransportMode::Polling
        && connector.auto_receive.is_some()
}

pub fn telegram_receive_badge(
    connector: &ExternalConnectorStatus,
    gate_blocked: bool,
) -> Option<(&'static str, &'static str, StatusTone)> {
    let auto_receive = connector.auto_receive?;
    if !auto_receive {
        return Some(("○", "보내기만", StatusTone::Idle));
    }
    if gate_blocked || connector.state == ExternalConnectorState::Error {
        return Some(("⏸", "지금은 받지 않아요", StatusTone::Idle));
    }
    match connector.polling_active {
        Some(true) => Some(("✓", "받는 중", StatusTone::Done)),
        Some(false) => Some(("⏸", "지금은 받지 않아요", StatusTone::Idle)),
        None => None,
    }
}

pub fn is_linkable_personal_connector(connector: &ExternalConnectorStatus) -> bool {
    matches!(
        connector.kind,
        ExternalConnectorKind::Slack | ExternalConnectorKind::ImapSmtp
    ) && connector.state == ExternalConnectorState::Connected
}

pub fn format_personal_link_error_ko(err: &desk_protocol::DeskError) -> String {
    let reason = personal_error_reason(err);
    format!("{} ({reason})", personal_error_label_ko(&reason))
}

pub fn allows_multiple_recipients(kind: ExternalConnectorKind) -> bool {
    kind == ExternalConnectorKind::Gmail
}

pub fn is_send_request_connector(connector: &ExternalConnectorStatus) -> bool {
    crate::connections_hub::connector_supports_outbound_send(connector)
}

pub fn is_send_request_connector_with_capabilities(
    connector: &ExternalConnectorStatus,
    caps: Option<&ConnectionsCapabilitiesResponse>,
) -> bool {
    crate::connections_hub::connector_supports_outbound_send_with_capabilities(connector, caps)
}

fn is_current_generation_and_config(
    current_gen: u64,
    expected_gen: u64,
    current_config: Option<&DeskConfig>,
    expected_config: &DeskConfig,
) -> bool {
    current_gen == expected_gen && current_config == Some(expected_config)
}

fn effective_gate_blocked(gate: &ConnectorGateState, runtime_blocked: bool) -> bool {
    gate.blocked
        || gate.estop
        || (!gate.host_mode.is_empty() && gate.host_mode != "normal")
        || runtime_blocked
}

fn clear_outbound_send_buffers(
    bot_id: &mut ComposerBuffer,
    run_id: &mut ComposerBuffer,
    targets: &mut ComposerBuffer,
    subject: &mut ComposerBuffer,
    body: &mut ComposerBuffer,
) {
    bot_id.clear();
    run_id.clear();
    targets.clear();
    subject.clear();
    body.clear();
}

pub struct OutboundSendFormInput<'a> {
    pub connector: &'a ExternalConnectorStatus,
    pub bot_id: &'a str,
    pub run_id: &'a str,
    pub targets_csv: &'a str,
    pub subject: &'a str,
    pub body_preview: &'a str,
}

pub fn build_outbound_send_request(
    input: OutboundSendFormInput<'_>,
) -> Result<OutboundSendRequestBody, String> {
    if !is_send_request_connector(input.connector) {
        let message = match input.connector.kind {
            ExternalConnectorKind::ImapSmtp => {
                "IMAP 연결은 읽기 전용이라 외부 발송을 지원하지 않습니다."
            }
            ExternalConnectorKind::Gmail => {
                "이 Gmail 연결에는 발송 권한이 없어 외부 발송을 지원하지 않습니다."
            }
            ExternalConnectorKind::Threads => {
                "이 Threads 연결에는 게시 권한이 없어 외부 발송을 지원하지 않습니다."
            }
            _ => "이 연결은 외부 발송을 지원하지 않습니다.",
        };
        return Err(message.to_string());
    }
    let bot_id = input.bot_id.trim();
    let run_id = input.run_id.trim();
    let body_preview = input.body_preview.trim();
    let recipients_or_target: Vec<String> = input
        .targets_csv
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    if bot_id.is_empty() || run_id.is_empty() || recipients_or_target.is_empty() {
        return Err("봇 ID, 실행 ID, 수신 대상 1개 이상이 필요합니다.".to_string());
    }
    if !allows_multiple_recipients(input.connector.kind) && recipients_or_target.len() > 1 {
        return Err(format!(
            "{} 채널은 수신 대상을 1개만 입력할 수 있습니다.",
            input.connector.kind.label()
        ));
    }
    if body_preview.is_empty() {
        return Err("발송 미리보기 본문을 입력해 주세요.".to_string());
    }
    let account_label = input
        .connector
        .account_label
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&input.connector.label)
        .to_string();
    let subject = Some(input.subject.trim())
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    Ok(OutboundSendRequestBody {
        bot_id: bot_id.to_string(),
        run_id: run_id.to_string(),
        action_id: None,
        action_class: None,
        ttl_ms: None,
        preview: OutboundSendPreviewInput {
            connector_id: input.connector.id.clone(),
            kind: input.connector.kind,
            account_label,
            recipients_or_target,
            subject,
            body_preview: body_preview.to_string(),
            attachment_count: 0,
            attachment_sha256s: Vec::new(),
            thread_id: None,
        },
    })
}

fn tickets_queue_heading(tickets_len: usize, tickets_state: &TicketsLoadState) -> String {
    match tickets_state {
        TicketsLoadState::Loaded => format!("ActionTicket 대기열 ({tickets_len})"),
        TicketsLoadState::Unavailable(_) => "ActionTicket 대기열 (사용 불가)".to_string(),
        TicketsLoadState::Failed(_) => "ActionTicket 대기열 (불러오기 실패)".to_string(),
    }
}

struct TicketsNoticeSpec<'a> {
    title: &'a str,
    pill_icon: &'static str,
    pill_label: &'a str,
    tone: StatusTone,
    detail: &'a str,
    is_error: bool,
}

fn render_tickets_notice_well(
    palette: &'static ThemePalette,
    spec: TicketsNoticeSpec<'_>,
) -> gpui::Div {
    let (danger_fg, _, danger_border) = danger_pill_colors(palette);
    let mut box_el = well_surface(palette)
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .p(px(space::S3U))
        .flex()
        .flex_col()
        .gap(px(space::S1_5U));
    if spec.is_error {
        box_el = box_el.border_color(danger_border);
    }
    box_el
        .child(
            render_wrap_row_between_fit()
                .child(
                    div()
                        .text_size(px(type_scale::legacy::T12))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if spec.is_error {
                            danger_fg
                        } else {
                            rgb(palette.fg)
                        })
                        .child(spec.title.to_string()),
                )
                .child(status_pill(
                    palette,
                    spec.pill_icon,
                    spec.pill_label.to_string(),
                    spec.tone,
                )),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .font_family(MONO_FONT_FAMILY)
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg3))
                .child(spec.detail.to_string()),
        )
}

fn is_tickets_unavailable_error(err: &desk_protocol::DeskError) -> bool {
    match err {
        desk_protocol::DeskError::HttpStatus { status: 501, .. } => true,
        desk_protocol::DeskError::HttpStatus {
            status: 503,
            message,
        } => serde_json::from_str::<serde_json::Value>(message)
            .ok()
            .and_then(|parsed| {
                parsed
                    .get("error")
                    .and_then(|e| e.get("code"))
                    .and_then(|c| c.as_str())
                    .map(|code| code == "capability_unavailable")
            })
            .unwrap_or(false),
        _ => false,
    }
}

fn format_tickets_unavailable_reason(err: &desk_protocol::DeskError) -> String {
    match err {
        desk_protocol::DeskError::HttpStatus { status, message } => {
            if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(message)
                && let Some(msg) = parsed
                    .get("error")
                    .and_then(|e| e.get("message"))
                    .and_then(|m| m.as_str())
                    .filter(|s| !s.trim().is_empty())
            {
                return format!("HTTP {status}: {msg}");
            }
            format!("HTTP {status}")
        }
        _ => err.to_string(),
    }
}

async fn fetch_channels_reload_payload(
    client: &DeskClient,
) -> Result<ChannelsReloadPayload, String> {
    let (pairings_res, tickets_res, ingress_res, status_res) = tokio::join!(
        client.get_channel_pairings(),
        client.list_channel_tickets(),
        client.get_channel_ingress(),
        client.get_channel_status(),
    );
    let pairings = pairings_res.map_err(|e| e.to_string())?;
    let (tickets, tickets_state) = match tickets_res {
        Ok(resp) => (resp.tickets, TicketsLoadState::Loaded),
        Err(err) if is_tickets_unavailable_error(&err) => (
            Vec::new(),
            TicketsLoadState::Unavailable(format_tickets_unavailable_reason(&err)),
        ),
        Err(err) => (Vec::new(), TicketsLoadState::Failed(err.to_string())),
    };
    let ingress = ingress_res.ok();
    let status = status_res.ok();
    Ok(ChannelsReloadPayload {
        pairings,
        tickets,
        tickets_state,
        ingress,
        status,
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
    tickets_state: TicketsLoadState,
    selected_ticket_id: Option<String>,
    ingress: Option<ChannelIngressResponse>,
    status_summary: Option<ChannelIngressResponse>,
    issued_pairing_token: Option<(String, String)>,
    biometric_challenge: Option<BiometricChallengeResponse>,
    email_preview_result: Option<InboundEmailPreviewResponse>,
    inbound_test_result: Option<InboundTestResponse>,
    pub loading: bool,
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
    connection_generation: u64,
    loaded_config: Option<DeskConfig>,
    last_loaded_at: Option<Instant>,
    capabilities: Option<Capabilities>,
    find_connectors: Option<webhook_ingress_card::FindConnectors>,
    connectors: Vec<ExternalConnectorStatus>,
    connector_gate: ConnectorGateState,
    runtime_gate_blocked: bool,
    telegram_toggle_busy_id: Option<String>,
    telegram_toggle_errors: HashMap<String, String>,
    personal_link_busy_id: Option<String>,
    personal_link_messages: HashMap<String, (bool, String)>,
    send_req_connector_id: ComposerBuffer,
    send_req_bot_id: ComposerBuffer,
    send_req_run_id: ComposerBuffer,
    send_req_targets: ComposerBuffer,
    send_req_subject: ComposerBuffer,
    send_req_body: ComposerBuffer,
    send_req_result: Option<OutboundSendRequestResponse>,
    send_req_error: Option<String>,
    connections_capabilities: Option<ConnectionsCapabilitiesResponse>,
    on_connectors_changed: Option<std::rc::Rc<dyn Fn(UnifiedConnectorsResponse, &mut App)>>,
    on_personal_linked: Option<std::rc::Rc<dyn Fn(&mut App)>>,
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
            tickets_state: TicketsLoadState::Loaded,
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
            connection_generation: 0,
            loaded_config: None,
            last_loaded_at: None,
            capabilities: None,
            find_connectors: None,
            connectors: Vec::new(),
            connector_gate: ConnectorGateState::default(),
            runtime_gate_blocked: false,
            telegram_toggle_busy_id: None,
            telegram_toggle_errors: HashMap::new(),
            personal_link_busy_id: None,
            personal_link_messages: HashMap::new(),
            send_req_connector_id: ComposerBuffer::new(),
            send_req_bot_id: ComposerBuffer::new(),
            send_req_run_id: ComposerBuffer::new(),
            send_req_targets: ComposerBuffer::new(),
            send_req_subject: ComposerBuffer::new(),
            send_req_body: ComposerBuffer::new(),
            send_req_result: None,
            send_req_error: None,
            connections_capabilities: None,
            on_connectors_changed: None,
            on_personal_linked: None,
        }
    }

    fn apply_connectors_gate_update(
        &mut self,
        connectors: Vec<ExternalConnectorStatus>,
        mut gate: ConnectorGateState,
    ) {
        gate.blocked = effective_gate_blocked(&gate, self.runtime_gate_blocked);
        self.connectors = connectors;
        self.connector_gate = gate;
        if self.send_req_connector_id.text().trim().is_empty()
            && let Some(first) = self.connectors.iter().find(|c| {
                is_send_request_connector_with_capabilities(
                    c,
                    self.connections_capabilities.as_ref(),
                )
            })
        {
            self.send_req_connector_id
                .replace_text_in_range(None, &first.id);
        }
    }

    pub fn set_connectors_snapshot(
        &mut self,
        connectors: Vec<ExternalConnectorStatus>,
        gate: ConnectorGateState,
        runtime_gate_blocked: bool,
        cx: &mut Context<Self>,
    ) {
        self.runtime_gate_blocked = runtime_gate_blocked;
        self.apply_connectors_gate_update(connectors, gate);
        cx.notify();
    }

    pub fn set_on_connectors_changed(
        &mut self,
        callback: std::rc::Rc<dyn Fn(UnifiedConnectorsResponse, &mut App)>,
    ) {
        self.on_connectors_changed = Some(callback);
    }

    pub fn set_on_personal_linked(&mut self, callback: std::rc::Rc<dyn Fn(&mut App)>) {
        self.on_personal_linked = Some(callback);
    }

    pub fn telegram_toggle_error(&self, connector_id: &str) -> Option<&str> {
        self.telegram_toggle_errors
            .get(connector_id)
            .map(String::as_str)
    }

    pub fn telegram_toggle_busy(&self) -> bool {
        self.telegram_toggle_busy_id.is_some()
    }

    pub fn personal_link_message(&self, connector_id: &str) -> Option<(bool, &str)> {
        self.personal_link_messages
            .get(connector_id)
            .map(|(ok, msg)| (*ok, msg.as_str()))
    }

    pub fn personal_link_busy(&self, connector_id: &str) -> bool {
        self.personal_link_busy_id.as_deref() == Some(connector_id)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn emit_connectors_changed_for_test(
        &mut self,
        resp: UnifiedConnectorsResponse,
        cx: &mut Context<Self>,
    ) {
        let emitted = resp.clone();
        self.apply_connectors_gate_update(resp.connectors, resp.gate);
        if let Some(cb) = self.on_connectors_changed.clone() {
            cb(emitted, cx);
        }
        cx.notify();
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn connection_generation_for_test(&self) -> u64 {
        self.connection_generation
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn reset_for_config_for_test(&mut self, next: Option<&DeskConfig>) {
        self.reset_for_config(next);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_telegram_toggle_busy_for_test(&mut self, id: Option<String>) {
        self.telegram_toggle_busy_id = id;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn connector_gate_blocked_for_test(&self) -> bool {
        self.connector_gate.blocked
    }

    pub fn any_personal_link_busy(&self) -> bool {
        self.personal_link_busy_id.is_some()
    }

    fn clear_outbound_send_form(&mut self) {
        clear_outbound_send_buffers(
            &mut self.send_req_bot_id,
            &mut self.send_req_run_id,
            &mut self.send_req_targets,
            &mut self.send_req_subject,
            &mut self.send_req_body,
        );
    }

    pub fn refresh_connectors_snapshot(&mut self, cx: &mut Context<Self>) {
        let Ok(client) = self.current_client() else {
            return;
        };
        let req_gen = self.request_generation;
        let req_config = client.config().clone();
        self.spawn_backend_task(
            cx,
            async move {
                client
                    .list_unified_connectors()
                    .await
                    .map_err(|e| e.to_string())
            },
            move |view, result, cx| {
                let cur_config = view.current_client().ok().map(|cur| cur.config().clone());
                if !is_current_generation_and_config(
                    view.request_generation,
                    req_gen,
                    cur_config.as_ref(),
                    &req_config,
                ) {
                    if view.loaded_config.as_ref() != cur_config.as_ref() {
                        view.reset_for_config(cur_config.as_ref());
                        cx.notify();
                    }
                    return;
                }
                if let Ok(resp) = result {
                    let emitted = resp.clone();
                    view.apply_connectors_gate_update(resp.connectors, resp.gate);
                    if let Some(cb) = view.on_connectors_changed.clone() {
                        cb(emitted, cx);
                    }
                    cx.notify();
                }
            },
        );
    }

    pub fn toggle_telegram_auto_receive(
        &mut self,
        connector_id: String,
        next_auto_receive: bool,
        cx: &mut Context<Self>,
    ) {
        if self.telegram_toggle_busy_id.is_some() || self.connector_gate.blocked {
            return;
        }
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.telegram_toggle_errors.insert(connector_id, err);
                cx.notify();
                return;
            }
        };
        let conn_gen = self.connection_generation;
        let req_config = client.config().clone();
        self.telegram_toggle_busy_id = Some(connector_id.clone());
        self.telegram_toggle_errors.remove(&connector_id);
        cx.notify();

        let cid = connector_id.clone();
        self.spawn_backend_task(
            cx,
            async move {
                client
                    .set_telegram_auto_receive(&cid, next_auto_receive)
                    .await
                    .map_err(|e| e.to_string())?;
                client
                    .list_unified_connectors()
                    .await
                    .map_err(|e| e.to_string())
            },
            move |view, result, cx| {
                let cur_config = view.current_client().ok().map(|cur| cur.config().clone());
                if !is_current_generation_and_config(
                    view.connection_generation,
                    conn_gen,
                    cur_config.as_ref(),
                    &req_config,
                ) {
                    if view.loaded_config.as_ref() != cur_config.as_ref() {
                        view.reset_for_config(cur_config.as_ref());
                        cx.notify();
                    }
                    return;
                }
                view.telegram_toggle_busy_id = None;
                match result {
                    Ok(resp) => {
                        let emitted = resp.clone();
                        view.apply_connectors_gate_update(resp.connectors, resp.gate);
                        view.status_banner = Some(if next_auto_receive {
                            "Telegram 자동 수신을 켰습니다. 이전 밀린 메시지는 건너뜁니다."
                                .to_string()
                        } else {
                            "Telegram 자동 수신을 껐습니다. 보내기만 동작합니다.".to_string()
                        });
                        if let Some(cb) = view.on_connectors_changed.clone() {
                            cb(emitted, cx);
                        }
                    }
                    Err(err) => {
                        view.telegram_toggle_errors.insert(connector_id, err);
                    }
                }
                cx.notify();
            },
        );
    }

    pub fn link_personal_connector(
        &mut self,
        connector_id: String,
        kind: ExternalConnectorKind,
        cx: &mut Context<Self>,
    ) {
        if self.personal_link_busy_id.is_some() || self.connector_gate.blocked {
            return;
        }
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.personal_link_messages
                    .insert(connector_id, (false, err));
                cx.notify();
                return;
            }
        };
        let conn_gen = self.connection_generation;
        let req_config = client.config().clone();
        self.personal_link_busy_id = Some(connector_id.clone());
        self.personal_link_messages.remove(&connector_id);
        cx.notify();

        let cid = connector_id.clone();
        self.spawn_backend_task(
            cx,
            async move {
                let res = match kind {
                    ExternalConnectorKind::Slack => client.link_personal_slack(&cid).await,
                    ExternalConnectorKind::ImapSmtp => client.link_personal_imap(&cid).await,
                    _ => return Err("지원되지 않는 개인 연결 종류입니다.".to_string()),
                };
                res.map_err(|err| format_personal_link_error_ko(&err))
            },
            move |view, result, cx| {
                let cur_config = view.current_client().ok().map(|cur| cur.config().clone());
                if !is_current_generation_and_config(
                    view.connection_generation,
                    conn_gen,
                    cur_config.as_ref(),
                    &req_config,
                ) {
                    if view.loaded_config.as_ref() != cur_config.as_ref() {
                        view.reset_for_config(cur_config.as_ref());
                        cx.notify();
                    }
                    return;
                }
                view.personal_link_busy_id = None;
                match result {
                    Ok(linked) => {
                        let msg = format!("개인 계정 연결됨 ({})", linked.connection_id);
                        view.personal_link_messages
                            .insert(connector_id, (true, msg.clone()));
                        view.status_banner = Some(msg);
                        if let Some(cb) = view.on_personal_linked.clone() {
                            cb(cx);
                        }
                    }
                    Err(err) => {
                        view.personal_link_messages
                            .insert(connector_id, (false, err.clone()));
                        view.error_message = Some(err);
                    }
                }
                cx.notify();
            },
        );
    }

    fn submit_outbound_send_request(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.connector_gate.blocked {
            return;
        }
        let cid = self.send_req_connector_id.text().trim().to_string();
        let Some(connector) = self.connectors.iter().find(|c| c.id == cid).cloned() else {
            self.send_req_error = Some(
                "유효한 커넥터 ID를 선택하거나 입력해 주세요. (먼저 커넥터 목록을 새로고침하세요)"
                    .to_string(),
            );
            cx.notify();
            return;
        };
        if !is_send_request_connector_with_capabilities(
            &connector,
            self.connections_capabilities.as_ref(),
        ) {
            self.send_req_error =
                Some("이 연결은 현재 서버 정책상 외부 발송을 지원하지 않습니다.".to_string());
            cx.notify();
            return;
        }
        let req = match build_outbound_send_request(OutboundSendFormInput {
            connector: &connector,
            bot_id: self.send_req_bot_id.text(),
            run_id: self.send_req_run_id.text(),
            targets_csv: self.send_req_targets.text(),
            subject: self.send_req_subject.text(),
            body_preview: self.send_req_body.text(),
        }) {
            Ok(req) => req,
            Err(err) => {
                self.send_req_error = Some(err);
                cx.notify();
                return;
            }
        };
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.send_req_error = Some(err);
                cx.notify();
                return;
            }
        };
        let conn_gen = self.connection_generation;
        let req_config = client.config().clone();
        self.busy = true;
        self.send_req_error = None;
        cx.notify();

        self.spawn_backend_task(
            cx,
            async move {
                client
                    .request_connector_send(&cid, &req)
                    .await
                    .map_err(|e| e.to_string())
            },
            move |view, result, cx| {
                let cur_config = view.current_client().ok().map(|cur| cur.config().clone());
                if !is_current_generation_and_config(
                    view.connection_generation,
                    conn_gen,
                    cur_config.as_ref(),
                    &req_config,
                ) {
                    if view.loaded_config.as_ref() != cur_config.as_ref() {
                        view.reset_for_config(cur_config.as_ref());
                        cx.notify();
                    }
                    return;
                }
                view.busy = false;
                match result {
                    Ok(resp) => {
                        view.status_banner = Some(format!(
                            "발송 승인 요청이 생성되었습니다 ({}). 소유자 승인 전까지 발송되지 않습니다.",
                            resp.approval_id
                        ));
                        view.send_req_result = Some(resp);
                        view.send_req_error = None;
                        view.clear_outbound_send_form();
                    }
                    Err(err) => {
                        view.send_req_error = Some(err);
                    }
                }
                cx.notify();
            },
        );
    }

    pub fn set_capabilities(&mut self, capabilities: Option<Capabilities>, cx: &mut Context<Self>) {
        if self.capabilities != capabilities {
            self.capabilities = capabilities;
            cx.notify();
        }
    }

    pub fn set_connections_capabilities(
        &mut self,
        capabilities: Option<ConnectionsCapabilitiesResponse>,
        cx: &mut Context<Self>,
    ) {
        if self.connections_capabilities != capabilities {
            self.connections_capabilities = capabilities;
            cx.notify();
        }
    }

    fn is_capability_available(&self, id: CapabilityId) -> bool {
        let Some(caps) = self.capabilities.as_ref() else {
            return false;
        };
        if caps.schema != desk_protocol::CAPABILITIES_SCHEMA {
            return false;
        }
        matches!(caps.items.get(id.id()), Some(CapabilityState::Available))
    }

    pub fn set_backend_context(
        &mut self,
        client_slot: Arc<Mutex<Option<DeskClient>>>,
        runtime: Arc<Runtime>,
        cx: &mut Context<Self>,
    ) {
        self.client_slot = Some(client_slot);
        self.runtime = Some(runtime);
        let next_config = self
            .current_client()
            .ok()
            .map(|client| client.config().clone());
        self.reset_for_config(next_config.as_ref());
        self.reload_all(cx);
    }

    fn reset_for_config(&mut self, next: Option<&DeskConfig>) {
        if self.loaded_config.as_ref() == next {
            return;
        }
        self.request_generation = self.request_generation.wrapping_add(1);
        self.connection_generation = self.connection_generation.wrapping_add(1);
        self.pairings.clear();
        self.pending_pairings.clear();
        self.tickets.clear();
        self.tickets_state = TicketsLoadState::Loaded;
        self.selected_ticket_id = None;
        self.ingress = None;
        self.status_summary = None;
        self.issued_pairing_token = None;
        self.biometric_challenge = None;
        self.email_preview_result = None;
        self.inbound_test_result = None;
        self.connectors.clear();
        self.connections_capabilities = None;
        self.connector_gate = ConnectorGateState {
            blocked: self.runtime_gate_blocked,
            ..ConnectorGateState::default()
        };
        self.telegram_toggle_busy_id = None;
        self.telegram_toggle_errors.clear();
        self.personal_link_busy_id = None;
        self.personal_link_messages.clear();
        self.send_req_connector_id.clear();
        self.clear_outbound_send_form();
        self.send_req_result = None;
        self.send_req_error = None;
        self.busy = false;
        self.loading = false;
        self.last_loaded_at = None;
        self.loaded_config = next.cloned();
    }

    pub fn reload_if_stale(&mut self, cx: &mut Context<Self>) {
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.reset_for_config(None);
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        let config_changed = self.loaded_config.as_ref() != Some(client.config());
        if config_changed {
            self.reset_for_config(Some(client.config()));
        }
        let is_fresh = !config_changed
            && self.error_message.is_none()
            && self
                .last_loaded_at
                .is_some_and(|at| at.elapsed() < CHANNELS_CACHE_TTL);
        if is_fresh || (self.loading && !config_changed) {
            return;
        }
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
        apply_snapshot_fields(
            ChannelsSnapshotTarget {
                pairings: &mut self.pairings,
                pending_pairings: &mut self.pending_pairings,
                tickets: &mut self.tickets,
                tickets_state: &mut self.tickets_state,
                selected_ticket_id: &mut self.selected_ticket_id,
                ingress: &mut self.ingress,
            },
            ChannelsSnapshotInput {
                pairings: &pairings,
                pending: &pending,
                tickets,
                tickets_state: TicketsLoadState::Loaded,
                ingress,
            },
        );
        cx.notify();
    }

    pub fn set_tickets_load_state(&mut self, state: TicketsLoadState, cx: &mut Context<Self>) {
        self.tickets_state = state;
        cx.notify();
    }

    pub fn pairings(&self) -> &[ChannelPairingRecord] {
        &self.pairings
    }

    pub fn pending_pairings(&self) -> &[ChannelPairingRecord] {
        &self.pending_pairings
    }

    pub fn tickets(&self) -> &[ChannelActionTicket] {
        &self.tickets
    }

    pub fn tickets_load_state(&self) -> &TicketsLoadState {
        &self.tickets_state
    }

    pub fn error_message(&self) -> Option<&str> {
        self.error_message.as_deref()
    }

    pub fn ticket_record_id_text(&self) -> &str {
        self.ticket_record_id.text()
    }

    fn current_client(&self) -> Result<DeskClient, String> {
        crate::backend::lock_client_slot(self.client_slot.as_ref())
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
                self.reset_for_config(None);
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        let req_config = client.config().clone();
        self.reset_for_config(Some(&req_config));
        self.loading = true;
        self.error_message = None;
        self.request_generation = self.request_generation.wrapping_add(1);
        let req_gen = self.request_generation;
        cx.notify();

        self.refresh_connectors_snapshot(cx);

        self.spawn_backend_task(
            cx,
            async move { fetch_channels_reload_payload(&client).await },
            move |view, result, cx| {
                if view.request_generation != req_gen {
                    return;
                }
                if !view
                    .current_client()
                    .ok()
                    .is_some_and(|cur| cur.config() == &req_config)
                {
                    let next_config = view.current_client().ok().map(|cur| cur.config().clone());
                    view.reset_for_config(next_config.as_ref());
                    cx.notify();
                    return;
                }
                view.loading = false;
                match result {
                    Ok(payload) => {
                        let tickets_failed =
                            matches!(payload.tickets_state, TicketsLoadState::Failed(_));
                        view.set_snapshot_data(
                            payload.pairings.pairings,
                            payload.pairings.pending,
                            payload.tickets,
                            payload.ingress,
                            cx,
                        );
                        view.set_tickets_load_state(payload.tickets_state.clone(), cx);
                        apply_post_snapshot_fields(
                            &view.pairings,
                            &mut view.tickets_state,
                            &mut view.status_summary,
                            &mut view.ticket_record_id,
                            &mut view.error_message,
                            payload.tickets_state,
                            payload.status,
                        );
                        view.loaded_config = Some(req_config);
                        view.last_loaded_at = if tickets_failed {
                            None
                        } else {
                            Some(Instant::now())
                        };
                    }
                    Err(err) => {
                        view.last_loaded_at = None;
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
            ChannelsFieldKey::SendReqConnectorId => Some(&self.send_req_connector_id),
            ChannelsFieldKey::SendReqBotId => Some(&self.send_req_bot_id),
            ChannelsFieldKey::SendReqRunId => Some(&self.send_req_run_id),
            ChannelsFieldKey::SendReqTargets => Some(&self.send_req_targets),
            ChannelsFieldKey::SendReqSubject => Some(&self.send_req_subject),
            ChannelsFieldKey::SendReqBody => Some(&self.send_req_body),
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
            ChannelsFieldKey::SendReqConnectorId => Some(&mut self.send_req_connector_id),
            ChannelsFieldKey::SendReqBotId => Some(&mut self.send_req_bot_id),
            ChannelsFieldKey::SendReqRunId => Some(&mut self.send_req_run_id),
            ChannelsFieldKey::SendReqTargets => Some(&mut self.send_req_targets),
            ChannelsFieldKey::SendReqSubject => Some(&mut self.send_req_subject),
            ChannelsFieldKey::SendReqBody => Some(&mut self.send_req_body),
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
            record_id: self.ticket_record_id_text(),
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
            ChannelsFieldKey::SendReqConnectorId => &self.send_req_connector_id,
            ChannelsFieldKey::SendReqBotId => &self.send_req_bot_id,
            ChannelsFieldKey::SendReqRunId => &self.send_req_run_id,
            ChannelsFieldKey::SendReqTargets => &self.send_req_targets,
            ChannelsFieldKey::SendReqSubject => &self.send_req_subject,
            ChannelsFieldKey::SendReqBody => &self.send_req_body,
        };
        let empty_buf = ComposerBuffer::new();
        let buf_ref = match &key {
            ChannelsFieldKey::ConfirmCode(pid) => self.confirm_codes.get(pid).unwrap_or(&empty_buf),
            _ => buf,
        };
        let click_key = key.clone();
        div()
            .flex_1()
            .min_w(px(dim::legacy::D180))
            .flex()
            .flex_col()
            .gap(px(space::S1U))
            .child(
                div()
                    .text_size(px(type_scale::XS2))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(palette.fg3))
                    .child(label),
            )
            .child(
                div()
                    .id(id)
                    .w_full()
                    .min_w_0()
                    .h(px(component_size::CONTROL_MD))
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
                    .p(px(space::S3_5U))
                    .border_color(palette.tint_border(palette.done))
                    .flex()
                    .flex_col()
                    .gap(px(space::S1_5U))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(space::S2U))
                            .child(
                                div()
                                    .text_size(px(type_scale::UI))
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
                            .px(px(space::S2_5U))
                            .py(px(space::S1_5U))
                            .rounded(px(radius::SM))
                            .bg(rgb(palette.s1))
                            .font_family(MONO_FONT_FAMILY)
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg))
                            .child(token.clone()),
                    ),
            );
        }

        let mut scope_chips = render_wrap_row_tight().child(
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
                    .px(px(space::legacy::PX9))
                    .py(px(space::S1U))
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
                    .text_size(px(type_scale::XS2))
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
            .p(px(space::S4U))
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2_5U))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(space::S2U))
                            .child(icon_svg(IconName::Plus, 14.0, Hsla::from(rgb(palette.fg3))))
                            .child(
                                div()
                                    .text_size(px(type_scale::legacy::T13_5))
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
                    .gap(px(space::S2_5U))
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

        if !self.pending_pairings().is_empty() {
            let mut pending_card = card_surface(palette)
                .w_full()
                .p(px(space::S4U))
                .border_color(palette.needs_rim_border())
                .flex()
                .flex_col()
                .gap(px(space::S2_5U))
                .child(
                    div()
                        .text_size(px(type_scale::legacy::T13_5))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(palette.fg))
                        .child(format!(
                            "로컬 확인 대기 ({})",
                            self.pending_pairings().len()
                        )),
                );
            for (ix, item) in self.pending_pairings().iter().enumerate() {
                let pid = item.effective_id().to_string();
                let pid_confirm = pid.clone();
                let scopes = item.effective_scopes().join(", ");
                pending_card = pending_card.child(
                    well_surface(palette)
                        .w_full()
                        .p(px(space::S3U))
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S2_5U))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(dim::legacy::D200))
                                .flex()
                                .flex_col()
                                .gap(px(space::legacy::PX3))
                                .child(
                                    div()
                                        .text_size(px(type_scale::UI))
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
                                        .text_size(px(type_scale::XS2))
                                        .text_color(rgb(palette.fg3))
                                        .child(format!("스코프: {scopes} · ID: {pid}")),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(space::S2U))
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
                                        .px(px(space::legacy::PX11))
                                        .py(px(space::legacy::PX7))
                                        .rounded(px(radius::MD))
                                        .bg(action_bg)
                                        .text_size(px(type_scale::legacy::T11_5))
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
            .p(px(space::S4U))
            .flex()
            .flex_col()
            .gap(px(space::S2_5U))
            .child(
                div()
                    .text_size(px(type_scale::legacy::T13_5))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(palette.fg))
                    .child(format!("페어링된 채널 ({})", self.pairings().len())),
            );
        if self.pairings().is_empty() {
            paired_card = paired_card.child(
                well_surface(palette)
                    .w_full()
                    .p(px(space::S3U))
                    .text_size(px(type_scale::legacy::T12))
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
                        .p(px(space::S3U))
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S2_5U))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(dim::legacy::D200))
                                .flex()
                                .flex_col()
                                .gap(px(space::S1U))
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(space::S1_5U))
                                        .child(
                                            div()
                                                .text_size(px(type_scale::UI))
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
                                        .text_size(px(type_scale::XS2))
                                        .text_color(rgb(palette.fg3))
                                        .child(format!("스코프: {scopes} · {project_note}")),
                                ),
                        )
                        .when(!revoked, |row| {
                            row.child(
                                div()
                                    .id(("pair-revoke-btn", ix))
                                    .px(px(space::S2_5U))
                                    .py(px(space::legacy::PX5_5))
                                    .rounded(px(radius::MD))
                                    .bg(danger_bg)
                                    .border_1()
                                    .border_color(danger_border)
                                    .text_size(px(type_scale::legacy::T11_5))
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

        let mut queue_header = render_wrap_row_between_fit().child(
            div()
                .text_size(px(type_scale::legacy::T13_5))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(palette.fg))
                .child(tickets_queue_heading(
                    self.tickets().len(),
                    self.tickets_load_state(),
                )),
        );
        if self.is_capability_available(CapabilityId::MobileBiometric) {
            queue_header = queue_header.child(render_small_pill(
                "ticket-biometric-btn",
                "생체 인증 챌린지 발급",
                !self.busy,
                palette,
                cx.listener(|this, _, _, cx| {
                    this.request_biometric_challenge(cx);
                }),
            ));
        }

        let mut queue_card = card_surface(palette)
            .w_full()
            .p(px(space::S4U))
            .flex()
            .flex_col()
            .gap(px(space::S2_5U))
            .child(queue_header);

        if let Some(challenge) = &self.biometric_challenge {
            queue_card = queue_card.child(
                well_surface(palette)
                    .w_full()
                    .px(px(space::S3U))
                    .py(px(space::S2U))
                    .border_color(palette.tint_border(palette.done))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .font_family(MONO_FONT_FAMILY)
                            .text_size(px(type_scale::XS2))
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

        if self.tickets().is_empty() {
            match self.tickets_load_state() {
                TicketsLoadState::Loaded => {
                    queue_card = queue_card.child(
                        well_surface(palette)
                            .w_full()
                            .p(px(space::S3U))
                            .text_size(px(type_scale::legacy::T12))
                            .text_color(rgb(palette.fg3))
                            .child("활성 ActionTicket이 없습니다. 아래에서 새 티켓을 발급하거나 봇 티켓을 전달하세요."),
                    );
                }
                TicketsLoadState::Unavailable(reason) => {
                    queue_card = queue_card.child(render_tickets_notice_well(
                        palette,
                        TicketsNoticeSpec {
                            title: "현재 서버에서 ActionTicket 기능을 사용할 수 없습니다.",
                            pill_icon: "⏸",
                            pill_label: "지원되지 않음",
                            tone: StatusTone::Idle,
                            detail: reason,
                            is_error: false,
                        },
                    ));
                }
                TicketsLoadState::Failed(err) => {
                    queue_card = queue_card.child(render_tickets_notice_well(
                        palette,
                        TicketsNoticeSpec {
                            title: "ActionTicket 목록을 불러오지 못했습니다.",
                            pill_icon: "!",
                            pill_label: "오류",
                            tone: StatusTone::Failed,
                            detail: err,
                            is_error: true,
                        },
                    ));
                }
            }
        } else {
            for (ix, ticket) in self.tickets.iter().enumerate() {
                let consumed = ticket.consumed_at.is_some();
                let is_selected = selected_ticket.is_some_and(|s| s.action_id == ticket.action_id);
                let tid = ticket.action_id.clone();
                queue_card = queue_card.child(
                    div()
                        .id(("ticket-row", ix))
                        .w_full()
                        .p(px(space::S2_5U))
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
                        .gap(px(space::S2U))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(dim::legacy::D180))
                                .flex()
                                .flex_col()
                                .gap(px(space::legacy::PX3))
                                .child(
                                    div()
                                        .font_family(MONO_FONT_FAMILY)
                                        .text_size(px(type_scale::legacy::T11_5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.fg))
                                        .child(ticket.action_id.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(type_scale::XS2))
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
                    .p(px(space::S3U))
                    .flex()
                    .flex_col()
                    .gap(px(space::S2U))
                    .child(
                        render_wrap_row_between_fit()
                            .child(
                                div()
                                    .text_size(px(type_scale::UI))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(format!("선택된 티켓 상세 · {}", ticket.action_id)),
                            )
                            .when(ticket.consumed_at.is_none(), |row| {
                                row.child(
                                    div()
                                        .id("ticket-revoke-selected")
                                        .px(px(space::S2_5U))
                                        .py(px(space::legacy::PX5))
                                        .rounded(px(radius::MD))
                                        .bg(danger_bg)
                                        .border_1()
                                        .border_color(danger_border)
                                        .text_size(px(type_scale::legacy::T11_5))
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
                            .text_size(px(type_scale::XS2))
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
            .p(px(space::S4U))
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .child(
                render_wrap_row_between_fit()
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T13_5))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(palette.fg))
                            .child("채널 ActionTicket 발급 및 전달"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(space::S1_5U))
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
                    .gap(px(space::S2_5U))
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
                render_wrap_row_between()
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg3))
                            .child("발급된 코드는 1회용이며 지정한 발신자만 쓸 수 있고 만료되면 자동 차단됩니다."),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(space::S2U))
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
            .child(self.render_outbound_send_request_card(palette, window, cx))
    }

    fn render_outbound_send_request_card(
        &self,
        palette: &'static ThemePalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let (action_bg, action_fg) =
            primary_action_style(palette, !self.busy && !self.connector_gate.blocked);
        let (danger_fg, _, danger_border) = danger_pill_colors(palette);

        let sendable_connectors: Vec<&ExternalConnectorStatus> = self
            .connectors
            .iter()
            .filter(|c| {
                is_send_request_connector_with_capabilities(
                    c,
                    self.connections_capabilities.as_ref(),
                )
            })
            .collect();
        let selected_allows_multi = self
            .connectors
            .iter()
            .find(|c| c.id == self.send_req_connector_id.text().trim())
            .is_some_and(|c| allows_multiple_recipients(c.kind));
        let targets_label = if selected_allows_multi {
            "수신 대상 (쉼표 구분)"
        } else {
            "수신 대상 (단일 채널/ID)"
        };

        let mut connector_chips = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S1_5U));
        for (ix, conn) in sendable_connectors.iter().enumerate() {
            let cid = conn.id.clone();
            let active = self.send_req_connector_id.text().trim() == conn.id;
            let label = format!("{} · {}", conn.kind.label(), conn.label);
            connector_chips = connector_chips.child(
                div()
                    .id(("send-req-conn-chip", ix))
                    .px(px(space::S2_5U))
                    .py(px(space::legacy::PX5))
                    .rounded(px(radius::MD))
                    .bg(if active {
                        rgb(palette.s3)
                    } else {
                        rgb(palette.s2)
                    })
                    .border_1()
                    .border_color(if active {
                        palette.active_border()
                    } else {
                        rgba(palette.line2)
                    })
                    .text_size(px(type_scale::XS2))
                    .font_weight(if active {
                        FontWeight::BOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(rgb(palette.fg2))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.send_req_connector_id.clear();
                        this.send_req_connector_id.replace_text_in_range(None, &cid);
                        cx.notify();
                    }))
                    .child(label),
            );
        }

        let mut card = card_surface(palette)
            .w_full()
            .p(px(space::S4U))
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .child(
                render_wrap_row_between_fit()
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T13_5))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(palette.fg))
                            .child("외부 발송 승인 요청 (send-request)"),
                    )
                    .child(status_pill(palette, "🔒", "소유자 승인 필수", StatusTone::Needs)),
            )
            .child(
                div()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg3))
                    .child("직접 발송하지 않고 승인 요청 카드만 생성합니다. 실제 전송은 소유자 승인 후에만 실행됩니다."),
            );

        if !sendable_connectors.is_empty() {
            card = card.child(connector_chips);
        }

        card = card
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .gap(px(space::S2_5U))
                    .child(self.render_input_field(
                        ChannelFieldSpec {
                            id: "send-req-connector-input".into(),
                            key: ChannelsFieldKey::SendReqConnectorId,
                            label: "커넥터 ID",
                            placeholder: "slack-primary",
                        },
                        palette,
                        window,
                        cx,
                    ))
                    .child(self.render_input_field(
                        ChannelFieldSpec {
                            id: "send-req-bot-input".into(),
                            key: ChannelsFieldKey::SendReqBotId,
                            label: "봇 ID",
                            placeholder: "bot-ops",
                        },
                        palette,
                        window,
                        cx,
                    ))
                    .child(self.render_input_field(
                        ChannelFieldSpec {
                            id: "send-req-run-input".into(),
                            key: ChannelsFieldKey::SendReqRunId,
                            label: "실행 ID",
                            placeholder: "run-send-1",
                        },
                        palette,
                        window,
                        cx,
                    ))
                    .child(self.render_input_field(
                        ChannelFieldSpec {
                            id: "send-req-targets-input".into(),
                            key: ChannelsFieldKey::SendReqTargets,
                            label: targets_label,
                            placeholder: if selected_allows_multi {
                                "a@example.com, b@example.com"
                            } else {
                                "C_OPS"
                            },
                        },
                        palette,
                        window,
                        cx,
                    ))
                    .child(self.render_input_field(
                        ChannelFieldSpec {
                            id: "send-req-subject-input".into(),
                            key: ChannelsFieldKey::SendReqSubject,
                            label: "제목 (선택)",
                            placeholder: "상태 보고",
                        },
                        palette,
                        window,
                        cx,
                    )),
            )
            .child(self.render_input_field(
                ChannelFieldSpec {
                    id: "send-req-body-input".into(),
                    key: ChannelsFieldKey::SendReqBody,
                    label: "발송 미리보기 본문",
                    placeholder: "승인 후 보낼 메시지 내용",
                },
                palette,
                window,
                cx,
            ))
            .child(
                div().w_full().flex().justify_end().child(
                    div()
                        .id("send-req-submit")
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
                        .when(!self.busy && !self.connector_gate.blocked, |d| {
                            d.cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                                this.submit_outbound_send_request(cx);
                            }))
                        })
                        .child("발송 승인 요청"),
                ),
            );

        if let Some(err) = self.send_req_error.as_deref() {
            card = card.child(
                well_surface(palette)
                    .w_full()
                    .p(px(space::S2_5U))
                    .border_color(danger_border)
                    .text_size(px(type_scale::XS2))
                    .text_color(danger_fg)
                    .child(err.to_string()),
            );
        }

        if let Some(resp) = &self.send_req_result {
            card = card.child(
                well_surface(palette)
                    .w_full()
                    .p(px(space::S3U))
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U))
                    .child(
                        render_wrap_row_between_fit()
                            .child(
                                div()
                                    .font_family(MONO_FONT_FAMILY)
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.fg))
                                    .child(format!("approvalId: {}", resp.approval_id)),
                            )
                            .child(status_pill(
                                palette,
                                "●",
                                format!("{} · epoch {}", resp.status, resp.policy_epoch),
                                StatusTone::Needs,
                            )),
                    )
                    .child(
                        div()
                            .font_family(MONO_FONT_FAMILY)
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg3))
                            .child(format!(
                                "expiresAt: {} · sha256: {}",
                                resp.expires_at, resp.preview.payload_sha256
                            )),
                    ),
            );
        }

        card
    }

    fn render_telegram_receive_card(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let rows: Vec<&ExternalConnectorStatus> = self
            .connectors
            .iter()
            .filter(|c| is_switchable_telegram_connector(c))
            .collect();
        if rows.is_empty() {
            return None;
        }
        let (danger_fg, _, danger_border) = danger_pill_colors(palette);
        let gate_blocked = self.connector_gate.blocked;
        let busy = self.telegram_toggle_busy_id.is_some();

        let mut card = card_surface(palette)
            .w_full()
            .p(px(space::S4U))
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .child(
                div()
                    .text_size(px(type_scale::legacy::T13_5))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(palette.fg))
                    .child("Telegram 자동 수신 (autoReceive)"),
            )
            .child(
                div()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg3))
                    .child("켜면 이전 밀린 메시지는 건너뛰고 새 메시지부터 받습니다. 외부 답장은 여전히 소유자 승인 후에만 전송됩니다."),
            );

        for (ix, conn) in rows.iter().enumerate() {
            let auto_receive = conn.auto_receive.unwrap_or(false);
            let next_on = !auto_receive;
            let cid = conn.id.clone();
            let detail = conn
                .account_label
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&conn.id);
            let help = if !auto_receive {
                "꺼져 있어요. 봇이 보내는 글만 올라가요."
            } else if conn.bound_bot_count == 0 {
                "연결된 봇이 없어 메시지를 받아도 전달할 대상이 없어요."
            } else {
                "새 메시지를 주기적으로 확인합니다."
            };
            let mut row_box = well_surface(palette)
                .w_full()
                .p(px(space::S3U))
                .flex()
                .flex_col()
                .gap(px(space::S1_5U));
            let mut header = render_wrap_row_between_fit().child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T12))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child(format!("{} ({detail})", conn.label)),
                    )
                    .when_some(
                        telegram_receive_badge(conn, gate_blocked),
                        |el, (icon, label, tone)| el.child(status_pill(palette, icon, label, tone)),
                    ),
            );
            header = header.child(render_small_pill(
                ("tg-auto-receive-toggle", ix),
                if auto_receive {
                    "메시지 받기 끄기"
                } else {
                    "메시지 받기 켜기"
                },
                !busy && !gate_blocked,
                palette,
                cx.listener(move |this, _, _, cx| {
                    this.toggle_telegram_auto_receive(cid.clone(), next_on, cx);
                }),
            ));
            row_box = row_box.child(header).child(
                div()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg3))
                    .child(help),
            );
            if let Some(last_err) = conn.last_error.as_deref().filter(|s| !s.is_empty()) {
                row_box = row_box.child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .child(format!("최근 오류: {last_err}")),
                );
            }
            if let Some(fail) = self.telegram_toggle_errors.get(&conn.id) {
                row_box = row_box.child(
                    div()
                        .px(px(space::S2U))
                        .py(px(space::S1U))
                        .rounded(px(radius::MD))
                        .border_1()
                        .border_color(danger_border)
                        .text_size(px(type_scale::XS2))
                        .text_color(danger_fg)
                        .child(format!("바꾸지 못했어요: {fail}")),
                );
            }
            card = card.child(row_box);
        }
        Some(card)
    }

    fn render_personal_link_card(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let rows: Vec<&ExternalConnectorStatus> = self
            .connectors
            .iter()
            .filter(|c| is_linkable_personal_connector(c))
            .collect();
        if rows.is_empty() {
            return None;
        }
        let (danger_fg, _, danger_border) = danger_pill_colors(palette);
        let gate_blocked = self.connector_gate.blocked;

        let mut card = card_surface(palette)
            .w_full()
            .p(px(space::S4U))
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .child(
                div()
                    .text_size(px(type_scale::legacy::T13_5))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(palette.fg))
                    .child("개인 계정 연결 (Slack · IMAP)"),
            )
            .child(
                div()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg3))
                    .child("검증된 Slack 또는 IMAP 커넥터를 개인 조회 계정에 연결합니다. 실패해도 기존 입력과 시크릿은 유지됩니다."),
            );

        for (ix, conn) in rows.iter().enumerate() {
            let cid = conn.id.clone();
            let kind = conn.kind;
            let row_busy = self.personal_link_busy_id.is_some();
            let account = conn
                .account_label
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&conn.id);
            let mut row_box = well_surface(palette)
                .w_full()
                .p(px(space::S3U))
                .flex()
                .flex_col()
                .gap(px(space::S1_5U))
                .child(
                    render_wrap_row_between_fit()
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T12))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg))
                                .child(format!("{} · {} ({account})", kind.label(), conn.label)),
                        )
                        .child(render_small_pill(
                            ("personal-link-btn", ix),
                            if self.personal_link_busy(&conn.id) {
                                "연결 중…"
                            } else {
                                "개인 계정 연결"
                            },
                            !row_busy && !gate_blocked,
                            palette,
                            cx.listener(move |this, _, _, cx| {
                                this.link_personal_connector(cid.clone(), kind, cx);
                            }),
                        )),
                );
            if let Some((ok, msg)) = self.personal_link_messages.get(&conn.id) {
                if *ok {
                    row_box =
                        row_box.child(status_pill(palette, "✓", msg.clone(), StatusTone::Done));
                } else {
                    row_box = row_box.child(
                        div()
                            .px(px(space::S2U))
                            .py(px(space::S1U))
                            .rounded(px(radius::MD))
                            .border_1()
                            .border_color(danger_border)
                            .text_size(px(type_scale::XS2))
                            .text_color(danger_fg)
                            .child(msg.clone()),
                    );
                }
            }
            card = card.child(row_box);
        }
        Some(card)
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
            .p(px(space::S4U))
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .child(
                render_wrap_row_between_fit()
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T13_5))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(palette.fg))
                            .child("외부 수신 · 채널 상태"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(space::S1_5U))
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
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(rgb(palette.fg3))
                    .child(format!(
                        "등록된 외부 채널 {}개 · 들어오는 이메일은 항상 읽기·초안 작성까지만 허용됩니다.",
                        channel_count
                    )),
            );
        root = root.child(status_card);
        if let Some(tg_card) = self.render_telegram_receive_card(palette, cx) {
            root = root.child(tg_card);
        }
        if let Some(link_card) = self.render_personal_link_card(palette, cx) {
            root = root.child(link_card);
        }

        let mut email_card = card_surface(palette)
            .w_full()
            .p(px(space::S4U))
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .child(
                div()
                    .text_size(px(type_scale::legacy::T13_5))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(palette.fg))
                    .child("수신 이메일 미리보기"),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .gap(px(space::S2_5U))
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
        root = root
            .child(email_card)
            .children(self.render_webhook_card(palette, cx));

        let inbound_provider =
            INBOUND_PROVIDERS[self.inbound_provider_idx % INBOUND_PROVIDERS.len()];
        let mut tester_card = card_surface(palette)
            .w_full()
            .p(px(space::S4U))
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .child(
                render_wrap_row_between_fit()
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T13_5))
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
                    .gap(px(space::S2_5U))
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
                    .p(px(space::S3U))
                    .flex()
                    .flex_col()
                    .gap(px(space::S1_5U))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(space::S2U))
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
                            .text_size(px(type_scale::XS2))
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

        if let Some(err) = self.error_message() {
            let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
            col = col.child(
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
            col = col.child(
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
            .unwrap_or((element_bounds, element_bounds.left() + px(space::S2_5U)));
        Some(Bounds::new(
            gpui::point(caret_x, bounds.top() + px(space::S2U)),
            size(px(space::S2_5U), px(space::legacy::PX18)),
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
    id: impl Into<ElementId>,
    label: &str,
    enabled: bool,
    palette: &'static ThemePalette,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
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
        .when(enabled, |d| d.cursor_pointer().on_click(on_click))
        .when(!enabled, |d| d.opacity(opacity::MUTED))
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
        style.size.height = px(space::legacy::PX34).into();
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
                        thickness: px(border::THICK),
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
        let shaped =
            window
                .text_system()
                .shape_line(display, px(type_scale::legacy::T12), &runs, None);
        let cursor_utf8 = if clean.is_empty() {
            0
        } else {
            floor_char_boundary(&clean, self.selected.end)
        };
        let caret_x = bounds.left() + px(space::S2_5U) + shaped.x_for_index(cursor_utf8);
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
                let origin = gpui::point(
                    bounds.left() + px(space::S2_5U),
                    bounds.top() + px(space::S2U),
                );
                let _ = line.paint(origin, px(type_scale::LH_UI), window, cx);
                if self.is_active && self.focused {
                    let cursor_utf8 = if self.text.is_empty() {
                        0
                    } else {
                        self.selected.end.min(line.len())
                    };
                    let cx_pos = origin.x + line.x_for_index(cursor_utf8);
                    window.paint_quad(gpui::fill(
                        Bounds::new(
                            gpui::point(cx_pos, origin.y),
                            size(px(space::S0_5U), px(space::S4U)),
                        ),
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

    async fn serve_channels_mock(
        listener: tokio::net::TcpListener,
        pairings_resp: (&'static str, String),
        tickets_resp: (&'static str, String),
        ingress_resp: (&'static str, String),
        status_resp: (&'static str, String),
    ) {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        for _ in 0..4 {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let pairings_resp = pairings_resp.clone();
            let tickets_resp = tickets_resp.clone();
            let ingress_resp = ingress_resp.clone();
            let status_resp = status_resp.clone();
            tokio::spawn(async move {
                let mut reader = BufReader::new(&mut socket);
                let mut req_line = String::new();
                if reader.read_line(&mut req_line).await.unwrap_or(0) == 0 {
                    return;
                }
                loop {
                    let mut header = String::new();
                    if reader.read_line(&mut header).await.unwrap_or(0) == 0 || header == "\r\n" {
                        break;
                    }
                }
                let path = req_line.split_whitespace().nth(1).unwrap_or("");
                let (status_line, body) = match path {
                    "/api/channels/pairings" => pairings_resp,
                    "/api/channels/tickets" => tickets_resp,
                    "/api/channels/ingress" => ingress_resp,
                    "/api/channels/status" => status_resp,
                    _ => ("404 Not Found", "{}".to_string()),
                };
                if status_line.is_empty() {
                    return;
                }
                let raw = format!(
                    "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(raw.as_bytes()).await;
            });
        }
    }

    struct TestOpsState {
        pairings: Vec<ChannelPairingRecord>,
        pending_pairings: Vec<ChannelPairingRecord>,
        tickets: Vec<ChannelActionTicket>,
        tickets_state: TicketsLoadState,
        selected_ticket_id: Option<String>,
        ingress: Option<ChannelIngressResponse>,
        status_summary: Option<ChannelIngressResponse>,
        ticket_record_id: ComposerBuffer,
        error_message: Option<String>,
    }

    impl TestOpsState {
        fn new() -> Self {
            Self {
                pairings: Vec::new(),
                pending_pairings: Vec::new(),
                tickets: Vec::new(),
                tickets_state: TicketsLoadState::Loaded,
                selected_ticket_id: None,
                ingress: None,
                status_summary: None,
                ticket_record_id: ComposerBuffer::new(),
                error_message: None,
            }
        }

        fn apply(&mut self, outcome: Result<ChannelsReloadPayload, String>) {
            match outcome {
                Ok(payload) => {
                    apply_snapshot_fields(
                        ChannelsSnapshotTarget {
                            pairings: &mut self.pairings,
                            pending_pairings: &mut self.pending_pairings,
                            tickets: &mut self.tickets,
                            tickets_state: &mut self.tickets_state,
                            selected_ticket_id: &mut self.selected_ticket_id,
                            ingress: &mut self.ingress,
                        },
                        ChannelsSnapshotInput {
                            pairings: &payload.pairings.pairings,
                            pending: &payload.pairings.pending,
                            tickets: payload.tickets,
                            tickets_state: payload.tickets_state.clone(),
                            ingress: payload.ingress,
                        },
                    );
                    apply_post_snapshot_fields(
                        &self.pairings,
                        &mut self.tickets_state,
                        &mut self.status_summary,
                        &mut self.ticket_record_id,
                        &mut self.error_message,
                        payload.tickets_state,
                        payload.status,
                    );
                }
                Err(err) => {
                    self.error_message = Some(err);
                }
            }
        }
    }

    fn run_channels_reload_case(
        pairings_resp: (&'static str, String),
        tickets_resp: (&'static str, String),
        ingress_resp: (&'static str, String),
        status_resp: (&'static str, String),
    ) -> Result<ChannelsReloadPayload, String> {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async move {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let url = format!("http://{addr}");
            let client = desk_protocol::DeskClient::new(
                desk_protocol::DeskConfig::new(&url, "t".repeat(32)).unwrap(),
            )
            .unwrap();
            let server = tokio::spawn(serve_channels_mock(
                listener,
                pairings_resp,
                tickets_resp,
                ingress_resp,
                status_resp,
            ));
            let res = fetch_channels_reload_payload(&client).await;
            let _ = server.await;
            res
        })
    }

    fn sample_pairings_json() -> String {
        serde_json::json!({
            "pairings": [
                {
                    "id": "pair-active-1",
                    "provider": "telegram",
                    "senderId": "tg-100",
                    "displayName": "Ops Phone",
                    "status": "confirmed",
                    "scopes": ["board:read"]
                }
            ],
            "pending": [
                {
                    "id": "pair-pending-1",
                    "provider": "slack",
                    "senderId": "U900",
                    "displayName": "Pending Reviewer",
                    "status": "pending",
                    "scopes": ["board:read"]
                }
            ]
        })
        .to_string()
    }

    fn sample_ingress_json() -> String {
        serde_json::json!({
            "ok": true,
            "channels": [{"provider": "telegram", "configured": true}],
            "emailApprovalEnabled": false
        })
        .to_string()
    }

    #[test]
    fn reload_populates_pairings_and_surfaces_unavailable_when_tickets_returns_501() {
        let tickets_501 = serde_json::json!({
            "error": {
                "code": "capability_unavailable",
                "message": "This feature is not supported on this platform.",
                "capability": "bots.action_tickets",
                "reason": "unsupported_platform"
            }
        })
        .to_string();
        let outcome = run_channels_reload_case(
            ("200 OK", sample_pairings_json()),
            ("501 Not Implemented", tickets_501),
            ("200 OK", sample_ingress_json()),
            ("200 OK", sample_ingress_json()),
        );
        let mut state = TestOpsState::new();
        state.apply(outcome);
        assert_eq!(state.pairings.len(), 1);
        assert_eq!(state.pairings[0].effective_id(), "pair-active-1");
        assert_eq!(state.pending_pairings.len(), 1);
        assert_eq!(state.pending_pairings[0].effective_id(), "pair-pending-1");
        assert_eq!(state.ticket_record_id.text(), "pair-active-1");
        assert!(state.ingress.is_some());
        assert!(state.status_summary.is_some());
        assert!(state.error_message.is_none());
        assert!(state.tickets.is_empty());
        assert!(matches!(
            state.tickets_state,
            TicketsLoadState::Unavailable(_)
        ));
        assert_eq!(
            tickets_queue_heading(state.tickets.len(), &state.tickets_state),
            "ActionTicket 대기열 (사용 불가)"
        );
    }

    #[test]
    fn reload_populates_pairings_when_tickets_returns_503_capability_unavailable() {
        let tickets_503 = serde_json::json!({
            "error": {
                "code": "capability_unavailable",
                "message": "This feature is turned off.",
                "capability": "bots.action_tickets",
                "reason": "disabled"
            }
        })
        .to_string();
        let outcome = run_channels_reload_case(
            ("200 OK", sample_pairings_json()),
            ("503 Service Unavailable", tickets_503),
            ("200 OK", sample_ingress_json()),
            ("200 OK", sample_ingress_json()),
        );
        let mut state = TestOpsState::new();
        state.apply(outcome);
        assert_eq!(state.pairings.len(), 1);
        assert_eq!(state.pending_pairings.len(), 1);
        assert!(state.error_message.is_none());
        assert_eq!(
            state.tickets_state,
            TicketsLoadState::Unavailable("HTTP 503: This feature is turned off.".to_string())
        );
    }

    #[test]
    fn reload_aborts_and_preserves_existing_pairings_when_pairings_endpoint_fails() {
        let outcome = run_channels_reload_case(
            (
                "500 Internal Server Error",
                "{\"error\":\"db\"}".to_string(),
            ),
            ("501 Not Implemented", "{}".to_string()),
            ("200 OK", sample_ingress_json()),
            ("200 OK", sample_ingress_json()),
        );
        let mut state = TestOpsState::new();
        state.pairings.push(ChannelPairingRecord {
            id: "existing-pair".to_string(),
            status: Some("confirmed".to_string()),
            ..Default::default()
        });
        state.apply(outcome);
        assert_eq!(state.pairings.len(), 1);
        assert_eq!(state.pairings[0].effective_id(), "existing-pair");
        assert!(
            state
                .error_message
                .as_deref()
                .is_some_and(|e| e.contains("500"))
        );
    }

    #[test]
    fn reload_preserves_pairings_and_surfaces_unexpected_tickets_server_error() {
        let outcome = run_channels_reload_case(
            ("200 OK", sample_pairings_json()),
            (
                "500 Internal Server Error",
                "{\"error\":\"boom\"}".to_string(),
            ),
            ("200 OK", sample_ingress_json()),
            ("200 OK", sample_ingress_json()),
        );
        let mut state = TestOpsState::new();
        state.apply(outcome);
        assert_eq!(state.pairings.len(), 1);
        assert_eq!(state.pending_pairings.len(), 1);
        assert!(matches!(state.tickets_state, TicketsLoadState::Failed(_)));
        assert!(
            state
                .error_message
                .as_deref()
                .is_some_and(|e| e.contains("500"))
        );
        assert_eq!(
            tickets_queue_heading(state.tickets.len(), &state.tickets_state),
            "ActionTicket 대기열 (불러오기 실패)"
        );
    }

    #[test]
    fn reload_succeeds_normally_when_tickets_returns_200() {
        let tickets_200 = serde_json::json!({
            "ok": true,
            "tickets": [
                {
                    "actionId": "act-1",
                    "recordId": "pair-active-1",
                    "provider": "telegram",
                    "channelId": "chat-1",
                    "project": "proj-1",
                    "run": "run-1",
                    "actionKey": "approve_step",
                    "op": "approve"
                }
            ]
        })
        .to_string();
        let outcome = run_channels_reload_case(
            ("200 OK", sample_pairings_json()),
            ("200 OK", tickets_200),
            ("200 OK", sample_ingress_json()),
            ("200 OK", sample_ingress_json()),
        );
        let mut state = TestOpsState::new();
        state.apply(outcome);
        assert_eq!(state.pairings.len(), 1);
        assert_eq!(state.pending_pairings.len(), 1);
        assert_eq!(state.tickets.len(), 1);
        assert_eq!(state.selected_ticket_id.as_deref(), Some("act-1"));
        assert_eq!(state.tickets_state, TicketsLoadState::Loaded);
        assert!(state.error_message.is_none());
        assert_eq!(
            tickets_queue_heading(state.tickets.len(), &state.tickets_state),
            "ActionTicket 대기열 (1)"
        );
    }

    #[test]
    fn reload_treats_generic_503_without_capability_code_as_failure() {
        let non_cap_503 = serde_json::json!({
            "error": {
                "code": "upstream_busy",
                "message": "temporary overload capability_unavailable_unrelated"
            }
        })
        .to_string();
        let outcome = run_channels_reload_case(
            ("200 OK", sample_pairings_json()),
            ("503 Service Unavailable", non_cap_503),
            ("200 OK", sample_ingress_json()),
            ("200 OK", sample_ingress_json()),
        );
        let mut state = TestOpsState::new();
        state.apply(outcome);
        assert_eq!(state.pairings.len(), 1);
        assert!(matches!(state.tickets_state, TicketsLoadState::Failed(_)));
        assert!(
            state
                .error_message
                .as_deref()
                .is_some_and(|e| e.contains("503"))
        );
        assert!(!is_tickets_unavailable_error(
            &desk_protocol::DeskError::HttpStatus {
                status: 503,
                message: "service unavailable".to_string(),
            }
        ));
    }

    #[test]
    fn reload_preserves_pairings_and_surfaces_transport_error_on_tickets() {
        let outcome = run_channels_reload_case(
            ("200 OK", sample_pairings_json()),
            ("", String::new()),
            ("200 OK", sample_ingress_json()),
            ("200 OK", sample_ingress_json()),
        );
        let mut state = TestOpsState::new();
        state.apply(outcome);
        assert_eq!(state.pairings.len(), 1);
        assert!(matches!(state.tickets_state, TicketsLoadState::Failed(_)));
        assert!(state.error_message.is_some());
    }

    #[test]
    fn reload_clears_stale_tickets_when_transitioning_from_loaded_to_unavailable_or_failed() {
        let loaded_outcome = run_channels_reload_case(
            ("200 OK", sample_pairings_json()),
            (
                "200 OK",
                serde_json::json!({
                    "ok": true,
                    "tickets": [{
                        "actionId": "act-stale-1",
                        "recordId": "pair-active-1",
                        "provider": "telegram",
                        "channelId": "chat-1",
                        "project": "proj-1",
                        "run": "run-1",
                        "actionKey": "approve_step",
                        "op": "approve"
                    }]
                })
                .to_string(),
            ),
            ("200 OK", sample_ingress_json()),
            ("200 OK", sample_ingress_json()),
        );
        let mut state = TestOpsState::new();
        state.apply(loaded_outcome);
        assert_eq!(state.tickets.len(), 1);
        assert_eq!(state.selected_ticket_id.as_deref(), Some("act-stale-1"));

        let unavail_outcome = run_channels_reload_case(
            ("200 OK", sample_pairings_json()),
            ("501 Not Implemented", "{}".to_string()),
            ("200 OK", sample_ingress_json()),
            ("200 OK", sample_ingress_json()),
        );
        state.apply(unavail_outcome);
        assert!(state.tickets.is_empty());
        assert!(state.selected_ticket_id.is_none());
        assert!(matches!(
            state.tickets_state,
            TicketsLoadState::Unavailable(_)
        ));
        assert!(state.error_message.is_none());

        state.apply(run_channels_reload_case(
            ("200 OK", sample_pairings_json()),
            (
                "200 OK",
                serde_json::json!({
                    "ok": true,
                    "tickets": [{
                        "actionId": "act-stale-2",
                        "recordId": "pair-active-1",
                        "provider": "telegram",
                        "channelId": "chat-1",
                        "project": "proj-1",
                        "run": "run-1",
                        "actionKey": "approve_step",
                        "op": "approve"
                    }]
                })
                .to_string(),
            ),
            ("200 OK", sample_ingress_json()),
            ("200 OK", sample_ingress_json()),
        ));
        assert_eq!(state.tickets.len(), 1);
        assert_eq!(state.selected_ticket_id.as_deref(), Some("act-stale-2"));

        let failed_outcome = run_channels_reload_case(
            ("200 OK", sample_pairings_json()),
            (
                "500 Internal Server Error",
                "{\"error\":\"down\"}".to_string(),
            ),
            ("200 OK", sample_ingress_json()),
            ("200 OK", sample_ingress_json()),
        );
        state.apply(failed_outcome);
        assert!(state.tickets.is_empty());
        assert!(state.selected_ticket_id.is_none());
        assert!(matches!(state.tickets_state, TicketsLoadState::Failed(_)));
        assert!(
            state
                .error_message
                .as_deref()
                .is_some_and(|e| e.contains("500"))
        );
    }

    fn sample_connector(
        id: &str,
        kind: ExternalConnectorKind,
        transport_mode: ConnectorTransportMode,
        state: ExternalConnectorState,
        auto_receive: Option<bool>,
        polling_active: Option<bool>,
    ) -> ExternalConnectorStatus {
        ExternalConnectorStatus {
            id: id.to_string(),
            kind,
            label: format!("{id}-label"),
            transport_mode,
            state,
            has_credentials: true,
            credential_fingerprint: Some("fp".to_string()),
            account_label: Some("ops@example.com".to_string()),
            scopes: Vec::new(),
            allowlist: Default::default(),
            auto_receive,
            polling_active,
            bound_bot_count: 1,
            last_inbound_at: None,
            last_outbound_at: None,
            last_error: None,
            updated_at: String::new(),
        }
    }

    #[test]
    fn telegram_receive_badge_matches_web_rules() {
        let off = sample_connector(
            "tg-1",
            ExternalConnectorKind::Telegram,
            ConnectorTransportMode::Polling,
            ExternalConnectorState::Connected,
            Some(false),
            Some(false),
        );
        assert!(is_switchable_telegram_connector(&off));
        assert_eq!(
            telegram_receive_badge(&off, false),
            Some(("○", "보내기만", StatusTone::Idle))
        );

        let on_polling = sample_connector(
            "tg-2",
            ExternalConnectorKind::Telegram,
            ConnectorTransportMode::Polling,
            ExternalConnectorState::Connected,
            Some(true),
            Some(true),
        );
        assert_eq!(
            telegram_receive_badge(&on_polling, false),
            Some(("✓", "받는 중", StatusTone::Done))
        );
        assert_eq!(
            telegram_receive_badge(&on_polling, true),
            Some(("⏸", "지금은 받지 않아요", StatusTone::Idle))
        );

        let on_err = sample_connector(
            "tg-3",
            ExternalConnectorKind::Telegram,
            ConnectorTransportMode::Polling,
            ExternalConnectorState::Error,
            Some(true),
            Some(true),
        );
        assert_eq!(
            telegram_receive_badge(&on_err, false),
            Some(("⏸", "지금은 받지 않아요", StatusTone::Idle))
        );

        let webhook = sample_connector(
            "tg-4",
            ExternalConnectorKind::Telegram,
            ConnectorTransportMode::Webhook,
            ExternalConnectorState::Connected,
            Some(true),
            Some(false),
        );
        assert!(!is_switchable_telegram_connector(&webhook));
    }

    #[test]
    fn linkable_personal_connector_and_error_formatting_match_contract() {
        let slack_ok = sample_connector(
            "slack-1",
            ExternalConnectorKind::Slack,
            ConnectorTransportMode::Socket,
            ExternalConnectorState::Connected,
            None,
            None,
        );
        let imap_ok = sample_connector(
            "imap-1",
            ExternalConnectorKind::ImapSmtp,
            ConnectorTransportMode::ImapSmtp,
            ExternalConnectorState::Connected,
            None,
            None,
        );
        let slack_err = sample_connector(
            "slack-2",
            ExternalConnectorKind::Slack,
            ConnectorTransportMode::Socket,
            ExternalConnectorState::Error,
            None,
            None,
        );
        assert!(is_linkable_personal_connector(&slack_ok));
        assert!(is_linkable_personal_connector(&imap_ok));
        assert!(!is_linkable_personal_connector(&slack_err));

        let err = desk_protocol::DeskError::HttpStatus {
            status: 409,
            message: r#"{"error":{"code":"already_linked"}}"#.to_string(),
        };
        assert_eq!(
            format_personal_link_error_ko(&err),
            "이미 개인 계정에 연결되어 있습니다. (already_linked)"
        );
    }

    #[test]
    fn build_outbound_send_request_validates_and_builds_approval_preview() {
        let slack = sample_connector(
            "slack-1",
            ExternalConnectorKind::Slack,
            ConnectorTransportMode::Socket,
            ExternalConnectorState::Connected,
            None,
            None,
        );
        assert!(
            build_outbound_send_request(OutboundSendFormInput {
                connector: &slack,
                bot_id: "",
                run_id: "run-1",
                targets_csv: "C_OPS",
                subject: "",
                body_preview: "hi",
            })
            .is_err()
        );
        let ok = build_outbound_send_request(OutboundSendFormInput {
            connector: &slack,
            bot_id: "bot-ops",
            run_id: "run-1",
            targets_csv: "C_OPS",
            subject: "  ",
            body_preview: "배포 완료 안내",
        })
        .expect("valid send request");
        assert_eq!(ok.bot_id, "bot-ops");
        assert_eq!(ok.run_id, "run-1");
        assert_eq!(ok.preview.connector_id, "slack-1");
        assert_eq!(ok.preview.recipients_or_target, vec!["C_OPS"]);
        assert_eq!(ok.preview.subject, None);
        assert_eq!(ok.preview.attachment_count, 0);
        assert!(ok.preview.attachment_sha256s.is_empty());

        assert!(
            build_outbound_send_request(OutboundSendFormInput {
                connector: &slack,
                bot_id: "bot-ops",
                run_id: "run-1",
                targets_csv: "C_OPS, C_LOG",
                subject: "",
                body_preview: "multi rejected on slack",
            })
            .is_err()
        );

        let gmail_read_only = sample_connector(
            "gmail-ro",
            ExternalConnectorKind::Gmail,
            ConnectorTransportMode::OauthPolling,
            ExternalConnectorState::Connected,
            None,
            None,
        );
        assert!(!is_send_request_connector(&gmail_read_only));
        assert!(
            build_outbound_send_request(OutboundSendFormInput {
                connector: &gmail_read_only,
                bot_id: "bot-ops",
                run_id: "run-2",
                targets_csv: "a@example.com",
                subject: "보고",
                body_preview: "missing send scope rejected",
            })
            .is_err()
        );

        let mut gmail = gmail_read_only;
        gmail.id = "gmail-1".to_string();
        gmail.scopes = vec!["https://www.googleapis.com/auth/gmail.send".to_string()];
        assert!(is_send_request_connector(&gmail));
        let gmail_ok = build_outbound_send_request(OutboundSendFormInput {
            connector: &gmail,
            bot_id: "bot-ops",
            run_id: "run-2",
            targets_csv: "a@example.com, b@example.com",
            subject: "보고",
            body_preview: "multi allowed on gmail",
        })
        .expect("gmail multi recipients");
        assert_eq!(
            gmail_ok.preview.recipients_or_target,
            vec!["a@example.com", "b@example.com"]
        );

        let mut threads_read_only = sample_connector(
            "threads-ro",
            ExternalConnectorKind::Threads,
            ConnectorTransportMode::OauthPolling,
            ExternalConnectorState::Connected,
            None,
            None,
        );
        assert!(!is_send_request_connector(&threads_read_only));
        assert!(
            build_outbound_send_request(OutboundSendFormInput {
                connector: &threads_read_only,
                bot_id: "bot-ops",
                run_id: "run-4",
                targets_csv: "me",
                subject: "",
                body_preview: "missing publish scope rejected",
            })
            .is_err()
        );
        threads_read_only.scopes = vec!["threads_basic".to_string()];
        assert!(!is_send_request_connector(&threads_read_only));

        let mut threads = threads_read_only;
        threads.id = "threads-1".to_string();
        threads.scopes = vec![
            "threads_basic".to_string(),
            "threads_content_publish".to_string(),
        ];
        assert!(is_send_request_connector(&threads));
        let threads_ok = build_outbound_send_request(OutboundSendFormInput {
            connector: &threads,
            bot_id: "bot-ops",
            run_id: "run-4",
            targets_csv: "me",
            subject: "",
            body_preview: "threads post after approval",
        })
        .expect("threads post allowed after approval");
        assert_eq!(threads_ok.preview.connector_id, "threads-1");
        assert!(
            build_outbound_send_request(OutboundSendFormInput {
                connector: &threads,
                bot_id: "bot-ops",
                run_id: "run-4",
                targets_csv: "me, other",
                subject: "",
                body_preview: "multi rejected on threads",
            })
            .is_err()
        );

        let imap = sample_connector(
            "imap-1",
            ExternalConnectorKind::ImapSmtp,
            ConnectorTransportMode::ImapSmtp,
            ExternalConnectorState::Connected,
            None,
            None,
        );
        assert!(!is_send_request_connector(&imap));
        assert!(
            build_outbound_send_request(OutboundSendFormInput {
                connector: &imap,
                bot_id: "bot-ops",
                run_id: "run-3",
                targets_csv: "a@example.com",
                subject: "",
                body_preview: "unsupported on imap",
            })
            .is_err()
        );
    }

    #[test]
    fn generation_guard_and_runtime_gate_preserve_safety_invariants() {
        let cfg_a = DeskConfig::new("http://127.0.0.1:10001", "token-a").unwrap();
        let cfg_b = DeskConfig::new("http://127.0.0.1:10002", "token-b").unwrap();
        assert!(is_current_generation_and_config(3, 3, Some(&cfg_a), &cfg_a));
        assert!(!is_current_generation_and_config(
            4,
            3,
            Some(&cfg_a),
            &cfg_a
        ));
        assert!(!is_current_generation_and_config(
            3,
            3,
            Some(&cfg_b),
            &cfg_a
        ));
        assert!(!is_current_generation_and_config(3, 3, None, &cfg_a));

        let read_gen_before = 1u64;
        let conn_gen_before = 1u64;
        let read_gen_after_same_cfg_reload = read_gen_before + 1;
        let conn_gen_after_same_cfg_reload = conn_gen_before;
        assert!(!is_current_generation_and_config(
            read_gen_after_same_cfg_reload,
            read_gen_before,
            Some(&cfg_a),
            &cfg_a
        ));
        assert!(is_current_generation_and_config(
            conn_gen_after_same_cfg_reload,
            conn_gen_before,
            Some(&cfg_a),
            &cfg_a
        ));

        let open_gate = ConnectorGateState {
            blocked: false,
            code: None,
            host_mode: "normal".to_string(),
            estop: false,
        };
        assert!(!effective_gate_blocked(&open_gate, false));
        assert!(effective_gate_blocked(&open_gate, true));
        let estop_gate = ConnectorGateState {
            estop: true,
            ..open_gate.clone()
        };
        assert!(effective_gate_blocked(&estop_gate, false));
        let hold_gate = ConnectorGateState {
            host_mode: "boot-hold".to_string(),
            ..open_gate
        };
        assert!(effective_gate_blocked(&hold_gate, false));
    }

    #[test]
    fn outbound_send_form_fields_clear_after_success() {
        let mut bot_id = ComposerBuffer::new();
        let mut run_id = ComposerBuffer::new();
        let mut targets = ComposerBuffer::new();
        let mut subject = ComposerBuffer::new();
        let mut body = ComposerBuffer::new();
        for (buf, val) in [
            (&mut bot_id, "bot-1"),
            (&mut run_id, "run-1"),
            (&mut targets, "C_OPS"),
            (&mut subject, "subj"),
            (&mut body, "hello"),
        ] {
            buf.replace_text_in_range(None, val);
        }
        clear_outbound_send_buffers(
            &mut bot_id,
            &mut run_id,
            &mut targets,
            &mut subject,
            &mut body,
        );
        assert!(
            bot_id.text().is_empty()
                && run_id.text().is_empty()
                && targets.text().is_empty()
                && subject.text().is_empty()
                && body.text().is_empty()
        );
    }
}
