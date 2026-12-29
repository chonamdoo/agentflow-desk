use desk_protocol::{ExternalConnectorKind, ExternalConnectorStatus};
use gpui::{
    App, Div, FocusHandle, FontWeight, Hsla, InteractiveElement, KeyDownEvent, ParentElement,
    SharedString, Stateful, Styled, Window, div, prelude::*, px, rgb, rgba,
};

use crate::theme::{StatusTone, ThemePalette, border, radius, space, status_pill, type_scale};

pub const EXTERNAL_BOT_SECURITY_CONTRACT: &str = "읽기 전용 · 도구 실행 꺼짐";
pub const GMAIL_CAPABILITY_LABEL: &str = "읽기 · 검색 · 초안 · 승인 후 답장 발송";
pub const GMAIL_READ_ONLY_CAPABILITY_LABEL: &str = "읽기 · 검색 · 초안 (발송 권한 없음)";
pub const GMAIL_APPROVAL_LOCK_LABEL: &str = "보내기 전 승인 묻기";
pub const IMAP_CAPABILITY_LABEL: &str = "읽기 전용 · SMTP 발송 미지원";
pub const THREADS_CAPABILITY_LABEL: &str = "승인 후 게시";
pub const THREADS_READ_ONLY_CAPABILITY_LABEL: &str = "기본 프로필 읽기 전용 (게시 권한 없음)";
pub const MCP_SCOPE_ALL_ALLOWED_LABEL: &str = "모든 허용된 봇";
pub const MCP_SCOPE_SELECTED_ONLY_LABEL: &str = "선택한 봇만";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ConnectionsHubTab {
    #[default]
    Mcp,
    Channels,
    ExternalBots,
}

