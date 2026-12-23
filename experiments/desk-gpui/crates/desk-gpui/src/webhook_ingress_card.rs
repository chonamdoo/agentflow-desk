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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WebhookAddress {
    pub(crate) provider: String,
    path: String,
    pub(crate) url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct WebhookIngress {
    paths: Vec<(String, String)>,
    signature: String,
    limits: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum WebhookState {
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

fn read_webhook(ingress: Option<&ChannelIngressResponse>) -> WebhookState {
    ingress
        .and_then(|response| response.webhook_ingress.as_ref())
        .and_then(parse_webhook)
        .unwrap_or(WebhookState::Unreadable)
}

fn parse_webhook(value: &Value) -> Option<WebhookState> {
    if !value.get("configured")?.as_bool()? {
        return Some(WebhookState::Unregistered);
    }
    let base = text(value, "endpointBasePath")?.trim_end_matches('/');
    let paths: Vec<(String, String)> = value
        .get("configuredProviders")?
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .map(|provider| (provider.to_string(), format!("{base}/{provider}")))
        .collect();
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
        let WebhookState::Ready(webhook) = read_webhook(self.ingress.as_ref()) else {
            return Vec::new();
        };
        let client = self.current_client().ok();
        webhook
            .paths
            .into_iter()
            .map(|(provider, path)| WebhookAddress {
                url: client
                    .as_ref()
                    .and_then(|client| client.config().http_url(&path).ok())
                    .map(|url| url.to_string()),
                provider,
                path,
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
        let state = read_webhook(self.ingress.as_ref());
        let (glyph, label, tone) = match &state {
            WebhookState::Unreadable => ("●", "확인 필요", StatusTone::Idle),
            WebhookState::Unregistered => ("●", "등록 안 됨", StatusTone::Idle),
            WebhookState::Ready(_) => ("✓", "등록됨", StatusTone::Done),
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
                let mut card = card;
                for (ix, address) in self.webhook_addresses().into_iter().enumerate() {
                    let label = format!("주소 · {}", address.provider);
                    let shown = address.url.clone().unwrap_or(address.path);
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
        let state = read_webhook(Some(&ingress(registered(&[
            "slack",
            "provider-not-seen-before",
        ]))));
        assert_eq!(
            state,
            WebhookState::Ready(WebhookIngress {
                paths: vec![
                    ("slack".into(), "/api/webhooks/slack".into()),
                    (
                        "provider-not-seen-before".into(),
                        "/api/webhooks/provider-not-seen-before".into()
                    ),
                ],
                signature: "x-agentflow-signature · hmac-sha256".into(),
                limits: "256KB · 300초".into(),
            })
        );
    }

    #[test]
    fn a_secret_in_the_answer_never_reaches_the_card() {
        let mut webhook = registered(&["slack"]);
        for key in ["webhookSecret", "signingSecret", "appSecret"] {
            webhook[key] = json!("synthetic-value");
        }
        let state = read_webhook(Some(&ingress(webhook)));
        assert!(matches!(state, WebhookState::Ready(_)));
        assert!(!format!("{state:?}").contains("synthetic-value"));
    }

    #[test]
    fn nothing_registered_differs_from_an_unreadable_answer() {
        assert_eq!(
            read_webhook(Some(&ingress(json!({ "configured": false })))),
            WebhookState::Unregistered
        );
        for unreadable in [
            None,
            Some(ChannelIngressResponse::default()),
            Some(ingress(json!({}))),
            Some(ingress(registered(&[]))),
        ] {
            assert_eq!(read_webhook(unreadable.as_ref()), WebhookState::Unreadable);
        }
    }
}
