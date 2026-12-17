use super::{CenterMode, DeskApp, STATUS_BAR_HEIGHT_PX};
use crate::provider_accounts_view::{
    ProviderAccountsViewState, StatusBarQuotaMeter, StatusBarQuotaWindow,
};
use crate::theme::{ThemePalette, component_size, dim, radius, space, type_scale};
use crate::ui_components::{
    build_room_hint_tooltip, format_provider_display_name, quota_period_name, render_quota_meter,
    render_row_between, render_secondary_button, render_wrap_row_between_fit, usage_ring,
};
use desk_protocol::ProviderAccountAuthMode;
use gpui::{Context, Div, FontWeight, Window, div, prelude::*, px, rgb, rgba};
use std::sync::{Arc, LazyLock};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Selection {
    Provider(String),
    Overflow,
}

impl Selection {
    pub(super) fn selected<'a>(&self, groups: &'a [Service], visible: usize) -> &'a [Service] {
        match self {
            Self::Provider(id) => groups[..visible]
                .iter()
                .find(|g| &g.id == id)
                .map(std::slice::from_ref)
                .unwrap_or_default(),
            Self::Overflow => &groups[visible..],
        }
    }
}

pub(super) struct Service {
    id: String,
    title: String,
    pub(super) accounts: Vec<StatusBarQuotaMeter>,
    active: Option<String>,
    default: Option<String>,
}

fn primary(meter: &StatusBarQuotaMeter) -> Option<&StatusBarQuotaWindow> {
    if let Some(blocked) = meter.windows.iter().find(|w| w.is_limited) {
        return Some(blocked);
    }
    let mut readings = meter
        .windows
        .iter()
        .filter(|w| w.remaining_percent.is_some());
    readings
        .clone()
        .find(|w| quota_period_name(&w.window_id).0 == 1)
        .or_else(|| readings.next())
}

pub(super) fn groups(
    state: &ProviderAccountsViewState,
    meters: &mut Vec<StatusBarQuotaMeter>,
    active: Option<(&str, &str)>,
) -> Vec<Service> {
    let defaults = state.active_account_ids_by_provider();
    let mut result: Vec<Service> = Vec::new();
    meters.retain(|m| {
        let summary = state.summary_entry(m);
        if summary.is_none()
            && !state.accounts.iter().any(|a| {
                a.account.id == m.account_key
                    && a.account.provider_kind == m.provider_kind
                    && a.account.auth_mode == ProviderAccountAuthMode::SubscriptionCli
            })
        {
            return true;
        }
        let id = state.registry.normalize_or_raw(&m.provider_kind);
        let at = result.iter().position(|g| g.id == id).unwrap_or_else(|| {
            result.push(Service {
                title: summary
                    .map(|entry| entry.display_name.trim())
                    .filter(|name| !name.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| format_provider_display_name(&state.registry, &id)),
                default: defaults.get(&id).cloned(),
                active: active
                    .filter(|(provider, _)| state.registry.normalize_or_raw(provider) == id)
                    .map(|(_, key)| key.to_owned()),
                id,
                accounts: Vec::new(),
            });
            result.len() - 1
        });
        let mut detail = m.clone();
        if summary.is_some() {
            state.append_subscription_windows(&mut detail);
        }
        result[at].accounts.push(detail);
        false
    });
    for group in &mut result {
        group.accounts.sort_by_key(|m| {
            (
                Some(m.account_key.as_str()) != group.active.as_deref(),
                defaults.get(&group.id) != Some(&m.account_key),
            )
        });
    }
    result.sort_by_key(|g| {
        !g.accounts
            .iter()
            .any(|m| g.active.as_ref() == Some(&m.account_key))
    });
    result
}

const HIT: f32 = space::legacy::PX36;
const SERVICE_HEIGHT: f32 = HIT + space::S4U;
const GAP: f32 = space::S1U;
const INSET: f32 = space::S4U;

pub(super) fn visible_services(width: f32, count: usize) -> usize {
    let capacity =
        (((width - space::both_sides(INSET) + GAP) / (HIT + GAP)).floor() as usize).max(1);
    if count > capacity {
        capacity - 1
    } else {
        count
    }
}

