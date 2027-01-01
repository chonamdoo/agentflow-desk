use super::{CenterMode, DeskApp};
use crate::icons::provider_mark;
use crate::provider_accounts_view::{
    ProviderAccountsViewState, StatusBarQuotaMeter, StatusBarQuotaWindow,
};
use crate::theme::{ThemePalette, component_size, dim, radius, space, type_scale};
use crate::ui_components::nara::NaraDisplayLang;
use crate::ui_components::{
    build_room_hint_tooltip, format_provider_display_name, quota_is_exhausted,
    quota_meter_color_hex, quota_period_label, quota_period_name, render_quota_meter,
    render_row_between, render_secondary_button, render_wrap_row_between_fit, usage_ring,
};
use desk_protocol::ProviderAccountAuthMode;
use desk_ui_kit::lang_format;
use gpui::{Context, Div, FocusHandle, FontWeight, Window, div, prelude::*, px, rgb, rgba};

pub(crate) struct SubscriptionFooter {
    pub usage: gpui::Stateful<Div>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Selection {
    All,
}

pub(super) struct SubscriptionFocus {
    trigger: FocusHandle,
    pub(super) usage: FocusHandle,
    close: FocusHandle,
    report: FocusHandle,
    manage: FocusHandle,
}

fn next_action(current: Option<usize>, reverse: bool, count: usize) -> usize {
    if reverse {
        current.unwrap_or(0).checked_sub(1).unwrap_or(count - 1)
    } else {
        current.map_or(0, |index| (index + 1) % count)
    }
}

impl SubscriptionFocus {
    pub(super) fn new(cx: &mut Context<DeskApp>) -> Self {
        Self {
            trigger: cx.focus_handle().tab_stop(true),
            usage: cx.focus_handle().tab_stop(true),
            close: cx.focus_handle(),
            report: cx.focus_handle(),
            manage: cx.focus_handle(),
        }
    }

    pub(super) fn rail_focused(&self, window: &Window) -> bool {
        self.usage.is_focused(window)
    }