impl ConnectionsHubTab {
    pub const ALL: [Self; 3] = [Self::Mcp, Self::Channels, Self::ExternalBots];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Mcp => "도구 MCP",
            Self::Channels => "메신저·이메일 채널",
            Self::ExternalBots => "외부 봇 연결",
        }
    }

    pub const fn subtitle(self) -> &'static str {
        match self {
            Self::Mcp => "봇이 사용할 MCP 도구를 설치하고 적용 범위를 관리합니다.",
            Self::Channels => "메신저·이메일·소셜 계정 연결과 승인 정책을 관리합니다.",
            Self::ExternalBots => "외부 봇은 읽기 전용으로 참여하며 도구를 실행할 수 없습니다.",
        }
    }

    pub const fn id(self) -> &'static str {
        match self {
            Self::Mcp => "connections-hub-tab-mcp",
            Self::Channels => "connections-hub-tab-channels",
            Self::ExternalBots => "connections-hub-tab-external-bots",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpBotScope {
    AllAllowedBots,
    SelectedBotsOnly(usize),
}

impl McpBotScope {
    pub fn from_target_bot_ids(target_bot_ids: &[String]) -> Self {
        if target_bot_ids.is_empty() {
            Self::AllAllowedBots
        } else {
            Self::SelectedBotsOnly(target_bot_ids.len())
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::AllAllowedBots => MCP_SCOPE_ALL_ALLOWED_LABEL,
            Self::SelectedBotsOnly(_) => MCP_SCOPE_SELECTED_ONLY_LABEL,
        }
    }

    pub fn detail(self) -> String {
        match self {
            Self::AllAllowedBots => {
                "선택한 봇이 없으면 모든 허용된 봇에 이 도구가 적용됩니다.".to_string()
            }
            Self::SelectedBotsOnly(count) => {
                format!("선택한 봇 {count}개에만 이 도구가 적용됩니다.")
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExternalBotCatalogEntry {
    pub id: &'static str,
    pub name: &'static str,
    pub status_label: &'static str,
    pub status_tone: StatusTone,
    pub summary: &'static str,
    pub detail: &'static str,
}

pub const EXTERNAL_BOT_CATALOG: [ExternalBotCatalogEntry; 2] = [
    ExternalBotCatalogEntry {
        id: "muse-bot",
        name: "뮤즈봇 (muse.ai)",
        status_label: "준비 중",
        status_tone: StatusTone::Idle,
        summary: "읽기 전용 · 도구 실행 꺼짐 상태로 허용된 대화방에 참여합니다.",
        detail: "외부 봇 서버 연동이 열리면 1회용 참여 키와 계정 연결 흐름을 활성화할 수 있습니다.",
    },
    ExternalBotCatalogEntry {
        id: "pickle-bot",
        name: "피클 (Pickle)",
        status_label: "준비 중",
        status_tone: StatusTone::Idle,
        summary: "외부 봇 연결 규격이 열리면 같은 읽기 전용 보호 규칙으로 연결됩니다.",
        detail: "현재는 전용 어댑터 연동을 준비하고 있습니다.",
    },
];

pub fn gmail_scopes_allow_send(scopes: &[String]) -> bool {
    scopes.iter().any(|raw| {
        matches!(
            raw.trim().to_ascii_lowercase().as_str(),
            "https://mail.google.com/"
                | "https://mail.google.com"
                | "https://www.googleapis.com/auth/gmail.send"
                | "https://www.googleapis.com/auth/gmail.compose"
                | "https://www.googleapis.com/auth/gmail.modify"
        )
    })
}

pub fn threads_scopes_allow_send(scopes: &[String]) -> bool {
    scopes
        .iter()
        .any(|raw| raw.trim().to_ascii_lowercase().as_str() == "threads_content_publish")
}

pub const fn channel_capability_label(kind: ExternalConnectorKind) -> Option<&'static str> {
    match kind {
        ExternalConnectorKind::Gmail => Some(GMAIL_CAPABILITY_LABEL),
        ExternalConnectorKind::ImapSmtp => Some(IMAP_CAPABILITY_LABEL),
        ExternalConnectorKind::Threads => Some(THREADS_CAPABILITY_LABEL),
        _ => None,
    }
}

pub fn connector_capability_label(connector: &ExternalConnectorStatus) -> Option<&'static str> {
    match connector.kind {
        ExternalConnectorKind::Gmail => Some(if gmail_scopes_allow_send(&connector.scopes) {
            GMAIL_CAPABILITY_LABEL
        } else {
            GMAIL_READ_ONLY_CAPABILITY_LABEL
        }),
        ExternalConnectorKind::Threads => Some(if threads_scopes_allow_send(&connector.scopes) {
            THREADS_CAPABILITY_LABEL
        } else {
            THREADS_READ_ONLY_CAPABILITY_LABEL
        }),
        kind => channel_capability_label(kind),
    }
}

pub const fn supports_outbound_send(kind: ExternalConnectorKind) -> bool {
    !matches!(kind, ExternalConnectorKind::ImapSmtp)
}

pub fn connector_supports_outbound_send(connector: &ExternalConnectorStatus) -> bool {
    match connector.kind {
        ExternalConnectorKind::Gmail => gmail_scopes_allow_send(&connector.scopes),
        ExternalConnectorKind::Threads => threads_scopes_allow_send(&connector.scopes),
        kind => supports_outbound_send(kind),
    }
}

pub fn is_tab_activation_key(key: &str) -> bool {
    matches!(key, "enter" | "space")
}

pub fn render_connections_hub_header(
    active: ConnectionsHubTab,
    tab_focus: &[FocusHandle; 3],
    palette: &'static ThemePalette,
    on_select: impl Fn(ConnectionsHubTab, &mut Window, &mut App) + Clone + 'static,
) -> Div {
    let mut tab_strip = div()
        .w_full()
        .flex_shrink_0()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(space::S1U))
        .border_b_1()
        .border_color(rgba(palette.line));

    for (idx, tab) in ConnectionsHubTab::ALL.into_iter().enumerate() {
        let selected = tab == active;
        let on_select_click = on_select.clone();
        let on_select_key = on_select.clone();
        let button: Stateful<Div> = div()
            .id(SharedString::from(tab.id()))
            .tab_index(0)
            .track_focus(&tab_focus[idx])
            .flex_shrink_0()
            .px(px(space::S3U))
            .py(px(space::S2U))
            .border_b(px(border::THICK))
            .border_color(if selected {
                Hsla::from(rgb(palette.fg))
            } else {
                Hsla::transparent_black()
            })
            .focus(|s| s.bg(rgb(palette.s2)).border_color(rgb(palette.ring)))
            .text_size(px(type_scale::UI))
            .line_height(px(type_scale::LH_UI))
            .font_weight(if selected {
                FontWeight::SEMIBOLD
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
            .when(!selected, |d| d.hover(|s| s.text_color(rgb(palette.fg2))))
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                if !event.is_held && is_tab_activation_key(&event.keystroke.key) {
                    on_select_key(tab, window, cx);
                    cx.stop_propagation();
                }
            })
            .on_click(move |_, window, cx| on_select_click(tab, window, cx))
            .child(tab.label());
        tab_strip = tab_strip.child(button);
    }

    div()
        .w_full()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap(px(space::S2U))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(space::S0_5U))
                .child(
                    div()
                        .text_size(px(type_scale::H2))
                        .line_height(px(type_scale::LH_H2))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.text_primary))
                        .child("연결"),
                )
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(palette.text_tertiary))
                        .child(active.subtitle()),
                ),
        )
        .child(tab_strip)
}

