use desk_protocol::{ChannelActionTicket, ChannelIngressResponse, ChannelPairingRecord};
use gpui::{AppContext, ParentElement, ScrollHandle, Styled, div, px};
use serde_json::json;

use super::{centered_scroll, gallery_entries, sv};
use crate::channels_ops_view::{ChannelsOpsTab, ChannelsOpsView};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::theme::channels_ops;

const SOURCES: &[&str] = &["channels_ops_view.rs"];

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(ChannelsOps, SOURCES;
    "pairings", Typical, pairings, || sv(&["채널 페어링 요청", "페어링 요청 생성", "페어링된 채널 (2)"]), None;
    "empty", Empty, empty, || sv(&["채널 페어링 요청", "페어링된 채널 (0)", "등록된 채널 페어링이 없습니다. 위에서 요청을 만든 뒤 로컬 승인하세요."]), None;
    "tickets", Dense, tickets, || sv(&["선택된 티켓 상세 · act-ticket-1", "티켓 폐기", "봇 티켓 전달"]), None;
    "inbound-long", LongText, inbound_long, || sv(&["이메일 승인 허용", "등록된 외부 채널 2개 · 들어오는 이메일은 항상 읽기·초안 작성까지만 허용됩니다.", "수신 이메일 미리보기"]), None;
);

fn pairings(fx: &mut FixtureCx) -> GalleryView {
    let paired = vec![
        pairing("pair-1", "telegram", "tg-1001", "운영자 텔레그램", "paired"),
        pairing("pair-2", "slack", "U042", "릴리즈 채널", "paired"),
    ];
    let pending = vec![pairing(
        "pair-pending-1",
        "discord",
        "dc-900",
        "모바일 검토자",
        "pending",
    )];
    ops_view(
        fx,
        ChannelsOpsTab::Pairings,
        paired,
        pending,
        Vec::new(),
        None,
    )
}

fn empty(fx: &mut FixtureCx) -> GalleryView {
    ops_view(
        fx,
        ChannelsOpsTab::Pairings,
        Vec::new(),
        Vec::new(),
        Vec::new(),
        None,
    )
}

fn tickets(fx: &mut FixtureCx) -> GalleryView {
    let items = (1..=6)
        .map(|idx| ChannelActionTicket {
            action_id: format!("act-ticket-{idx}"),
            record_id: format!("pair-{idx}"),
            provider: if idx % 2 == 0 { "slack" } else { "telegram" }.into(),
            channel_id: format!("chat-{idx}"),
            project: "proj-demo".into(),
            run: format!("run-{idx}"),
            action_key: "approve_step".into(),
            op: "decide".into(),
            choice_index: Some(0),
            consumed_at: (idx == 6).then(|| "2026-12-06T00:10:00Z".into()),
            ..Default::default()
        })
        .collect();
    ops_view(
        fx,
        ChannelsOpsTab::Tickets,
        vec![pairing("pair-1", "telegram", "tg-1001", "운영자", "paired")],
        Vec::new(),
        items,
        None,
    )
}

fn inbound_long(fx: &mut FixtureCx) -> GalleryView {
    let ingress = ChannelIngressResponse {
        ok: true,
        channels: vec![
            json!({ "id": "ch-slack", "provider": "slack", "label": "매우긴외부채널이름-협업-검토-채널-한국어" }),
            json!({ "id": "ch-gmail", "provider": "gmail", "label": "ops-notifications@very-long-workspace-domain.example.com" }),
        ],
        email_approval_enabled: true,
        webhook_ingress: Some(json!({ "enabled": false })),
        inbound_email: Some(json!({ "enabled": true })),
    };
    ops_view(
        fx,
        ChannelsOpsTab::Inbound,
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Some(ingress),
    )
}

fn ops_view(
    fx: &mut FixtureCx,
    tab: ChannelsOpsTab,
    paired: Vec<ChannelPairingRecord>,
    pending: Vec<ChannelPairingRecord>,
    tickets: Vec<ChannelActionTicket>,
    ingress: Option<ChannelIngressResponse>,
) -> GalleryView {
    let theme = fx.theme;
    let view = fx.app.new(|cx| {
        let mut view = ChannelsOpsView::new(cx);
        view.theme_mode = theme;
        view.set_snapshot_data(paired, pending, tickets, ingress, cx);
        view.set_active_tab(tab, cx);
        view
    });
    let scroll = ScrollHandle::new();
    Box::new(move || {
        centered_scroll(
            "gallery-channels-ops-scroll",
            &scroll,
            theme,
            div()
                .w_full()
                .max_w(px(channels_ops::MAX_WIDTH_PX))
                .child(view.clone()),
        )
    })
}

fn pairing(
    id: &str,
    provider: &str,
    sender_id: &str,
    display_name: &str,
    status: &str,
) -> ChannelPairingRecord {
    ChannelPairingRecord {
        id: id.into(),
        pairing_id: (status == "pending").then(|| id.into()),
        status: Some(status.into()),
        provider: Some(provider.into()),
        sender_id: Some(sender_id.into()),
        display_name: Some(display_name.into()),
        provenance: Some("local".into()),
        scopes: vec!["board:read".into(), "ticket:decide".into()],
        requested_scopes: vec!["board:read".into()],
        allowed_projects: vec!["proj-demo".into()],
        created_at: Some("2026-12-06T00:00:00Z".into()),
        ..Default::default()
    }
}