    pub(super) fn cycle(&self, window: &mut Window, reverse: bool) {
        let actions = [&self.close, &self.report, &self.manage];
        let current = actions.iter().position(|h| h.is_focused(window));
        actions[next_action(current, reverse, actions.len())].focus(window);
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
const GAP: f32 = space::S1U;
const INSET: f32 = space::S4U;

fn popup_position(
    viewport: f32,
    footer: f32,
    anchor: Option<(f32, f32)>,
) -> (Option<f32>, f32, f32) {
    let bottom = footer + HIT + space::both_sides(space::S2U);
    let Some((start, end)) = anchor else {
        return (None, bottom, (viewport - bottom - space::S5U).max(0.));
    };
    let max_y = (viewport - footer - INSET).max(INSET);
    let above = (start - GAP).clamp(INSET, max_y);
    let below = (end + GAP).clamp(INSET, max_y);
    if above - INSET > max_y - below {
        (None, viewport - above, above - INSET)
    } else {
        (Some(below), 0., max_y - below)
    }
}

fn percentage(value: Option<u8>) -> String {
    value.map_or_else(|| "—".to_owned(), |p| format!("{p}%"))
}

pub(super) fn window_period(window: &StatusBarQuotaWindow) -> &str {
    window
        .window_label
        .trim_end_matches(" 남음")
        .trim_end_matches(" left")
}

pub(super) fn compact_meter(
    index: usize,
    meter: &StatusBarQuotaMeter,
    palette: &'static ThemePalette,
    lang: NaraDisplayLang,
) -> impl IntoElement {
    let amount = percentage(meter.remaining_percent);
    let note = meter
        .primary_window
        .as_ref()
        .map(|w| {
            let period = window_period(w);
            let mut parts = vec![if w.remaining_percent.is_some() {
                lang_format!(lang, "{period} {amount} 남음", "{period} {amount} left")
            } else {
                format!("{period} {amount}")
            }];
            if let Some(reset) = w.resets_countdown.as_deref() {
                parts.push(reset.to_string());
            } else if let Some(reset) = w.resets_at_short.as_deref() {
                parts.push(lang_format!(lang, "{reset} 초기화", "Resets {reset}"));
            }
            if let Some(measured) = w.measured_at.as_deref() {
                parts.push(measured.to_string());
            }
            parts.join(" · ")
        })
        .or_else(|| meter.status_label.clone())
        .unwrap_or_default();
    div()
        .id(("status-quota-meter", index))
        .flex()
        .items_center()
        .flex_shrink_0()
        .gap(px(space::S1U))
        .text_size(px(type_scale::XS2))
        .text_color(rgb(
            if quota_is_exhausted(meter.remaining_percent, meter.is_limited) {
                palette.failed
            } else {
                palette.fg
            },
        ))
        .child(provider_mark(&meter.provider_kind, component_size::ICON_MD))
        .child(amount)
        .tooltip(build_room_hint_tooltip(
            format!("{} · {note}", meter.label),
            palette,
        ))
}

fn account_view(
    service: &Service,
    account: &StatusBarQuotaMeter,
    refresh_button: Option<gpui::AnyElement>,
    palette: &'static ThemePalette,
    lang: NaraDisplayLang,
) -> Div {
    let badge = if service.active.as_ref() == Some(&account.account_key) {
        Some(lang.text("사용 중", "In use"))
    } else if service.default.as_ref() == Some(&account.account_key) {
        Some(lang.text("기본", "Default"))
    } else {
        None
    };
    let name = account
        .label
        .strip_prefix(&format!("{} · ", service.title))
        .unwrap_or(&account.label)
        .to_owned();
    let header_meta = crate::ui_components::render_wrap_row_tight()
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
        .when_some(account.status_label.clone(), |d, label| {
            d.child(
                div()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg3))
                    .child(label),
            )
        });
    let header = match refresh_button {
        Some(button) => render_wrap_row_between_fit()
            .child(header_meta)
            .child(button),
        None => header_meta,
    };
    let block = div()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .gap(px(space::S2U))
        .py(px(space::S2U))
        .border_t_1()
        .border_color(rgba(palette.line))
        .child(header);
    let mut limits = div()
        .flex()
        .flex_wrap()
        .gap_x(px(space::S4U))
        .gap_y(px(space::S2U));
    for window in &account.windows {
        let period = quota_period_label(&window.window_id, lang);
        let value = window
            .remaining_percent
            .map(|v| lang_format!(lang, "{v}% 남음", "{v}% left"))
            .unwrap_or_else(|| lang.text("미제공", "Not provided").into());
        let color = quota_meter_color_hex(window.remaining_percent, window.is_limited, palette);
        let reset_text = window.resets_countdown.clone().or_else(|| {
            window
                .resets_at_short
                .as_ref()
                .map(|r| lang_format!(lang, "{r} 초기화", "Resets {r}"))
        });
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
                        .child(lang_format!(lang, "{period} 한도", "{period} limit"))
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(value)),
                )
                .when_some(window.remaining_percent, |d, p| {
                    d.child(render_quota_meter(p, color, palette).h(px(space::legacy::PX5)))
                })
                .when_some(window.severity_label.clone(), |d, note| {
                    d.child(div().text_color(rgb(color)).child(note))
                })
                .when_some(reset_text, |d, reset| {
                    d.child(div().text_color(rgb(palette.fg3)).child(reset))
                })
                .when_some(window.measured_at.clone(), |d, measured| {
                    d.child(div().text_color(rgb(palette.fg4)).child(measured))
                }),
        );
    }
    block.when(!account.windows.is_empty(), |d| d.child(limits))
}

fn summary_account(
    services: &[Service],
    lang: NaraDisplayLang,
) -> Option<(&StatusBarQuotaMeter, &'static str)> {
    services
        .iter()
        .flat_map(|service| {
            service.accounts.iter().map(move |meter| {
                let key = Some(meter.account_key.as_str());
                let (priority, description) = if service.active.as_deref() == key {
                    (0, lang.text("현재 대화에서 사용 중", "In use in this chat"))
                } else if service.default.as_deref() == key {
                    (1, lang.text("기본 계정", "Default account"))
                } else {
                    (2, lang.text("구독 계정", "Subscription account"))
                };
                (priority, meter, description)
            })
        })
        .min_by_key(|(priority, _, _)| *priority)
        .map(|(_, meter, description)| (meter, description))
}

