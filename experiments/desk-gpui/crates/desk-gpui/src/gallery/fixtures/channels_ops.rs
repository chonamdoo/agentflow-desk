use desk_protocol::{ChannelActionTicket, ChannelPairingRecord};
use gpui::{AppContext, ParentElement, ScrollHandle, Styled, div, px};

use super::{centered_scroll, gallery_entries, sv};
use crate::channels_ops_view::{ChannelsOpsTab, ChannelsOpsView};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::theme::channels_ops;

const SOURCES: &[&str] = &["channels_ops_view.rs"];
const LONG_PAIRING_NAME: &str =
    "매우긴채널페어링표시이름-모바일및외부메신저검토전용워크스페이스-01";
const LONG_PROJECT_SCOPE: &str = "very-long-workspace-project-slug-alpha-beta-gamma";
const LONG_SCOPE_LINE: &str =
    "스코프: board:read, ticket:decide · very-long-workspace-project-slug-alpha-beta-gamma";

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(ChannelsOps, SOURCES;
    "pairings", Typical, pairings, || sv(&["채널 페어링 요청", "페어링 요청 생성", "페어링된 채널 (2)"]), None;
    "empty", Empty, empty, || sv(&["채널 페어링 요청", "페어링된 채널 (0)", "등록된 채널 페어링이 없습니다. 위에서 요청을 만든 뒤 로컬 승인하세요."]), None;
    "tickets", Dense, tickets, || sv(&["선택된 티켓 상세 · act-ticket-1", "티켓 폐기", "봇 티켓 전달"]), None;
    "pairings-long", LongText, pairings_long, || sv(&[LONG_PAIRING_NAME, LONG_SCOPE_LINE, "페어링된 채널 (1)"]), None;
);

fn pairings(fx: &mut FixtureCx) -> GalleryView {
    let paired = vec![
        pairing(
            "pair-1",
            "telegram",
            "tg-1001",
            "운영자 텔레그램",
            false,
            "proj-demo",
        ),
        pairing("pair-2", "slack", "U042", "릴리즈 채널", false, "proj-demo"),
    ];
    let pending = vec![pairing(
        "pair-pending-1",
        "discord",
        "dc-900",
        "모바일 검토자",
        true,
        "proj-demo",
    )];
    ops_view(fx, ChannelsOpsTab::Pairings, paired, pending, Vec::new())
}

fn empty(fx: &mut FixtureCx) -> GalleryView {
    ops_view(
        fx,
        ChannelsOpsTab::Pairings,
        Vec::new(),
        Vec::new(),
        Vec::new(),
    )
}

fn tickets(fx: &mut FixtureCx) -> GalleryView {
    let items = (1..=6)
        .map(|i| ChannelActionTicket {
            action_id: format!("act-ticket-{i}"),
            record_id: format!("pair-{i}"),
            provider: if i % 2 == 0 { "slack" } else { "telegram" }.into(),
            channel_id: format!("chat-{i}"),
            project: "proj-demo".into(),
            run: format!("run-{i}"),
            action_key: "approve_step".into(),
            op: "decide".into(),
            choice_index: Some(0),
            consumed_at: (i == 6).then(|| "2026-12-06T00:10:00Z".into()),
            ..Default::default()
        })
        .collect();
    ops_view(
        fx,
        ChannelsOpsTab::Tickets,
        vec![pairing(
            "pair-1",
            "telegram",
            "tg-1001",
            "운영자",
            false,
            "proj-demo",
        )],
        Vec::new(),
        items,
    )
}

fn pairings_long(fx: &mut FixtureCx) -> GalleryView {
    let paired = vec![pairing(
        "pair-long",
        "slack",
        "U999-long-external-id",
        LONG_PAIRING_NAME,
        false,
        LONG_PROJECT_SCOPE,
    )];
    ops_view(fx, ChannelsOpsTab::Pairings, paired, Vec::new(), Vec::new())
}

fn ops_view(
    fx: &mut FixtureCx,
    tab: ChannelsOpsTab,
    paired: Vec<ChannelPairingRecord>,
    pending: Vec<ChannelPairingRecord>,
    tickets: Vec<ChannelActionTicket>,
) -> GalleryView {
    let theme = fx.theme;
    let view = fx.app.new(|cx| {
        let mut view = ChannelsOpsView::new(cx);
        view.theme_mode = theme;
        view.set_snapshot_data(paired, pending, tickets, None, cx);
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
    sender: &str,
    name: &str,
    pending: bool,
    project: &str,
) -> ChannelPairingRecord {
    ChannelPairingRecord {
        id: id.into(),
        pairing_id: pending.then(|| id.into()),
        status: Some(if pending { "pending" } else { "paired" }.into()),
        provider: Some(provider.into()),
        sender_id: Some(sender.into()),
        display_name: Some(name.into()),
        scopes: vec!["board:read".into(), "ticket:decide".into()],
        allowed_projects: vec![project.into()],
        ..Default::default()
    }
}