pub fn render_external_bots_tab(palette: &'static ThemePalette) -> Stateful<Div> {
    let mut cards = div()
        .w_full()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap(px(space::S3U));

    for entry in EXTERNAL_BOT_CATALOG {
        cards = cards.child(
            div()
                .id(SharedString::from(format!("external-bot-{}", entry.id)))
                .w_full()
                .flex_shrink_0()
                .p(px(space::S4U))
                .rounded(px(radius::XL))
                .bg(rgb(palette.s1))
                .border_1()
                .border_color(rgba(palette.line))
                .flex()
                .flex_col()
                .gap(px(space::S1_5U))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S2U))
                        .child(
                            div()
                                .text_size(px(type_scale::BODY))
                                .line_height(px(type_scale::LH_BODY))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg))
                                .child(entry.name),
                        )
                        .child(status_pill(
                            palette,
                            "●",
                            entry.status_label,
                            entry.status_tone,
                        )),
                )
                .child(
                    div()
                        .text_size(px(type_scale::UI))
                        .line_height(px(type_scale::LH_UI))
                        .text_color(rgb(palette.fg2))
                        .child(entry.summary),
                )
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(palette.fg3))
                        .child(entry.detail),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(space::S1_5U))
                        .pt(px(space::S0_5U))
                        .child(status_pill(
                            palette,
                            "●",
                            EXTERNAL_BOT_SECURITY_CONTRACT,
                            StatusTone::Idle,
                        )),
                ),
        );
    }

    div()
        .id("connections-external-bots-tab")
        .w_full()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap(px(space::S4U))
        .child(
            div()
                .w_full()
                .flex_shrink_0()
                .p(px(space::S4U))
                .rounded(px(radius::XL))
                .bg(rgb(palette.sunk))
                .border_1()
                .border_color(rgba(palette.line))
                .flex()
                .flex_col()
                .gap(px(space::S1_5U))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S2U))
                        .child(
                            div()
                                .text_size(px(type_scale::BODY))
                                .line_height(px(type_scale::LH_BODY))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg))
                                .child("보안 원칙"),
                        )
                        .child(status_pill(
                            palette,
                            "●",
                            EXTERNAL_BOT_SECURITY_CONTRACT,
                            StatusTone::Idle,
                        )),
                )
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(palette.fg2))
                        .child(
                            "외부 봇은 허용된 대화 내용만 읽고 답합니다. 파일 수정이나 도구 실행은 기본으로 꺼져 있으며 언제든 연결을 끊을 수 있습니다.",
                        ),
                ),
        )
        .child(cards)
}

#[cfg(test)]
mod tests {
    use desk_protocol::{ConnectorTransportMode, ExternalConnectorState};

    use super::*;

    fn status_with_scopes(kind: ExternalConnectorKind, scopes: &[&str]) -> ExternalConnectorStatus {
        ExternalConnectorStatus {
            id: format!("{kind:?}"),
            kind,
            label: "계정".to_string(),
            transport_mode: kind.default_transport(),
            state: ExternalConnectorState::Connected,
            has_credentials: true,
            credential_fingerprint: None,
            account_label: None,
            scopes: scopes.iter().map(|s| s.to_string()).collect(),
            allowlist: Default::default(),
            auto_receive: None,
            polling_active: None,
            bound_bot_count: 0,
            last_inbound_at: None,
            last_outbound_at: None,
            last_error: None,
            updated_at: String::new(),
        }
    }

    #[test]
    fn connections_hub_tabs_have_distinct_ids_and_default_to_mcp() {
        assert_eq!(ConnectionsHubTab::default(), ConnectionsHubTab::Mcp);
        let ids: Vec<&str> = ConnectionsHubTab::ALL.into_iter().map(|t| t.id()).collect();
        assert_eq!(ids.len(), 3);
        assert_ne!(ids[0], ids[1]);
        assert_ne!(ids[1], ids[2]);
        assert_ne!(ids[0], ids[2]);
        assert!(is_tab_activation_key("enter"));
        assert!(is_tab_activation_key("space"));
        assert!(!is_tab_activation_key("escape"));
        assert!(!is_tab_activation_key("tab"));
    }