fn mark(id: &str) -> gpui::AnyElement {
    macro_rules! logo {
        ($kind:ident,$name:literal) => {{
            static IMAGE: LazyLock<Arc<gpui::Image>> = LazyLock::new(|| {
                Arc::new(gpui::Image::from_bytes(
                    gpui::ImageFormat::$kind,
                    include_bytes!(concat!(
                        "../../../../../design/ui/agentflow/assets/brands/",
                        $name
                    ))
                    .to_vec(),
                ))
            });
            gpui::img(Arc::clone(&IMAGE))
                .size(px(component_size::ICON_MD))
                .into_any_element()
        }};
    }
    match id {
        "claude" => logo!(Png, "Claude.png"),
        "agy" => logo!(Png, "AGY.png"),
        "codex" => logo!(Webp, "Codex.webp"),
        "gemini" => logo!(Png, "Gemini.png"),
        _ => div()
            .text_size(px(type_scale::XS2))
            .child(id.chars().take(1).collect::<String>().to_uppercase())
            .into_any_element(),
    }
}

fn percentage(value: Option<u8>) -> String {
    value.map_or_else(|| "—".to_owned(), |p| format!("{p}%"))
}

pub(super) fn compact_meter(
    index: usize,
    meter: &StatusBarQuotaMeter,
    palette: &'static ThemePalette,
) -> impl IntoElement {
    let amount = percentage(meter.remaining_percent);
    let note = meter
        .primary_window
        .as_ref()
        .map(|w| format!("{} {amount}", w.window_label_ko))
        .or_else(|| meter.status_label_ko.clone())
        .unwrap_or_default();
    div()
        .id(("status-quota-meter", index))
        .flex()
        .items_center()
        .flex_shrink_0()
        .gap(px(space::S1U))
        .text_size(px(type_scale::XS2))
        .text_color(rgb(if meter.is_limited {
            palette.failed
        } else {
            palette.fg
        }))
        .child(mark(&meter.provider_kind))
        .child(amount)
        .tooltip(build_room_hint_tooltip(
            format!("{} · {note}", meter.label),
            palette,
        ))
}

fn account_view(service: &Service, account: &StatusBarQuotaMeter, palette: &ThemePalette) -> Div {
    let badge = if service.active.as_ref() == Some(&account.account_key) {
        Some("사용 중")
    } else if service.default.as_ref() == Some(&account.account_key) {
        Some("기본")
    } else {
        None
    };
    let name = account
        .label
        .strip_prefix(&format!("{} · ", service.title))
        .unwrap_or(&account.label)
        .to_owned();
    let block = div()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .gap(px(space::S2U))
        .py(px(space::S2U))
        .border_t_1()
        .border_color(rgba(palette.line))
        .child(
            crate::ui_components::render_wrap_row_tight()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(type_scale::legacy::T13))
                        .child(name),
                )
                .when_some(badge, |d, text| {
                    d.child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.ring))
                            .child(text),
                    )
                })
                .when_some(account.status_label_ko.clone(), |d, label| {
                    d.child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg3))
                            .child(label),
                    )
                }),
        );
    let mut limits = div()
        .flex()
        .flex_wrap()
        .gap_x(px(space::S4U))
        .gap_y(px(space::S2U));
    for window in &account.windows {
        let period = quota_period_name(&window.window_id).1;
        let value = window
            .remaining_percent
            .map(|v| format!("{v}% 남음"))
            .unwrap_or_else(|| "미제공".into());
        let color = if window.is_limited {
            palette.failed
        } else if window.is_warning {
            palette.needs
        } else {
            palette.ring
        };
        limits = limits.child(
            div()
                .flex_1()
                .min_w(px(dim::legacy::D120 + space::S4U))
                .text_size(px(type_scale::legacy::T12))
                .flex()
                .flex_col()
                .gap(px(space::S1U))
                .child(
                    render_wrap_row_between_fit()
                        .child(format!("{period} 한도"))
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(value)),
                )
                .when_some(window.remaining_percent, |d, p| {
                    d.child(render_quota_meter(p, color, palette).h(px(space::legacy::PX5)))
                })
                .when_some(window.severity_label_ko.clone(), |d, note| {
                    d.child(div().text_color(rgb(color)).child(note))
                })
                .when_some(window.resets_at_short.clone(), |d, reset| {
                    d.child(
                        div()
                            .text_color(rgb(palette.fg3))
                            .child(format!("{reset} 초기화")),
                    )
                }),
        );
    }
    block.when(!account.windows.is_empty(), |d| d.child(limits))
}

