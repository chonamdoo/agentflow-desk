use std::rc::Rc;

use desk_protocol::{CapabilityId, ChannelIngressResponse};
use gpui::{
    App, ClipboardItem, Context, FontWeight, IntoElement, ParentElement, Styled, Window, div,
    prelude::*, px, rgb, rgba,
};
use serde_json::Value;

use super::{ChannelsOpsView, render_small_pill};
use crate::theme::{
    MONO_FONT_FAMILY, StatusTone, ThemePalette, card_surface, space, status_pill, type_scale,
};
use crate::ui_components::render_wrap_row_between_fit;

pub(crate) type FindConnectors = Rc<dyn Fn(&mut Window, &mut App)>;

const SIGNING_KEYS: [&str; 3] = ["webhookSecret", "signingSecret", "appSecret"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Receives {
    Yes,
    Paused,
    NoSigningSecret,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct WebhookPath {
    provider: String,
    path: String,
    receives: Receives,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WebhookAddress {
    pub(crate) provider: String,
    path: String,
    receives: Receives,
    pub(crate) url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct WebhookIngress {
    paths: Vec<WebhookPath>,
    signature: String,
    limits: String,
}

const NEEDS_BOTH: &str = "Desk 서버의 주소예요. 요청에 서명과 Desk 토큰이 모두 있어야 받아요.";

#[derive(Debug, Clone, PartialEq, Eq)]
enum WebhookState {
    Loading,
    Unreadable,
    Unregistered,
    Ready(WebhookIngress),
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value
        .get(key)?
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn read_webhook(ingress: Option<&ChannelIngressResponse>, loading: bool) -> WebhookState {
    let Some(response) = ingress else {
        return if loading {
            WebhookState::Loading
        } else {
            WebhookState::Unreadable
        };
    };
    response
        .webhook_ingress
        .as_ref()
        .and_then(|value| parse_webhook(value, &response.channels))
        .unwrap_or(WebhookState::Unreadable)
}

fn receives(channels: &[Value], provider: &str) -> Receives {
    let (paused, running): (Vec<&Value>, Vec<&Value>) = channels
        .iter()
        .filter(|channel| text(channel, "kind") == Some(provider))
        .partition(|channel| text(channel, "state") == Some("paused"));
    if running.is_empty() && !paused.is_empty() {
        return Receives::Paused;
    }
    let signed = running.iter().any(|channel| {
        channel
            .get("configuredSecretKeys")
            .and_then(Value::as_array)
            .is_some_and(|keys| {
                keys.iter()
                    .filter_map(Value::as_str)
                    .any(|key| SIGNING_KEYS.contains(&key))
            })
    });
    if signed {
        Receives::Yes
    } else {
        Receives::NoSigningSecret
    }
}

fn parse_webhook(value: &Value, channels: &[Value]) -> Option<WebhookState> {
    if !value.get("configured")?.as_bool()? {
        return Some(WebhookState::Unregistered);
    }
    let base = text(value, "endpointBasePath")?.trim_end_matches('/');
    let mut paths: Vec<WebhookPath> = Vec::new();
    for provider in value
        .get("configuredProviders")?
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|provider| !provider.is_empty())
    {
        if paths.iter().all(|path| path.provider != provider) {
            paths.push(WebhookPath {
                provider: provider.to_string(),
                path: format!("{base}/{provider}"),
                receives: receives(channels, provider),
            });
        }
    }
    if paths.is_empty() {
        return None;
    }
    Some(WebhookState::Ready(WebhookIngress {
        paths,
        signature: format!(
            "{} · {}",
            text(value, "signatureHeader")?,
            text(value, "signatureAlgorithm")?
        ),
        limits: format!(
            "{}KB · {}초",
            value.get("maxBodyBytes")?.as_u64()? / 1024,
            value.get("maxReplaySkewSeconds")?.as_u64()?
        ),
    }))
}

impl ChannelsOpsView {
    pub(crate) fn set_find_connectors(&mut self, find: FindConnectors) {
        self.find_connectors = Some(find);
    }

    pub(crate) fn webhook_addresses(&self) -> Vec<WebhookAddress> {
        let WebhookState::Ready(webhook) = read_webhook(self.ingress.as_ref(), self.loading) else {
            return Vec::new();
        };
        let client = self.current_client().ok();
        webhook
            .paths
            .into_iter()
            .map(|entry| WebhookAddress {
                url: client
                    .as_ref()
                    .filter(|_| entry.receives == Receives::Yes)
                    .and_then(|client| client.config().http_url(&entry.path).ok())
                    .map(|url| url.to_string()),
                provider: entry.provider,
                path: entry.path,
                receives: entry.receives,
            })
            .collect()
    }

    pub(super) fn render_webhook_card(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        if !self.is_capability_available(CapabilityId::ChannelsWebhookBotWake) {
            return None;
        }
        let state = read_webhook(self.ingress.as_ref(), self.loading);
        let (glyph, label, tone) = match &state {
            WebhookState::Loading => ("●", "확인 중", StatusTone::Idle),
            WebhookState::Unreadable => ("●", "확인 필요", StatusTone::Idle),
            WebhookState::Unregistered => ("●", "등록 안 됨", StatusTone::Idle),
            WebhookState::Ready(webhook)
                if webhook
                    .paths
                    .iter()
                    .any(|path| path.receives == Receives::Yes) =>
            {
                ("✓", "등록됨", StatusTone::Done)
            }
            WebhookState::Ready(_) => ("●", "받을 수 없음", StatusTone::Idle),
        };
        let card = card_surface(palette)
            .w_full()
            .p(px(space::S4U))
            .flex()
            .flex_col()
            .gap(px(space::S2_5U))
            .child(
                render_wrap_row_between_fit()
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T13_5))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(palette.fg))
                            .child("웹훅 주소와 서명"),
                    )
                    .child(status_pill(palette, glyph, label, tone)),
            );
        Some(match state {
            WebhookState::Loading => card.child(note(palette, "웹훅 정보를 불러오는 중입니다.")),
            WebhookState::Unreadable => card.child(note(
                palette,
                "웹훅 정보를 불러오지 못했습니다. 새로고침해 주세요.",
            )),
            WebhookState::Unregistered => {
                let find = self.find_connectors.clone();
                card.child(
                    render_wrap_row_between_fit()
                        .child(note(palette, "등록된 웹훅이 없습니다."))
                        .when_some(find, |row, find| {
                            row.child(render_small_pill(
                                "webhook-find-connectors",
                                "연결 찾기",
                                true,
                                palette,
                                move |_, window, cx| find(window, cx),
                            ))
                        }),
                )
            }
            WebhookState::Ready(webhook) => {
                let addresses = self.webhook_addresses();
                let receiving = addresses
                    .iter()
                    .any(|address| address.receives == Receives::Yes);
                let mut card = card.when(receiving, |card| card.child(note(palette, NEEDS_BOTH)));
                for (ix, address) in addresses.into_iter().enumerate() {
                    let label = format!("주소 · {}", address.provider);
                    let shown = match address.receives {
                        Receives::Yes => address.url.clone().unwrap_or(address.path),
                        Receives::Paused => "멈춘 연결이라 받지 않습니다.".to_string(),
                        Receives::NoSigningSecret => {
                            "서명 비밀 값이 없어 받지 못합니다.".to_string()
                        }
                    };
                    let line = row(palette, label, shown).when_some(address.url, |line, url| {
                        line.child(render_small_pill(
                            ("webhook-copy", ix),
                            "복사",
                            true,
                            palette,
                            cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(url.clone()));
                                this.error_message = None;
                                this.status_banner = Some("웹훅 주소를 복사했습니다.".to_string());
                                cx.notify();
                            }),
                        ))
                    });
                    card = card.child(line);
                }
                card.child(row(palette, "서명 방식".to_string(), webhook.signature))
                    .child(row(palette, "받는 한도".to_string(), webhook.limits))
            }
        })
    }
}

