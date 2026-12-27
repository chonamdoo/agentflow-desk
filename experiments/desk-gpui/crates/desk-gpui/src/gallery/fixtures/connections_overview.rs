use std::sync::Arc;

use desk_protocol::{
    ChannelAllowlistRule, ConnectorGateState, ExternalConnectorKind as K,
    ExternalConnectorState as S, ExternalConnectorStatus, HostMode, McpConnectorSummary,
    UnifiedConnectorsResponse,
};
use gpui::{AppContext, IntoElement, ParentElement, Styled, div};

use super::{gallery_entries, sv};
use crate::connections_pane::{ConnectionsPane, ConnectionsPaneCallbacks, ConnectionsTab};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};

const SOURCES: &[&str] = &["connections_pane.rs", "personal_connections_view.rs"];
type Row = (&'static str, K, &'static str, S, Option<&'static str>);

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(ConnectionsOverview, SOURCES;
    "typical", Typical, typical, || sv(&["연결 · 채널", "메신저 채널", "이메일 · 소셜", "Slack · Slack 워크스페이스", "Gmail · Gmail 알림", "모바일 기기 · 원격 연결"]), None;
    "empty", Empty, empty, || sv(&["연결 · 채널", "연결된 계정이 없습니다. 상단 '+ 연결하기'를 눌러 외부 포트를 열지 않고 안전하게 연결하세요."]), None;
    "dense", Dense, dense, || sv(&["연결 · 채널", "Slack · Slack 주요 채널", "Telegram · Telegram 운영 봇", "LinkedIn · LinkedIn 회사 페이지"]), None;
    "blocked", Blocked, blocked, || sv(&["연결 · 채널", "외부 채널 연결이 안전 잠금 상태입니다"]), None;
);

fn typical(fx: &mut FixtureCx) -> GalleryView {
    let rows: &[Row] = &[
        (
            "c1",
            K::Slack,
            "Slack 워크스페이스",
            S::Connected,
            Some("team@agentflow.dev"),
        ),
        (
            "c2",
            K::Gmail,
            "Gmail 알림",
            S::Connected,
            Some("ops@example.com"),
        ),
    ];
    pane_view(
        fx,
        rows,
        &[("bot-pm", "mcp-github", true)],
        Default::default(),
        HostMode::Normal,
        false,
    )
}

fn empty(fx: &mut FixtureCx) -> GalleryView {
    pane_view(fx, &[], &[], Default::default(), HostMode::Normal, false)
}

fn dense(fx: &mut FixtureCx) -> GalleryView {
    let rows: &[Row] = &[
        (
            "c1",
            K::Slack,
            "Slack 주요 채널",
            S::Connected,
            Some("workspace-a"),
        ),
        (
            "c2",
            K::Telegram,
            "Telegram 운영 봇",
            S::Reconnecting,
            Some("@ops_bot"),
        ),
        (
            "c3",
            K::Discord,
            "Discord 커뮤니티",
            S::Paused,
            Some("guild-dev"),
        ),
        ("c4", K::Whatsapp, "WhatsApp 알림", S::Disconnected, None),
        (
            "c5",
            K::Gmail,
            "Gmail 발송",
            S::Connected,
            Some("ops@example.com"),
        ),
        (
            "c6",
            K::ImapSmtp,
            "사내 메일",
            S::Error,
            Some("mail@corp.local"),
        ),
        ("c7", K::X, "X 공식 계정", S::Connected, Some("@agentflow")),
        (
            "c8",
            K::Linkedin,
            "LinkedIn 회사 페이지",
            S::Connected,
            Some("Nara"),
        ),
    ];
    let mcps = &[
        ("bot-pm", "mcp-github", true),
        ("bot-qa", "mcp-linear", false),
    ];
    pane_view(fx, rows, mcps, Default::default(), HostMode::Normal, false)
}

fn blocked(fx: &mut FixtureCx) -> GalleryView {
    let rows: &[Row] = &[(
        "c1",
        K::Slack,
        "Slack 워크스페이스",
        S::Paused,
        Some("team@agentflow.dev"),
    )];
    let gate = ConnectorGateState {
        blocked: true,
        code: Some("estop_active".into()),
        host_mode: "boot-hold".into(),
        estop: true,
    };
    pane_view(fx, rows, &[], gate, HostMode::BootHold, true)
}

fn pane_view(
    fx: &mut FixtureCx,
    rows: &[Row],
    mcps: &[(&str, &str, bool)],
    gate: ConnectorGateState,
    host_mode: HostMode,
    estop: bool,
) -> GalleryView {
    let response = UnifiedConnectorsResponse {
        connectors: rows.iter().map(build_connector).collect(),
        gate,
        mcp_connectors: mcps
            .iter()
            .map(|(b, c, v)| McpConnectorSummary {
                bot_id: (*b).into(),
                connector_id: (*c).into(),
                verified_read_only: true,
                has_vault_ref: *v,
            })
            .collect(),
        oauth_configured_providers: vec!["slack".into(), "gmail".into()],
    };
    let theme = fx.theme;
    let pane = fx.app.new(|cx| {
        let mut pane = ConnectionsPane::new(cx, noop_callbacks());
        pane.theme_mode = theme;
        pane.active_tab = ConnectionsTab::Connectors;
        pane.apply_response(response, cx);
        pane.set_runtime_safety(host_mode, estop, cx);
        pane
    });
    Box::new(move || {
        div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(pane.clone())
            .into_any_element()
    })
}

fn build_connector(row: &Row) -> ExternalConnectorStatus {
    let (id, kind, label, state, account_label) = *row;
    ExternalConnectorStatus {
        id: id.into(),
        kind,
        label: label.into(),
        transport_mode: kind.default_transport(),
        state,
        has_credentials: account_label.is_some(),
        credential_fingerprint: account_label.map(|_| "a1b2c3".into()),
        account_label: account_label.map(str::to_string),
        scopes: vec!["board:read".into()],
        allowlist: ChannelAllowlistRule::default(),
        auto_receive: None,
        polling_active: None,
        bound_bot_count: usize::from(account_label.is_some()) as u64,
        last_inbound_at: None,
        last_outbound_at: None,
        last_error: (state == S::Error).then(|| "인증 토큰 갱신이 필요합니다.".into()),
        updated_at: "2026-12-06T00:00:00Z".into(),
    }
}

fn noop_callbacks() -> ConnectionsPaneCallbacks {
    ConnectionsPaneCallbacks {
        on_refresh: Arc::new(|| {}),
        on_open_wizard: Arc::new(|_| {}),
        on_open_mobile_pairing: Arc::new(|| {}),
        on_test_connector: Arc::new(|_| {}),
        on_sync_connector: Arc::new(|_| {}),
        on_delete_connector: Arc::new(|_| {}),
    }
}
