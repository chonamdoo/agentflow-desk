use crate::theme::dim;
use crate::ui_components::render_fill_row;
use desk_protocol::ProviderFailoverEvent;
use gpui::{
    FontWeight, Hsla, InteractiveElement, ParentElement, Stateful, Styled, div, prelude::*, px,
    rgb, rgba,
};

use crate::icons::{IconName, icon_svg};
use crate::theme::{StatusTone, ThemePalette, radius, space, type_scale};
use crate::ui_components::HoverPausableTimer;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailoverToastState {
    pub event: ProviderFailoverEvent,
    pub title: String,
    pub detail: String,
    pub tone: StatusTone,
    pub timer: HoverPausableTimer,
}

fn format_local_reset_suffix(resets_at: Option<&str>) -> Option<String> {
    let raw = resets_at.map(str::trim).filter(|s| !s.is_empty())?;
    crate::ui_components::quota_reset_label(raw, None)
}

pub fn format_failover_timeline_line(event: &ProviderFailoverEvent) -> Option<String> {
    let from_name = event.from.display_label();
    if event.reason == "all_exhausted" || event.to.is_none() {
        let reset_suffix = format_local_reset_suffix(event.resets_at.as_deref())
            .map(|r| format!(" · 초기화 예상 {r}"))
            .unwrap_or_default();
        return Some(format!(
            "{from_name} 한도 도달 · 전환 가능한 계정 없음{reset_suffix}"
        ));
    }
    let to = event.to.as_ref()?;
    let to_name = to.display_label();
    let line = match event.reason.as_str() {
        "usage_limit_reached" | "usage_limit_reached_next_turn_reseed" => {
            format!("{from_name} 한도 도달 → {to_name}로 이어서 실행")
        }
        "proactive_threshold" => {
            format!("{from_name} 잔여 한도 기준 도달 → {to_name}로 선제 전환")
        }
        "account_unavailable_fallback" => {
            format!("{from_name} 사용 불가 → {to_name}로 이어서 실행")
        }
        "reseed_target_revalidated" => {
            format!("{from_name} 재검증 전환 → {to_name}로 이어서 실행")
        }
        _ => format!("{from_name} → {to_name}로 계정 전환"),
    };
    Some(line)
}

impl FailoverToastState {
    pub fn from_event(event: ProviderFailoverEvent, now_ms: u64) -> Self {
        let from_name = event.from.display_label();
        let local_reset = format_local_reset_suffix(event.resets_at.as_deref());

        let (title, detail, tone) = if event.reason == "all_exhausted" || event.to.is_none() {
            let reset_part = local_reset
                .map(|r| format!(" · 초기화 예상 {r}"))
                .unwrap_or_default();
            (
                "사용량 한도 도달 · 대체 계정 모두 소진됨".to_string(),
                format!(
                    "{from_name} 한도에 도달했으며 전환 가능한 다른 계정이 없습니다{reset_part}"
                ),
                StatusTone::Needs,
            )
        } else if let Some(to) = &event.to {
            let to_name = to.display_label();
            let reset_part = local_reset
                .map(|r| format!(" (초기화: {r})"))
                .unwrap_or_default();
            let toast_title = match event.reason.as_str() {
                "usage_limit_reached" | "usage_limit_reached_next_turn_reseed" | "usage_limit" => {
                    "사용량 한도로 자동 전환됨"
                }
                "proactive_threshold" => "잔여 한도 기준으로 선제 전환됨",
                "account_unavailable_fallback" => "사용 불가 계정에서 자동 전환됨",
                "reseed_target_revalidated" => "계정 재검증 후 전환됨",
                _ => "계정 전환됨",
            };
            (
                toast_title.to_string(),
                format!("{from_name} → {to_name}{reset_part}"),
                StatusTone::Running,
            )
        } else {
            (
                "사용량 한도로 자동 전환됨".to_string(),
                from_name.to_string(),
                StatusTone::Running,
            )
        };

        Self {
            event,
            title,
            detail,
            tone,
            timer: HoverPausableTimer::new(now_ms, 9_000),
        }
    }

    pub fn set_hovered(&mut self, hovered: bool, now_ms: u64) {
        self.timer.set_hovered(hovered, now_ms);
    }

    pub fn advance(&mut self, now_ms: u64) {
        self.timer.advance(now_ms);
    }

    pub fn is_expired(&self, now_ms: u64) -> bool {
        self.timer.is_expired(now_ms)
    }
}