    #[test]
    fn mcp_bot_scope_distinguishes_all_allowed_and_selected_only() {
        let all = McpBotScope::from_target_bot_ids(&[]);
        assert_eq!(all, McpBotScope::AllAllowedBots);
        assert!(all.detail().contains("모든 허용된 봇"));

        let ids = vec!["bot-a".to_string(), "bot-b".to_string()];
        let selected = McpBotScope::from_target_bot_ids(&ids);
        assert_eq!(selected, McpBotScope::SelectedBotsOnly(2));
        assert!(selected.detail().contains("2개"));
    }

    #[test]
    fn supports_outbound_send_allows_threads_and_blocks_imap() {
        assert!(supports_outbound_send(ExternalConnectorKind::Gmail));
        assert!(supports_outbound_send(ExternalConnectorKind::Threads));
        assert!(supports_outbound_send(ExternalConnectorKind::Slack));
        assert!(!supports_outbound_send(ExternalConnectorKind::ImapSmtp));
        assert_eq!(
            channel_capability_label(ExternalConnectorKind::Threads),
            Some("승인 후 게시")
        );
        assert_ne!(
            channel_capability_label(ExternalConnectorKind::Threads),
            Some("초안 전용")
        );
    }

    #[test]
    fn gmail_send_capability_requires_exact_normalized_send_scope() {
        let empty = status_with_scopes(ExternalConnectorKind::Gmail, &[]);
        assert!(!connector_supports_outbound_send(&empty));
        assert_eq!(
            connector_capability_label(&empty),
            Some(GMAIL_READ_ONLY_CAPABILITY_LABEL)
        );

        let read_only = status_with_scopes(
            ExternalConnectorKind::Gmail,
            &["https://www.googleapis.com/auth/gmail.readonly"],
        );
        assert!(!connector_supports_outbound_send(&read_only));

        let spoofed = status_with_scopes(
            ExternalConnectorKind::Gmail,
            &["https://www.googleapis.com/auth/gmail.send.extra"],
        );
        assert!(!connector_supports_outbound_send(&spoofed));

        for scope in [
            "https://mail.google.com/",
            "https://mail.google.com",
            "https://www.googleapis.com/auth/gmail.send",
            "https://www.googleapis.com/auth/gmail.compose",
            "https://www.googleapis.com/auth/gmail.modify",
            "  HTTPS://WWW.GOOGLEAPIS.COM/AUTH/GMAIL.SEND  ",
        ] {
            let conn = status_with_scopes(ExternalConnectorKind::Gmail, &[scope]);
            assert!(
                connector_supports_outbound_send(&conn),
                "expected send scope for {scope}"
            );
            assert_eq!(
                connector_capability_label(&conn),
                Some(GMAIL_CAPABILITY_LABEL)
            );
        }

        let imap = status_with_scopes(ExternalConnectorKind::ImapSmtp, &[]);
        assert!(!connector_supports_outbound_send(&imap));
    }

    #[test]
    fn threads_send_capability_requires_exact_normalized_publish_scope() {
        let empty = status_with_scopes(ExternalConnectorKind::Threads, &[]);
        assert!(!connector_supports_outbound_send(&empty));
        assert_eq!(
            connector_capability_label(&empty),
            Some(THREADS_READ_ONLY_CAPABILITY_LABEL)
        );
        assert_eq!(empty.transport_mode, ConnectorTransportMode::OauthRest);

        let basic_only = status_with_scopes(ExternalConnectorKind::Threads, &["threads_basic"]);
        assert!(!connector_supports_outbound_send(&basic_only));
        assert_eq!(
            connector_capability_label(&basic_only),
            Some(THREADS_READ_ONLY_CAPABILITY_LABEL)
        );

        let spoofed = status_with_scopes(
            ExternalConnectorKind::Threads,
            &["threads_content_publish.extra"],
        );
        assert!(!connector_supports_outbound_send(&spoofed));

        for scopes in [
            vec!["threads_content_publish"],
            vec!["  THREADS_CONTENT_PUBLISH  "],
            vec!["threads_basic", "threads_content_publish"],
        ] {
            let conn = status_with_scopes(ExternalConnectorKind::Threads, &scopes);
            assert!(
                connector_supports_outbound_send(&conn),
                "expected publish scope for {scopes:?}"
            );
            assert_eq!(
                connector_capability_label(&conn),
                Some(THREADS_CAPABILITY_LABEL)
            );
        }
    }
}