impl DeskApp {
    pub(super) fn subscription_strip(
        &self,
        groups: &[Service],
        visible: usize,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut row = div()
            .id("subscription-strip")
            .flex()
            .flex_shrink_0()
            .gap(px(GAP))
            .px(px(INSET))
            .pb(px(space::S2U))
            .bg(rgb(palette.sunk));
        let button = |key: Selection, label: String| {
            let selected = self.open_subscription.as_ref() == Some(&key);
            let keyboard_key = key.clone();
            div()
                .id(gpui::SharedString::from(match &key {
                    Selection::Provider(id) => format!("subscription-service-{id}"),
                    Selection::Overflow => "subscription-more".to_string(),
                }))
                .flex()
                .items_center()
                .justify_center()
                .w(px(HIT))
                .h(px(SERVICE_HEIGHT))
                .flex_col()
                .rounded(px(radius::MD))
                .relative()
                .cursor_pointer()
                .when(selected, |d| d.bg(rgb(palette.s3)))
                .hover(|style| style.bg(rgb(palette.s2)))
                .tooltip(build_room_hint_tooltip(label, palette))
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        this.open_subscription = (!selected).then(|| key.clone());
                        cx.notify();
                    }),
                )
                .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                    if matches!(event, gpui::ClickEvent::Keyboard(_)) {
                        this.open_subscription = (!selected).then(|| keyboard_key.clone());
                        cx.notify();
                    }
                }))
        };
        for group in &groups[..visible] {
            let meter = &group.accounts[0];
            let current = if self.provider_accounts_state.summary_entry(meter).is_some() {
                meter.primary_window.as_ref()
            } else {
                primary(meter)
            };
            let percent = current.and_then(|w| w.remaining_percent);
            let rest = current
                .filter(|w| w.is_limited && percent.is_none())
                .map(|w| format!("{} 한도 도달", quota_period_name(&w.window_id).1))
                .or_else(|| {
                    current
                        .zip(percent)
                        .map(|(w, p)| format!("{} {}% 남음", quota_period_name(&w.window_id).1, p))
                })
                .unwrap_or_else(|| {
                    meter
                        .status_label_ko
                        .clone()
                        .unwrap_or_else(|| "한도 미제공".into())
                });
            let label = format!(
                "{} · {rest} · 구독 계정 {}개",
                meter.label,
                group.accounts.len()
            );
            let color = if current.is_some_and(|w| w.is_limited) || percent == Some(0) {
                palette.failed
            } else if group
                .accounts
                .iter()
                .flat_map(|a| &a.windows)
                .any(|w| w.is_warning || w.is_limited)
            {
                palette.needs
            } else {
                palette.ring
            };
            row = row.child(
                button(Selection::Provider(group.id.clone()), label)
                    .child(
                        div()
                            .relative()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(HIT))
                            .child(div().absolute().size(px(component_size::CONTROL_SM)).child(
                                usage_ring(
                                    percent.map(f32::from),
                                    color,
                                    component_size::CONTROL_SM,
                                    palette,
                                ),
                            ))
                            .child(mark(&group.id)),
                    )
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .line_height(px(space::S4U))
                            .text_color(rgb(palette.fg))
                            .child(percentage(percent)),
                    ),
            );
        }
        if groups.len() > visible {
            let n = groups.len() - visible;
            row = row.child(
                button(Selection::Overflow, format!("다른 구독 서비스 {n}개 보기"))
                    .text_size(px(type_scale::UI))
                    .child(format!("+{n}")),
            );
        }
        div().child(row).flex_shrink_0()
    }

    pub(super) fn subscription_popup(
        &self,
        groups: &[Service],
        palette: &'static ThemePalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let bottom = STATUS_BAR_HEIGHT_PX + SERVICE_HEIGHT + space::both_sides(space::S2U);
        let height = (f32::from(window.viewport_size().height) - bottom - space::S5U).max(0.);
        let width = (f32::from(window.viewport_size().width) - space::both_sides(INSET))
            .min(dim::legacy::D320 + space::both_sides(INSET))
            .max(0.);
        let mut details = div()
            .id("subscription-accounts")
            .overflow_y_scroll()
            .min_h_0()
            .flex()
            .flex_col();
        let single = matches!(self.open_subscription, Some(Selection::Provider(_)));
        for service in groups {
            if !single {
                details = details.child(
                    div()
                        .flex_shrink_0()
                        .py(px(space::S2U))
                        .text_color(rgb(palette.fg3))
                        .child(format!(
                            "{} · 구독 계정 {}개",
                            service.title,
                            service.accounts.len()
                        )),
                );
            }
            for m in &service.accounts {
                details = details.child(account_view(service, m, palette));
            }
        }
        let nav = |id: &'static str, label: &'static str| {
            render_row_between()
                .id(id)
                .cursor_pointer()
                .h(px(HIT))
                .px(px(space::S3U))
                .rounded(px(radius::MD))
                .hover(|s| s.bg(rgb(palette.s2)))
                .child(label)
                .child(crate::icons::icon_svg(
                    crate::icons::IconName::ChevronRight,
                    component_size::ICON_MD,
                    rgb(palette.fg3).into(),
                ))
        };
        let total = groups.iter().map(|g| g.accounts.len()).sum::<usize>();
        div()
            .id("subscription-popup")
            .absolute()
            .bottom(px(bottom))
            .left(px(INSET))
            .w(px(width))
            .max_h(px(height))
            .occlude()
            .overflow_hidden()
            .flex()
            .flex_col()
            .rounded(px(radius::XL))
            .border_1()
            .border_color(rgba(palette.line))
            .bg(rgb(palette.s1))
            .shadow(palette.lift_2())
            .text_size(px(type_scale::UI))
            .text_color(rgb(palette.fg))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.open_subscription = None;
                cx.notify();
            }))
            .child(
                render_row_between()
                    .flex_shrink_0()
                    .pl(px(space::S5U))
                    .pr(px(space::S3U))
                    .py(px(space::S3U))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_1()
                            .min_w_0()
                            .gap(px(space::S2U))
                            .when(single, |row| row.child(mark(&groups[0].id)))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div().truncate().font_weight(FontWeight::SEMIBOLD).child(
                                            if single {
                                                groups[0].title.clone()
                                            } else {
                                                "다른 구독".to_string()
                                            },
                                        ),
                                    )
                                    .child(
                                        div()
                                            .text_color(rgb(palette.fg3))
                                            .text_size(px(type_scale::legacy::T12))
                                            .child(format!("구독 계정 {total}개")),
                                    ),
                            ),
                    )
                    .child(
                        render_secondary_button("subscription-close", "닫기", palette).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.open_subscription = None;
                                cx.notify();
                            }),
                        ),
                    ),
            )
            .child(
                details
                    .px(px(space::S5U))
                    .max_h(px(dim::legacy::D560.min(height))),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_shrink_0()
                    .py(px(space::S1U))
                    .px(px(space::S2U))
                    .border_t_1()
                    .border_color(rgba(palette.line))
                    .child(
                        nav("subscription-report", "전체 사용량 리포트").on_click(cx.listener(
                            |this, _, window, cx| {
                                this.open_subscription = None;
                                this.switch_session_submode(CenterMode::Reports, window, cx);
                            },
                        )),
                    )
                    .child(
                        nav("subscription-manage", "계정 관리").on_click(cx.listener(
                            |this, _, _, cx| {
                                this.open_subscription = None;
                                this.navigate_to_settings(
                                    Some(crate::settings_pane::SettingsTab::Models),
                                    cx,
                                );
                            },
                        )),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn subscription_rail_preserves_five_hour_precedence_and_unknowns() {
        let mut meter = StatusBarQuotaMeter {
            windows: vec![
                StatusBarQuotaWindow {
                    window_id: "weekly".into(),
                    remaining_percent: Some(12),
                    ..Default::default()
                },
                StatusBarQuotaWindow {
                    window_id: "5h".into(),
                    remaining_percent: Some(76),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        assert_eq!(primary(&meter).and_then(|w| w.remaining_percent), Some(76));
        meter.windows[0].is_limited = true;
        assert_eq!(
            primary(&meter).map(|w| w.window_id.as_str()),
            Some("weekly")
        );
        meter.windows[0].is_limited = false;
        meter.windows[1].remaining_percent = None;
        assert_eq!(primary(&meter).and_then(|w| w.remaining_percent), Some(12));
        meter.windows[0].remaining_percent = None;
        assert!(primary(&meter).is_none());
    }
    #[test]
    fn subscription_rail_reserves_overflow_only_when_needed() {
        let width = space::both_sides(INSET) + 3. * HIT + 2. * GAP;
        assert_eq!(visible_services(width, 3), 3);
        assert_eq!(visible_services(width, 4), 2);
        assert_eq!(visible_services(width - space::S1U, 3), 1);
        assert_eq!(visible_services(HIT + space::both_sides(INSET), 2), 0);
    }
}