fn note(palette: &'static ThemePalette, message: &'static str) -> impl IntoElement {
    div()
        .text_size(px(type_scale::legacy::T12))
        .text_color(rgb(palette.fg3))
        .child(message)
}

fn row(palette: &'static ThemePalette, label: String, value: String) -> gpui::Div {
    div()
        .w_full()
        .pt(px(space::S2U))
        .border_t_1()
        .border_color(rgba(palette.line))
        .flex()
        .items_center()
        .gap(px(space::S2_5U))
        .child(
            div()
                .flex_shrink_0()
                .text_size(px(type_scale::legacy::T12))
                .text_color(rgb(palette.fg3))
                .whitespace_nowrap()
                .child(label),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .font_family(MONO_FONT_FAMILY)
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg2))
                .truncate()
                .child(value),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ingress(webhook: Value) -> ChannelIngressResponse {
        ChannelIngressResponse {
            ok: true,
            webhook_ingress: Some(webhook),
            ..Default::default()
        }
    }

    fn channel(kind: &str, state: &str, keys: &[&str]) -> Value {
        json!({ "kind": kind, "state": state, "configuredSecretKeys": keys })
    }

    fn answers(providers: &[&str], channels: Vec<Value>) -> Vec<(String, Receives)> {
        let response = ChannelIngressResponse {
            channels,
            ..ingress(registered(providers))
        };
        let WebhookState::Ready(webhook) = read_webhook(Some(&response), false) else {
            return Vec::new();
        };
        webhook
            .paths
            .into_iter()
            .map(|path| (path.provider, path.receives))
            .collect()
    }

    fn registered(providers: &[&str]) -> Value {
        json!({
            "configured": true,
            "endpointBasePath": "/api/webhooks",
            "configuredProviders": providers,
            "signatureHeader": "x-agentflow-signature",
            "signatureAlgorithm": "hmac-sha256",
            "maxBodyBytes": 262_144,
            "maxReplaySkewSeconds": 300
        })
    }

    #[test]
    fn every_registered_provider_gets_its_own_address() {
        let response = ChannelIngressResponse {
            channels: vec![
                channel("slack", "active", &["botToken", "signingSecret"]),
                channel("provider-not-seen-before", "active", &["webhookSecret"]),
            ],
            ..ingress(registered(&["slack", "provider-not-seen-before"]))
        };
        let state = read_webhook(Some(&response), false);
        let path = |provider: &str| WebhookPath {
            provider: provider.into(),
            path: format!("/api/webhooks/{provider}"),
            receives: Receives::Yes,
        };
        assert_eq!(
            state,
            WebhookState::Ready(WebhookIngress {
                paths: vec![path("slack"), path("provider-not-seen-before")],
                signature: "x-agentflow-signature · hmac-sha256".into(),
                limits: "256KB · 300초".into(),
            })
        );
    }

    #[test]
    fn a_connection_the_server_would_refuse_is_not_called_registered() {
        let kind = "provider-not-seen-before";
        for (channels, expected) in [
            (
                vec![channel(kind, "active", &["botToken", "appToken"])],
                Receives::NoSigningSecret,
            ),
            (
                vec![channel(kind, "paused", &["webhookSecret"])],
                Receives::Paused,
            ),
            (
                vec![
                    channel(kind, "paused", &["webhookSecret"]),
                    channel(kind, "active", &["botToken"]),
                ],
                Receives::NoSigningSecret,
            ),
            (
                vec![
                    channel(kind, "active", &["botToken"]),
                    channel(kind, "active", &["appSecret"]),
                ],
                Receives::Yes,
            ),
            (Vec::new(), Receives::NoSigningSecret),
        ] {
            assert_eq!(answers(&[kind], channels), vec![(kind.into(), expected)]);
        }
    }

    #[test]
    fn two_connections_of_one_kind_share_one_address() {
        let channels = vec![
            channel("slack", "active", &["signingSecret"]),
            channel("slack", "active", &["botToken"]),
        ];
        assert_eq!(
            answers(&["slack", "slack"], channels),
            vec![("slack".into(), Receives::Yes)]
        );
    }

    #[test]
    fn waiting_for_the_first_answer_is_not_a_failure() {
        assert_eq!(read_webhook(None, true), WebhookState::Loading);
        assert_eq!(read_webhook(None, false), WebhookState::Unreadable);
        assert_eq!(
            read_webhook(Some(&ingress(json!({ "configured": false }))), true),
            WebhookState::Unregistered
        );
    }

    #[test]
    fn a_secret_in_the_answer_never_reaches_the_card() {
        let mut webhook = registered(&["slack"]);
        for key in ["webhookSecret", "signingSecret", "appSecret"] {
            webhook[key] = json!("synthetic-value");
        }
        let response = ChannelIngressResponse {
            channels: vec![json!({
                "kind": "slack",
                "configuredSecretKeys": ["signingSecret"],
                "signingSecret": "synthetic-value"
            })],
            ..ingress(webhook)
        };
        let state = read_webhook(Some(&response), false);
        assert!(matches!(state, WebhookState::Ready(_)));
        assert!(!format!("{state:?}").contains("synthetic-value"));
    }

    #[test]
    fn nothing_registered_differs_from_an_unreadable_answer() {
        assert_eq!(
            read_webhook(Some(&ingress(json!({ "configured": false }))), false),
            WebhookState::Unregistered
        );
        for unreadable in [
            None,
            Some(ChannelIngressResponse::default()),
            Some(ingress(json!({}))),
            Some(ingress(registered(&[]))),
            Some(ingress(registered(&["  "]))),
        ] {
            assert_eq!(
                read_webhook(unreadable.as_ref(), false),
                WebhookState::Unreadable
            );
        }
    }
}