impl Service {
    pub(super) fn display_window(
        &self,
        state: &ProviderAccountsViewState,
    ) -> Option<&StatusBarQuotaWindow> {
        let meter = self.accounts.first()?;
        if state.summary_entry(meter).is_some() {
            meter.primary_window.as_ref()
        } else {
            primary(meter)
        }
    }

    fn ring_color(&self, current: Option<&StatusBarQuotaWindow>, palette: &ThemePalette) -> u32 {
        if current.is_some_and(|w| quota_is_exhausted(w.remaining_percent, w.is_limited)) {
            palette.failed
        } else {
            palette.fg3
        }
    }
}

fn sidebar_usage_warning_badge(
    groups: &[Service],
    overlay: &crate::usage_overlay::UsageOverlayState,
    warn_threshold: u8,
    lang: crate::ui_components::nara::NaraDisplayLang,
) -> Option<(String, crate::theme::StatusTone)> {
    let now_ms = i64::try_from(crate::now_epoch_ms()).unwrap_or(i64::MAX);
    let mut has_warning = false;
    let mut inspected_raw = false;
    for (_, limits) in overlay.limits_by_host.values() {
        inspected_raw = true;
        for win in &limits.windows {
            if matches!(
                win.quota_origin,
                Some(desk_protocol::QuotaOrigin::Unknown | desk_protocol::QuotaOrigin::Stale)
            ) && !matches!(win.status.as_str(), "limited" | "restricted")
            {
                continue;
            }
            if win.stale || matches!(win.status.as_str(), "stale" | "expired") {
                continue;
            }
            if win
                .resets_at
                .as_deref()
                .and_then(crate::usage_overlay::parse_rfc3339_ms)
                .is_some_and(|ms| ms <= now_ms)
            {
                continue;
            }
            let rem = crate::ui_components::nara::compute_remaining_percent(win.used_percent);
            let is_sub_one = win.remaining_is_zero == Some(false)
                && win.used_percent.is_some_and(|u| u > 99.0 && u < 100.0);
            let is_exhausted = matches!(win.status.as_str(), "limited" | "restricted")
                || win.remaining_is_zero == Some(true)
                || win.quota_origin == Some(desk_protocol::QuotaOrigin::Zero)
                || (rem == Some(0) && win.remaining_is_zero != Some(false));
            if is_exhausted {
                return Some((
                    lang.text("소진", "Limit").to_string(),
                    crate::theme::StatusTone::Failed,
                ));
            }
            if win.status == "warning"
                || is_sub_one
                || crate::ui_components::nara::is_near_limit(rem, warn_threshold)
            {
                has_warning = true;
            }
        }
        if let Some(summary) = limits.summary.as_ref() {
            for entry in &summary.entries {
                if entry
                    .resets_at
                    .as_deref()
                    .and_then(crate::usage_overlay::parse_rfc3339_ms)
                    .is_some_and(|ms| ms <= now_ms)
                {
                    continue;
                }
                if matches!(entry.state.as_str(), "limited" | "restricted")
                    || entry.quota_origin == Some(desk_protocol::QuotaOrigin::Zero)
                    || entry.remaining_is_zero == Some(true)
                {
                    return Some((
                        lang.text("소진", "Limit").to_string(),
                        crate::theme::StatusTone::Failed,
                    ));
                }
                if entry.state != "available" {
                    continue;
                }
                if matches!(
                    entry.quota_origin,
                    Some(desk_protocol::QuotaOrigin::Unknown | desk_protocol::QuotaOrigin::Stale)
                ) {
                    continue;
                }
                if entry.remaining_percent == Some(0) && entry.remaining_is_zero == Some(false) {
                    has_warning = true;
                } else if crate::ui_components::nara::is_near_limit(
                    entry.remaining_percent,
                    warn_threshold,
                ) {
                    has_warning = true;
                }
            }
        }
    }
    if !inspected_raw {
        for group in groups {
            for meter in &group.accounts {
                let win = meter.primary_window.as_ref().or_else(|| primary(meter));
                if let Some(w) = win {
                    if w.is_limited {
                        return Some((
                            lang.text("소진", "Limit").to_string(),
                            crate::theme::StatusTone::Failed,
                        ));
                    }
                    if w.is_warning
                        || w.remaining_percent == Some(0)
                        || crate::ui_components::nara::is_near_limit(
                            w.remaining_percent,
                            warn_threshold,
                        )
                    {
                        has_warning = true;
                    }
                }
            }
        }
    }
    has_warning.then(|| {
        (
            lang.text("임박", "Low").to_string(),
            crate::theme::StatusTone::Needs,
        )
    })
}