pub fn render_failover_toast(
    toast: &FailoverToastState,
    palette: &'static ThemePalette,
    on_open_settings: impl Fn() + 'static,
    on_dismiss: impl Fn() + 'static,
    on_hover: impl Fn(bool, &mut gpui::App) + 'static,
) -> Stateful<gpui::Div> {
    let tone_hex = palette.tone_hex(toast.tone);
    div()
        .id("provider-failover-toast")
        .relative()
        .w(px(dim::legacy::D360))
        .rounded(px(radius::LG))
        .bg(rgb(palette.s3))
        .border_1()
        .border_color(rgba(palette.line2))
        .shadow(palette.lift_3())
        .p(px(space::S3_5U))
        .on_hover(move |hovered, _, cx| on_hover(*hovered, cx))
        .flex()
        .flex_col()
        .gap(px(space::S2U))
        .child(
            div()
                .flex()
                .items_start()
                .justify_between()
                .gap(px(space::S2_5U))
                .child(
                    render_fill_row()
                        .child(icon_svg(IconName::Alert, 15.0, Hsla::from(rgb(tone_hex))))
                        .child(
                            div()
                                .text_size(px(type_scale::UI))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg))
                                .child(toast.title.clone()),
                        ),
                )
                .child(
                    div()
                        .id("failover-toast-dismiss")
                        .px(px(space::S1_5U))
                        .py(px(space::S0_5U))
                        .rounded(px(radius::SM))
                        .hover(|s| s.bg(rgb(palette.s2)))
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .cursor_pointer()
                        .on_click(move |_, _, _| on_dismiss())
                        .child("✕"),
                ),
        )
        .child(
            div()
                .text_size(px(type_scale::legacy::T11_5))
                .text_color(rgb(palette.fg2))
                .child(toast.detail.clone()),
        )
        .child(
            div()
                .flex()
                .items_center()
                .justify_end()
                .gap(px(space::S2U))
                .child(
                    div()
                        .id("failover-toast-settings")
                        .px(px(space::S2_5U))
                        .py(px(space::S1U))
                        .rounded(px(radius::MD))
                        .bg(rgb(palette.s2))
                        .hover(|s| s.bg(rgb(palette.s1)))
                        .border_1()
                        .border_color(rgba(palette.line2))
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.fg))
                        .cursor_pointer()
                        .on_click(move |_, _, _| on_open_settings())
                        .child("계정 · 전환 설정"),
                ),
        )
}

#[cfg(test)]
mod tests {
    use desk_protocol::ProviderFailoverEndpoint;

    use super::*;

    #[test]
    fn formats_failover_and_exhausted_toasts() {
        let switched = FailoverToastState::from_event(
            ProviderFailoverEvent {
                scope: "bot".to_string(),
                reason: "usage_limit".to_string(),
                from: ProviderFailoverEndpoint {
                    provider: "claude".to_string(),
                    account_id: Some("a1".to_string()),
                    account_label: Some("Claude 개인".to_string()),
                    model: None,
                },
                to: Some(ProviderFailoverEndpoint {
                    provider: "claude".to_string(),
                    account_id: Some("a2".to_string()),
                    account_label: Some("Claude 회사".to_string()),
                    model: None,
                }),
                resets_at: Some("2026-11-27T02:00:00Z".to_string()),
                target_id: "bot:main".to_string(),
                project_id: None,
            },
            1_000,
        );
        assert_eq!(switched.title, "사용량 한도로 자동 전환됨");
        assert!(switched.detail.contains("Claude 개인 → Claude 회사"));
        assert_eq!(switched.tone, StatusTone::Running);
        assert!(!switched.is_expired(5_000));
        assert!(switched.is_expired(10_500));

        let exhausted = FailoverToastState::from_event(
            ProviderFailoverEvent {
                scope: "session".to_string(),
                reason: "all_exhausted".to_string(),
                from: ProviderFailoverEndpoint {
                    provider: "codex".to_string(),
                    account_id: None,
                    account_label: None,
                    model: None,
                },
                to: None,
                resets_at: None,
                target_id: "s-1".to_string(),
                project_id: None,
            },
            2_000,
        );
        assert_eq!(exhausted.title, "사용량 한도 도달 · 대체 계정 모두 소진됨");
        assert_eq!(exhausted.tone, StatusTone::Needs);

        let mut hovered = switched;
        hovered.set_hovered(true, 4_000);
        hovered.advance(25_000);
        assert!(!hovered.is_expired(25_000));
        hovered.set_hovered(false, 25_000);
        assert!(!hovered.is_expired(29_000));
        assert!(hovered.is_expired(32_000));
    }