impl DeskApp {
    pub(super) fn dismiss_subscription(&mut self, window: &mut Window) -> bool {
        let Some(Selection::All) = self.open_subscription.take() else {
            return false;
        };
        self.subscription_focus.trigger.focus(window);
        true
    }

    pub(super) fn render_account_controls(
        &self,
        generation: u64,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let lang = self.display_lang;
        let button = |id, title| crate::ui_components::render_settings_button(id, title, palette);
        let row = |title, hint: String| {
            crate::ui_components::render_settings_detail_row(title, hint, palette)
        };
        let state = &self.provider_accounts_state;
        let tx = self.backend.ui_tx.clone();
        let details = state.show_accounts();
        let title = div()
            .flex()
            .items_center()
            .gap(px(space::S1U))
            .child(lang.text("계정 관리", "Manage accounts"));
        let title = if state.account_feedback_visible() {
            title.into_any_element()
        } else {
            let (icon, hint) = if details {
                (
                    crate::icons::IconName::ChevronDown,
                    lang.text("계정 목록 접기", "Collapse account list"),
                )
            } else {
                (
                    crate::icons::IconName::ChevronRight,
                    lang.text("계정 목록 펼치기", "Expand account list"),
                )
            };
            title
                .id("account-list-toggle")
                .focusable()
                .tab_index(0)
                .cursor_pointer()
                .rounded(px(radius::SM))
                .hover(|s| s.bg(palette.sidebar_hover_bg()))
                .focus(|s| {
                    s.bg(rgb(palette.surface_card))
                        .shadow(palette.settings_outline(rgb(palette.ring).into()))
                })
                .tooltip(build_room_hint_tooltip(hint, palette))
                .child(crate::icons::icon_svg(
                    icon,
                    component_size::ICON_SM,
                    rgb(palette.text_secondary).into(),
                ))
                .on_click(cx.listener(|this, _, _, cx| {
                    if !this.provider_accounts_state.account_feedback_visible() {
                        this.provider_accounts_state.accounts_collapsed =
                            !this.provider_accounts_state.accounts_collapsed;
                        cx.notify();
                    }
                }))
                .into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .w_full()
            .child(
                row(
                    lang.text("이미지와 보조 모델", "Image and utility models"),
                    lang.text(
                        "생성 및 요약에 사용할 모델",
                        "Models used for images and summaries",
                    )
                    .into(),
                )
                .child(
                    button(
                        "settings-image-model",
                        lang.text("모델 설정", "Model settings"),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.choose_settings_page(
                            super::SettingsPage::Native(crate::settings_pane::SettingsTab::Media),
                            cx,
                        )
                    })),
                ),
            )
            .child(
                crate::ui_components::render_settings_detail_with_title(
                    title,
                    lang_format!(
                        lang,
                        "계정 {}개 · 수동 선택, 별칭과 사용량",
                        "{} accounts · manual choice, aliases, and usage",
                        state.accounts.len()
                    ),
                    palette,
                )
                .child(
                    render_wrap_row_between_fit()
                        .justify_end()
                        .child(
                            button("account-usage", lang.text("내 사용량", "My usage")).on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.switch_session_submode(CenterMode::Reports, window, cx);
                                }),
                            ),
                        )
                        .when(!details, |d| {
                            d.child(
                                button(
                                    "settings-add-account-btn",
                                    lang.text("+ 계정 추가", "+ Add account"),
                                )
                                .on_click(move |_, _, _| {
                                    let _ = tx.try_send(
                                        crate::backend::BackendMsg::OpenAddAccountModal(generation),
                                    );
                                }),
                            )
                        }),
                ),
            )
    }

    pub(super) fn settings_subscriptions(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let lang = self.display_lang;
        let state = &self.provider_accounts_state;
        if state.is_b_off {
            return None;
        }
        let mut meters = state.status_bar_meters();
        let services = groups(
            state,
            &mut meters,
            self.active_session_id
                .as_ref()
                .and_then(|id| self.sessions_meta.get(id))
                .and_then(|s| s.account_id.as_deref().map(|id| (s.provider.as_str(), id))),
        );
        if services.is_empty() {
            return None;
        }
        let mut row = div()
            .id("settings-subscriptions")
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S3U))
            .px(px(space::S2U))
            .py(px(space::S2U))
            .min_h(px(component_size::CONTROL_LG))
            .rounded(px(radius::MD))
            .cursor_pointer()
            .track_focus(&self.subscription_focus.trigger)
            .focus(|s| s.bg(rgb(palette.s3)))
            .hover(|style| style.bg(rgb(palette.s2)))
            .tooltip(build_room_hint_tooltip(
                lang.text("전체 구독 보기", "View all subscriptions")
                    .to_string(),
                palette,
            ))
            .on_click(cx.listener(|this, _, _, cx| {
                this.open_subscription =
                    (this.open_subscription != Some(Selection::All)).then_some(Selection::All);
                cx.notify();
            }));
        for service in services.iter().take(3) {
            let current = service.display_window(state);
            let percent = current.and_then(|w| w.remaining_percent);
            let size = component_size::AVATAR_MD;
            row = row.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(space::S1_5U))
                    .child(provider_mark(
                        &service.id,
                        component_size::ICON_MD + space::S0_5U,
                    ))
                    .child(
                        div()
                            .relative()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(size))
                            .child(div().absolute().size(px(size)).child(usage_ring(
                                percent.map(f32::from),
                                service.ring_color(current, palette),
                                size,
                                palette,
                            )))
                            .child(
                                div()
                                    .text_size(px(type_scale::XS3))
                                    .text_color(rgb(palette.fg))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(
                                        percent
                                            .map(|p| format!("{p}%"))
                                            .unwrap_or_else(|| "–".into()),
                                    ),
                            ),
                    ),
            );
        }
        if services.len() > 3 {
            row = row.child(
                div()
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(palette.fg2))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("+{}", services.len() - 3)),
            );
        }
        let anchor = self.subscription_anchor.clone();
        Some(
            div()
                .flex()
                .flex_shrink_0()
                .flex_col()
                .when_some(
                    summary_account(&services, lang),
                    |d, (meter, description)| {
                        d.child(
                            crate::ui_components::render_settings_detail_row(
                                meter.label.clone(),
                                description,
                                palette,
                            )
                            .child(
                                div()
                                    .rounded(px(radius::SM))
                                    .border_1()
                                    .border_color(rgba(palette.line2))
                                    .px(px(space::S2U))
                                    .py(px(space::S1U))
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.text_secondary))
                                    .child(lang.text("구독", "Subscriptions")),
                            ),
                        )
                    },
                )
                .child(
                    div()
                        .flex()
                        .child(row)
                        .on_children_prepainted(move |bounds, _, _| {
                            anchor.set(bounds.first().copied());
                        }),
                ),
        )
    }

    pub(super) fn subscription_strip(
        &mut self,
        groups: &[Service],
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> SubscriptionFooter {
        let lang = self.display_lang;
        let warn_threshold = self.usage_overlay.warn_remaining_threshold();
        let remaining_badge =
            sidebar_usage_warning_badge(groups, &self.usage_overlay, warn_threshold, lang);
        let usage = crate::task_pane::render_primary_sidebar_row(
            "sidebar-footer-usage",
            crate::icons::IconName::BarChart,
            crate::ui_components::nara::UiCopyKey::SidebarUsage.text(lang),
            self.usage_overlay.open || self.center_mode == CenterMode::Reports,
            remaining_badge,
            palette,
        )
        .track_focus(&self.subscription_focus.usage)
        .on_click(cx.listener(|this, _, _, cx| {
            this.open_usage_overlay(cx);
        }));
        let status = self.provider_accounts_state.empty_subscription_label();
        SubscriptionFooter {
            usage: if groups.is_empty() {
                usage.tooltip(build_room_hint_tooltip(status, palette))
            } else {
                usage
            },
        }
    }

    pub(super) fn probe_subscription_account(
        &mut self,
        account_id: String,
        cx: &mut Context<Self>,
    ) {
        let busy = self.provider_accounts_state.probing_account_id.as_deref()
            == Some(account_id.as_str())
            || self.setup_state.loading;
        if !busy && self.surface_state.connection.connected {
            let connection = self.backend.connection_generation();
            if let Some(request) = self
                .backend
                .start_provider_account_probe(connection, account_id.clone())
            {
                self.provider_account_probe_request = Some(request);
                self.provider_accounts_state.probing_account_id = Some(account_id);
                cx.notify();
            }
        }
    }

    pub(super) fn subscription_popup(
        &self,
        groups: &[Service],
        footer_height: f32,
        palette: &'static ThemePalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let lang = self.display_lang;
        let all = self.open_subscription == Some(Selection::All);
        let anchor = self.subscription_anchor.get().filter(|_| all);
        let (top, bottom, height) = popup_position(
            f32::from(window.viewport_size().height),
            footer_height,
            anchor.map(|b| (f32::from(b.top()), f32::from(b.bottom()))),
        );
        let width = (f32::from(window.viewport_size().width) - space::both_sides(INSET))
            .min(dim::legacy::D320 + space::both_sides(INSET))
            .max(0.);
        let mut details = div()
            .id("subscription-accounts")
            .overflow_y_scroll()
            .min_h_0()
            .flex()
            .flex_col();
        for service in groups {
            details = details.child(
                div()
                    .flex_shrink_0()
                    .py(px(space::S2U))
                    .text_color(rgb(palette.fg3))
                    .child(lang_format!(
                        lang,
                        "{} · 구독 계정 {}개",
                        "{} · {} subscription accounts",
                        service.title,
                        service.accounts.len()
                    )),
            );
            let manual_only = crate::provider_accounts_view::is_manual_refresh_only_provider(
                &self.provider_accounts_state.registry,
                &service.id,
            );
            for m in &service.accounts {
                let refresh_button = manual_only.then(|| {
                    let probing = self.provider_accounts_state.probing_account_id.as_deref()
                        == Some(m.account_key.as_str())
                        || self.setup_state.loading;
                    let account_id = m.account_key.clone();
                    let button_id = gpui::SharedString::from(format!(
                        "subscription-refresh-{}-{}",
                        service.id, m.account_key
                    ));
                    render_secondary_button(
                        button_id,
                        if probing {
                            lang.text("새로고침 중", "Refreshing")
                        } else {
                            lang.text("새로고침", "Refresh")
                        },
                        palette,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.probe_subscription_account(account_id.clone(), cx);
                    }))
                    .into_any_element()
                });
                details = details.child(account_view(service, m, refresh_button, palette, lang));
            }
        }
        let nav = |id: &'static str, label: &'static str, handle: &FocusHandle| {
            render_row_between()
                .id(id)
                .track_focus(handle)
                .focus(|s| s.bg(rgb(palette.s3)))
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
            .when_some(top, |d, y| d.top(px(y)))
            .when(top.is_none(), |d| d.bottom(px(bottom)))
            .left(px(anchor.map_or(INSET, |b| {
                f32::from(b.left()).clamp(
                    INSET,
                    (f32::from(window.viewport_size().width) - width - INSET).max(INSET),
                )
            })))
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
            .on_mouse_down_out(cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                if this.open_subscription == Some(Selection::All)
                    && this
                        .subscription_anchor
                        .get()
                        .is_some_and(|b| b.contains(&event.position))
                {
                    return;
                }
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
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div().truncate().font_weight(FontWeight::SEMIBOLD).child(
                                            lang.text(
                                                "구독 서비스별 남은 한도",
                                                "Limit left by subscription service",
                                            )
                                            .to_string(),
                                        ),
                                    )
                                    .child(
                                        div()
                                            .text_color(rgb(palette.fg3))
                                            .text_size(px(type_scale::legacy::T12))
                                            .child(lang_format!(
                                                lang,
                                                "구독 계정 {total}개",
                                                "{total} subscription accounts"
                                            )),
                                    ),
                            ),
                    )
                    .child(
                        render_secondary_button(
                            "subscription-close",
                            lang.text("닫기", "Close"),
                            palette,
                        )
                        .track_focus(&self.subscription_focus.close)
                        .focus(|s| s.border_color(palette.active_border()))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.dismiss_subscription(window);
                            cx.notify();
                        })),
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
                        nav(
                            "subscription-report",
                            lang.text("전체 사용량 리포트", "Full usage report"),
                            &self.subscription_focus.report,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_subscription = None;
                            this.switch_session_submode(CenterMode::Reports, window, cx);
                        })),
                    )
                    .child(
                        nav(
                            "subscription-manage",
                            lang.text("계정 관리", "Manage accounts"),
                            &self.subscription_focus.manage,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.open_subscription = None;
                            this.navigate_to_settings(
                                Some(crate::settings_pane::SettingsTab::Models),
                                cx,
                            );
                            this.provider_accounts_state.accounts_collapsed = false;
                        })),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn subscription_rail_summary_prefers_active_then_default_across_services() {
        let service = |key: &str| Service {
            id: key.into(),
            title: key.into(),
            default: None,
            active: None,
            accounts: Vec::new(),
        };
        let meter = |key: &str| StatusBarQuotaMeter {
            account_key: key.into(),
            ..Default::default()
        };
        let mut services = [service("empty"), service("first"), service("second")];
        assert!(
            summary_account(&services, crate::ui_components::nara::NaraDisplayLang::Ko).is_none()
        );
        services[1].accounts.push(meter("fallback"));
        services[2].accounts = vec![meter("other"), meter("active"), meter("default")];
        let chosen = |groups: &[Service]| {
            summary_account(groups, crate::ui_components::nara::NaraDisplayLang::Ko)
                .map(|(m, d)| (m.account_key.clone(), d))
        };
        assert_eq!(chosen(&services), Some(("fallback".into(), "구독 계정")));
        services[2].default = Some("default".into());
        assert_eq!(chosen(&services), Some(("default".into(), "기본 계정")));
        services[1].default = Some("fallback".into());
        services[2].active = Some("active".into());
        assert_eq!(
            chosen(&services),
            Some(("active".into(), "현재 대화에서 사용 중"))
        );
        services[2].active = Some("missing".into());
        assert_eq!(chosen(&services), Some(("fallback".into(), "기본 계정")));
    }

    #[test]
    fn subscription_rail_popup_uses_more_space_without_covering_the_anchor() {
        let (top, bottom, height) = popup_position(640., 0., Some((484., 525.)));
        assert_eq!(top, None);
        assert_eq!(640. - bottom, 484. - GAP);
        assert!(height > 400.);
        let (top, _, height) = popup_position(900., 32., Some((210., 250.)));
        assert_eq!(top, Some(250. + GAP));
        assert_eq!(height, 900. - 32. - INSET - 250. - GAP);
        assert_eq!(popup_position(0., 0., None).2, 0.);
    }

    #[test]
    fn subscription_rail_tab_stays_inside_the_popup_in_both_directions() {
        for (reverse, expected) in [
            (false, &[0, 1, 2, 0][..]),
            (true, &[2, 1, 0, 2][..]),
            (false, &[0, 1, 0][..]),
            (true, &[1, 0, 1][..]),
        ] {
            let mut current = None;
            for &index in expected {
                let actual = next_action(current, reverse, expected.len() - 1);
                assert_eq!(actual, index);
                current = Some(actual);
            }
        }
    }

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
    fn subscription_rail_groups_all_three_host_entries_and_flags_manual_refresh_only_agy() {
        let make = |id: &str, name: &str, manual: bool| desk_protocol::ProviderDescriptorDto {
            id: id.to_string(),
            display_name: name.to_string(),
            aliases: Vec::new(),
            enabled: true,
            setup_label: name.to_string(),
            setup_subtitle: String::new(),
            login_command: None,
            login_deferred_to_session: manual,
            manual_refresh_only: manual,
            model_refresh: desk_protocol::ModelRefreshDto::Background,
            capabilities: desk_protocol::ProviderCapabilitiesDto::default(),
            cli_sync_supported: false,
            cli_sync_path: None,
            config_root: None,
            ..Default::default()
        };
        let mut state = ProviderAccountsViewState {
            registry: desk_protocol::ProviderRegistry::new(vec![
                make("claude", "Claude", false),
                make("codex", "Codex", false),
                make("agy", "Antigravity", true),
            ]),
            ..Default::default()
        };
        let limits = serde_json::from_value(serde_json::json!({
            "windows": [],
            "summary": {
                "refreshAfterSeconds": 60,
                "entries": [
                    {"provider": "claude", "accountId": "default:claude", "displayName": "Claude", "source": "host", "state": "unknown"},
                    {"provider": "codex", "accountId": "default:codex", "displayName": "Codex", "source": "host", "state": "available", "remainingPercent": 76, "windowId": "5h"},
                    {"provider": "agy", "accountId": "default:agy", "displayName": "Antigravity", "source": "host", "state": "unknown"}
                ]
            }
        }))
        .unwrap();
        state.apply_limits(Ok(limits), std::time::Instant::now());
        let mut meters = state.status_bar_meters();
        let services = groups(&state, &mut meters, None);
        assert!(meters.is_empty());
        assert_eq!(services.len(), 3);
        assert_eq!(services[0].id, "claude");
        assert_eq!(services[1].id, "codex");
        assert_eq!(services[2].id, "agy");
        assert!(
            !crate::provider_accounts_view::is_manual_refresh_only_provider(
                &state.registry,
                &services[0].id
            )
        );
        assert!(
            !crate::provider_accounts_view::is_manual_refresh_only_provider(
                &state.registry,
                &services[1].id
            )
        );
        assert!(
            crate::provider_accounts_view::is_manual_refresh_only_provider(
                &state.registry,
                &services[2].id
            )
        );
    }

    #[test]
    fn sidebar_usage_warning_badge_skips_expired_windows_and_treats_fallback_zero_as_warning() {
        let mut overlay = crate::usage_overlay::UsageOverlayState::default();
        overlay.sync_host_context("local", "이 Mac", 1);
        overlay.apply_limits_result(
            "local",
            "이 Mac",
            Ok(desk_protocol::RateLimitsResponse {
                host_id: Some("env-abc".to_string()),
                windows: vec![desk_protocol::RateLimitWindow {
                    provider: "claude".to_string(),
                    account_id: Some("acc-1".to_string()),
                    window_id: "five_hour".to_string(),
                    status: "limited".to_string(),
                    used_percent: Some(100.0),
                    resets_at: Some("2020-01-01T00:00:00Z".to_string()),
                    stale: false,
                    remaining_is_zero: Some(true),
                    ..Default::default()
                }],
                summary: None,
                warn_percent: Some(85.0),
                billing: serde_json::json!({}),
            }),
        );
        assert_eq!(
            sidebar_usage_warning_badge(
                &[],
                &overlay,
                15,
                crate::ui_components::nara::NaraDisplayLang::Ko
            ),
            None
        );

        let empty_overlay = crate::usage_overlay::UsageOverlayState::default();
        let services = vec![Service {
            id: "claude".to_string(),
            title: "Claude".to_string(),
            accounts: vec![StatusBarQuotaMeter {
                account_key: "acc-1".to_string(),
                provider_kind: "claude".to_string(),
                label: "내 계정".to_string(),
                remaining_percent: Some(0),
                status_label: None,
                is_warning: false,
                is_limited: false,
                primary_window: Some(StatusBarQuotaWindow {
                    window_id: "five_hour".to_string(),
                    window_label: "5시간".to_string(),
                    remaining_percent: Some(0),
                    resets_at_short: None,
                    resets_countdown: None,
                    measured_at: None,
                    severity_label: None,
                    is_warning: false,
                    is_limited: false,
                }),
                windows: Vec::new(),
            }],
            active: None,
            default: None,
        }];
        let badge = sidebar_usage_warning_badge(
            &services,
            &empty_overlay,
            15,
            crate::ui_components::nara::NaraDisplayLang::Ko,
        );
        assert_eq!(
            badge,
            Some(("임박".to_string(), crate::theme::StatusTone::Needs))
        );
    }
}