    #[test]
    fn format_failover_timeline_line_handles_all_reasons_fallbacks_and_local_reset() {
        let base = ProviderFailoverEvent {
            scope: "session".to_string(),
            reason: "usage_limit_reached".to_string(),
            from: ProviderFailoverEndpoint {
                provider: "claude".to_string(),
                account_id: Some("a1".to_string()),
                account_label: Some("계정 A".to_string()),
                model: None,
            },
            to: Some(ProviderFailoverEndpoint {
                provider: "claude".to_string(),
                account_id: Some("a2".to_string()),
                account_label: Some("계정 B".to_string()),
                model: None,
            }),
            resets_at: None,
            target_id: "sess-1".to_string(),
            project_id: None,
        };
        assert_eq!(
            format_failover_timeline_line(&base).as_deref(),
            Some("계정 A 한도 도달 → 계정 B로 이어서 실행")
        );

        let reseed = ProviderFailoverEvent {
            reason: "usage_limit_reached_next_turn_reseed".to_string(),
            ..base.clone()
        };
        assert_eq!(
            format_failover_timeline_line(&reseed).as_deref(),
            Some("계정 A 한도 도달 → 계정 B로 이어서 실행")
        );

        let proactive = ProviderFailoverEvent {
            reason: "proactive_threshold".to_string(),
            ..base.clone()
        };
        assert_eq!(
            format_failover_timeline_line(&proactive).as_deref(),
            Some("계정 A 잔여 한도 기준 도달 → 계정 B로 선제 전환")
        );
        assert_eq!(
            FailoverToastState::from_event(proactive, 1_000).title,
            "잔여 한도 기준으로 선제 전환됨"
        );

        let fallback_reason = ProviderFailoverEvent {
            reason: "account_unavailable_fallback".to_string(),
            ..base.clone()
        };
        assert_eq!(
            format_failover_timeline_line(&fallback_reason).as_deref(),
            Some("계정 A 사용 불가 → 계정 B로 이어서 실행")
        );
        assert_eq!(
            FailoverToastState::from_event(fallback_reason, 1_000).title,
            "사용 불가 계정에서 자동 전환됨"
        );

        let revalidated = ProviderFailoverEvent {
            reason: "reseed_target_revalidated".to_string(),
            ..base.clone()
        };
        assert_eq!(
            format_failover_timeline_line(&revalidated).as_deref(),
            Some("계정 A 재검증 전환 → 계정 B로 이어서 실행")
        );
        assert_eq!(
            FailoverToastState::from_event(revalidated, 1_000).title,
            "계정 재검증 후 전환됨"
        );

        let unknown = ProviderFailoverEvent {
            reason: "future_reason".to_string(),
            ..base.clone()
        };
        assert_eq!(
            format_failover_timeline_line(&unknown).as_deref(),
            Some("계정 A → 계정 B로 계정 전환")
        );
        assert_eq!(
            FailoverToastState::from_event(unknown, 1_000).title,
            "계정 전환됨"
        );

        let label_fallback = ProviderFailoverEvent {
            from: ProviderFailoverEndpoint {
                provider: "fourth_cli".to_string(),
                account_id: Some("id-a".to_string()),
                account_label: Some("  ".to_string()),
                model: None,
            },
            to: Some(ProviderFailoverEndpoint {
                provider: "fourth_cli".to_string(),
                account_id: None,
                account_label: None,
                model: None,
            }),
            ..base
        };
        assert_eq!(
            format_failover_timeline_line(&label_fallback).as_deref(),
            Some("id-a 한도 도달 → fourth_cli로 이어서 실행")
        );

        let rfc3339 = "2026-12-27T03:30:00Z";
        let expected_local = crate::ui_components::quota_reset_label(rfc3339, None).unwrap();
        let exhausted = ProviderFailoverEvent {
            reason: "all_exhausted".to_string(),
            to: None,
            resets_at: Some(rfc3339.to_string()),
            ..label_fallback
        };
        let line = format_failover_timeline_line(&exhausted).unwrap();
        assert!(line.contains("전환 가능한 계정 없음"), "{line}");
        assert!(line.contains(&expected_local), "{line}");
        assert!(!line.contains(rfc3339), "{line}");

        let exhausted_toast = FailoverToastState::from_event(exhausted, 1_000);
        assert!(exhausted_toast.detail.contains(&expected_local));
        assert!(!exhausted_toast.detail.contains(rfc3339));
    }
}
