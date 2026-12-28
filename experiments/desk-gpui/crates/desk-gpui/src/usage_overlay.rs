use std::collections::{BTreeMap, BTreeSet};

use desk_protocol::{
    ProviderRegistry, RateLimitWindow, RateLimitsResponse, UsageReportQuery, UsageReportResponse,
};
use gpui::{
    AnyElement, Context, Div, FontWeight, Hsla, InteractiveElement, IntoElement, MouseButton,
    ParentElement, ScrollHandle, Stateful, StatefulInteractiveElement, Styled, Window, div,
    prelude::FluentBuilder, px, rgb, rgba,
};

use crate::icons::{IconName, icon_svg, provider_mark};
use crate::reports_pane::{local_today_civil, local_tz_offset_minutes};
use crate::theme::{ThemePalette, component_size, nara_layout, radius, space, type_scale};
use crate::ui_components::nara::{
    NaraDisplayLang, USAGE_FILTER_MAX_WIDTH_PX, USAGE_FILTER_MENU_WIDTH_PX, UsageFilterOption,
    UsageLimitAccountInput, UsageLimitWindowInput, UsageOverlayRange, UsageOverlayTab,
    UsageReportInput, UsageReportSeriesInput, aggregate_usage_report, group_limit_accounts,
    render_usage_cost_bar, render_usage_daily_bars, render_usage_lift_card, render_usage_limit_bar,
    render_usage_loading_skeleton, render_usage_overlay_shell, render_usage_reset_badge,
    render_usage_stale_banner, usage_range_dates,
};
use crate::ui_components::{format_provider_display_name, quota_measured_at_label};
use crate::{DeskApp, now_epoch_ms};

pub const OVERLAY_REPORT_GEN_BASE: u64 = 1 << 62;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsageFilterMenu {
    Host,
    Provider,
}

#[derive(Clone)]
pub struct UsageOverlayState {
    pub open: bool,
    pub active_tab: UsageOverlayTab,
    pub active_range: UsageOverlayRange,
    pub host_filter: Option<String>,
    pub provider_filter: Option<String>,
    pub open_filter_menu: Option<UsageFilterMenu>,
    pub expanded_accounts: BTreeSet<String>,
    pub loading_limits: bool,
    pub loading_report: bool,
    pub refreshing: bool,
    pub refresh_error: Option<String>,
    pub report_error: Option<String>,
    pub report_seq: u64,
    pub connected_hosts: Vec<UsageFilterOption>,
    pub limits_by_host: BTreeMap<String, (String, RateLimitsResponse)>,
    pub reports_by_host: BTreeMap<String, (String, String, String, UsageReportResponse)>,
    pub scroll_handle: ScrollHandle,
}

impl Default for UsageOverlayState {
    fn default() -> Self {
        Self {
            open: false,
            active_tab: UsageOverlayTab::Limits,
            active_range: UsageOverlayRange::Week,
            host_filter: None,
            provider_filter: None,
            open_filter_menu: None,
            expanded_accounts: BTreeSet::new(),
            loading_limits: false,
            loading_report: false,
            refreshing: false,
            refresh_error: None,
            report_error: None,
            report_seq: 0,
            connected_hosts: Vec::new(),
            limits_by_host: BTreeMap::new(),
            reports_by_host: BTreeMap::new(),
            scroll_handle: ScrollHandle::new(),
        }
    }
}

impl UsageOverlayState {
    pub fn next_report_gen(&mut self) -> u64 {
        self.report_seq = self.report_seq.wrapping_add(1).max(1);
        OVERLAY_REPORT_GEN_BASE | self.report_seq
    }

    pub fn is_overlay_report_gen(&self, request_gen: u64) -> bool {
        request_gen >= OVERLAY_REPORT_GEN_BASE
            && request_gen == (OVERLAY_REPORT_GEN_BASE | self.report_seq)
    }

    pub fn close(&mut self) {
        self.open = false;
        self.open_filter_menu = None;
        self.refresh_error = None;
        self.report_error = None;
    }

    pub fn handle_escape(&mut self) -> bool {
        if self.open_filter_menu.is_some() {
            self.open_filter_menu = None;
            return true;
        }
        if self.open {
            self.close();
            return true;
        }
        false
    }

    pub fn set_connected_hosts(&mut self, hosts: Vec<UsageFilterOption>) {
        self.connected_hosts = hosts;
        if let Some(selected) = self.host_filter.as_deref()
            && !self.host_options().iter().any(|h| h.id == selected)
        {
            self.host_filter = None;
        }
    }

    pub fn apply_limits_result(
        &mut self,
        host_id: &str,
        host_label: &str,
        result: Result<RateLimitsResponse, String>,
    ) {
        self.loading_limits = false;
        self.refreshing = false;
        match result {
            Ok(limits) => {
                self.refresh_error = None;
                self.limits_by_host
                    .insert(host_id.to_string(), (host_label.to_string(), limits));
            }
            Err(err) => {
                self.refresh_error = Some(err);
            }
        }
    }

    pub fn apply_report_result(
        &mut self,
        host_id: &str,
        host_label: &str,
        from: &str,
        to: &str,
        result: Result<UsageReportResponse, String>,
    ) {
        self.loading_report = false;
        match result {
            Ok(report) => {
                self.report_error = None;
                self.reports_by_host.insert(
                    host_id.to_string(),
                    (
                        host_label.to_string(),
                        from.to_string(),
                        to.to_string(),
                        report,
                    ),
                );
            }
            Err(err) => {
                self.report_error = Some(err);
            }
        }
    }

    pub fn can_manual_refresh(&self, connected: bool) -> bool {
        connected
    }

    pub fn host_options(&self) -> Vec<UsageFilterOption> {
        let mut out: Vec<UsageFilterOption> = Vec::new();
        let mut seen: BTreeSet<String> = BTreeSet::new();
        for host in &self.connected_hosts {
            if !host.id.trim().is_empty() && seen.insert(host.id.clone()) {
                out.push(host.clone());
            }
        }
        for (host_id, (label, _)) in &self.limits_by_host {
            if !host_id.trim().is_empty() && seen.insert(host_id.clone()) {
                out.push(UsageFilterOption {
                    id: host_id.clone(),
                    label: label.clone(),
                });
            }
        }
        out
    }

    pub fn provider_options(&self, registry: &ProviderRegistry) -> Vec<UsageFilterOption> {
        let mut out: Vec<UsageFilterOption> = Vec::new();
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut push_provider = |raw: &str, display_override: Option<&str>| {
            let id = registry.normalize_or_raw(raw).to_ascii_lowercase();
            if id.is_empty() || !seen.insert(id.clone()) {
                return;
            }
            let label = display_override
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .unwrap_or_else(|| format_provider_display_name(registry, &id));
            out.push(UsageFilterOption { id, label });
        };

        for (_, limits) in self.limits_by_host.values() {
            if let Some(summary) = limits.summary.as_ref() {
                for entry in &summary.entries {
                    push_provider(&entry.provider, Some(&entry.display_name));
                }
            }
            for win in &limits.windows {
                push_provider(&win.provider, None);
            }
        }
        for (_, _, _, report) in self.reports_by_host.values() {
            if let Some(series) = report.series.get("provider") {
                for item in series {
                    push_provider(&item.key, Some(&item.label));
                }
            }
            for bucket in &report.by_provider {
                push_provider(&bucket.key, Some(&bucket.label));
            }
        }
        out
    }

    pub fn warn_remaining_threshold(&self) -> u8 {
        for (_, limits) in self.limits_by_host.values() {
            if let Some(warn_used) = limits.warn_percent
                && warn_used.is_finite()
            {
                return (100.0 - warn_used.clamp(0.0, 100.0)).round() as u8;
            }
        }
        20
    }

    pub fn build_limit_inputs(
        &self,
        registry: &ProviderRegistry,
        lang: NaraDisplayLang,
    ) -> (Vec<String>, Vec<UsageLimitAccountInput>) {
        let mut provider_order: Vec<String> = Vec::new();
        let mut seen_providers: BTreeSet<String> = BTreeSet::new();
        let mut accounts: Vec<UsageLimitAccountInput> = Vec::new();
        let offset = chrono::FixedOffset::east_opt(local_tz_offset_minutes() * 60);

        for (host_id, (host_label, limits)) in &self.limits_by_host {
            let mut windows_by_account: BTreeMap<(String, String), Vec<&RateLimitWindow>> =
                BTreeMap::new();
            let mut account_order: Vec<(String, String)> = Vec::new();
            let mut seen_accounts: BTreeSet<(String, String)> = BTreeSet::new();

            if let Some(summary) = limits.summary.as_ref() {
                for entry in &summary.entries {
                    let prov = registry
                        .normalize_or_raw(&entry.provider)
                        .to_ascii_lowercase();
                    if !prov.is_empty() && seen_providers.insert(prov.clone()) {
                        provider_order.push(prov.clone());
                    }
                    let key = (prov, entry.account_id.clone());
                    if seen_accounts.insert(key.clone()) {
                        account_order.push(key);
                    }
                }
            }
            for win in &limits.windows {
                let prov = registry
                    .normalize_or_raw(&win.provider)
                    .to_ascii_lowercase();
                if !prov.is_empty() && seen_providers.insert(prov.clone()) {
                    provider_order.push(prov.clone());
                }
                let acc_id = win
                    .account_id
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(win.provider.as_str())
                    .to_string();
                let key = (prov, acc_id);
                if seen_accounts.insert(key.clone()) {
                    account_order.push(key.clone());
                }
                windows_by_account.entry(key).or_default().push(win);
            }

            let billing_map = limits.billing.as_object();
            for (prov, acc_id) in account_order {
                let summary_entry = limits.summary.as_ref().and_then(|s| {
                    s.entries.iter().find(|e| {
                        registry
                            .normalize_or_raw(&e.provider)
                            .eq_ignore_ascii_case(&prov)
                            && e.account_id == acc_id
                    })
                });
                let wins = windows_by_account
                    .remove(&(prov.clone(), acc_id.clone()))
                    .unwrap_or_default();
                let provider_label = summary_entry
                    .map(|e| e.display_name.trim())
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .unwrap_or_else(|| format_provider_display_name(registry, &prov));
                let account_label = summary_entry
                    .and_then(|e| e.account_label.as_deref())
                    .or_else(|| wins.iter().find_map(|w| w.account_label.as_deref()))
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .unwrap_or_else(|| {
                        if acc_id.starts_with("default:") || acc_id.starts_with("host:") {
                            lang.text("내 계정", "My account").to_string()
                        } else {
                            acc_id.clone()
                        }
                    });
                let billing_stopped = billing_map
                    .and_then(|m| m.get(&acc_id))
                    .and_then(|v| v.as_str())
                    .is_some_and(|s| s.eq_ignore_ascii_case("billing_inactive"));
                let unavailable_reason = if billing_stopped {
                    Some("billing_inactive".to_string())
                } else {
                    summary_entry.and_then(|e| e.unavailable_reason.clone())
                };
                let state = summary_entry
                    .map(|e| e.state.clone())
                    .unwrap_or_else(|| "unknown".to_string());
                let remaining_percent = summary_entry.and_then(|e| e.remaining_percent);
                let next_fetch_allowed_at_ms = summary_entry
                    .and_then(|e| e.next_fetch_allowed_at.as_deref())
                    .and_then(parse_rfc3339_ms);

                let window_inputs: Vec<UsageLimitWindowInput> = wins
                    .into_iter()
                    .map(|w| {
                        let measured_raw = w
                            .used_percent_at
                            .as_deref()
                            .filter(|s| !s.trim().is_empty())
                            .or(Some(w.observed_at.as_str()));
                        let measured_at_label =
                            measured_raw.and_then(|s| quota_measured_at_label(s, offset, lang));
                        UsageLimitWindowInput {
                            account_id: acc_id.clone(),
                            account_label: account_label.clone(),
                            provider: prov.clone(),
                            provider_label: provider_label.clone(),
                            host_id: host_id.clone(),
                            host_label: host_label.clone(),
                            window_id: w.window_id.clone(),
                            label: if w.label.trim().is_empty() {
                                w.window_id.clone()
                            } else {
                                w.label.clone()
                            },
                            used_percent: w.used_percent,
                            resets_at_ms: w.resets_at.as_deref().and_then(parse_rfc3339_ms),
                            window_minutes: w.window_minutes,
                            measured_at_label,
                            stale: w.stale,
                        }
                    })
                    .collect();

                accounts.push(UsageLimitAccountInput {
                    account_id: acc_id,
                    account_label,
                    provider: prov,
                    provider_label,
                    host_id: host_id.clone(),
                    host_label: host_label.clone(),
                    state,
                    unavailable_reason,
                    remaining_percent,
                    next_fetch_allowed_at_ms,
                    windows: window_inputs,
                });
            }
        }
        (provider_order, accounts)
    }

    pub fn build_report_inputs(&self, registry: &ProviderRegistry) -> Vec<UsageReportInput> {
        let mut out: Vec<UsageReportInput> = Vec::new();
        for (host_id, (host_label, _, _, report)) in &self.reports_by_host {
            let provider_series = match report.series.get("provider") {
                Some(items) if !items.is_empty() => items
                    .iter()
                    .map(|item| UsageReportSeriesInput {
                        key: registry.normalize_or_raw(&item.key).to_ascii_lowercase(),
                        label: if item.label.trim().is_empty() {
                            format_provider_display_name(registry, &item.key)
                        } else {
                            item.label.clone()
                        },
                        tokens: item.tokens,
                        resolved_cost_usd: item.resolved_cost_usd,
                        cost_status: item.cost_status.clone(),
                        unpriced_turns: item.unpriced_turns,
                        daily_tokens: item.daily_tokens.clone(),
                        daily_resolved_cost_usd: item.daily_resolved_cost_usd.clone(),
                    })
                    .collect(),
                _ => report
                    .by_provider
                    .iter()
                    .map(|b| {
                        let resolved = b.totals.resolved_cost_usd.or(b.totals.known_cost_usd);
                        let status = if !b.totals.cost_status.is_empty() {
                            b.totals.cost_status.clone()
                        } else if b.totals.unpriced_turns > 0 && resolved.is_none() {
                            "unknown".to_string()
                        } else {
                            "known".to_string()
                        };
                        UsageReportSeriesInput {
                            key: registry.normalize_or_raw(&b.key).to_ascii_lowercase(),
                            label: if b.label.trim().is_empty() {
                                format_provider_display_name(registry, &b.key)
                            } else {
                                b.label.clone()
                            },
                            tokens: b.totals.total_tokens,
                            resolved_cost_usd: resolved,
                            cost_status: status,
                            unpriced_turns: b.totals.unpriced_turns,
                            daily_tokens: Vec::new(),
                            daily_resolved_cost_usd: Vec::new(),
                        }
                    })
                    .collect(),
            };
            let model_series = match report.series.get("model") {
                Some(items) if !items.is_empty() => items
                    .iter()
                    .map(|item| UsageReportSeriesInput {
                        key: item.key.clone(),
                        label: item.label.clone(),
                        tokens: item.tokens,
                        resolved_cost_usd: item.resolved_cost_usd,
                        cost_status: item.cost_status.clone(),
                        unpriced_turns: item.unpriced_turns,
                        daily_tokens: item.daily_tokens.clone(),
                        daily_resolved_cost_usd: item.daily_resolved_cost_usd.clone(),
                    })
                    .collect(),
                _ => report
                    .by_model
                    .iter()
                    .map(|b| {
                        let resolved = b.totals.resolved_cost_usd.or(b.totals.known_cost_usd);
                        let status = if !b.totals.cost_status.is_empty() {
                            b.totals.cost_status.clone()
                        } else if b.totals.unpriced_turns > 0 && resolved.is_none() {
                            "unknown".to_string()
                        } else {
                            "known".to_string()
                        };
                        UsageReportSeriesInput {
                            key: b.key.clone(),
                            label: b.label.clone(),
                            tokens: b.totals.total_tokens,
                            resolved_cost_usd: resolved,
                            cost_status: status,
                            unpriced_turns: b.totals.unpriced_turns,
                            daily_tokens: Vec::new(),
                            daily_resolved_cost_usd: Vec::new(),
                        }
                    })
                    .collect(),
            };
            let days = if !report.days.is_empty() {
                report.days.clone()
            } else {
                report.by_day.iter().map(|b| b.key.clone()).collect()
            };
            let cache_tokens = report
                .totals
                .cache_read_tokens
                .saturating_add(report.totals.cache_write_tokens);
            out.push(UsageReportInput {
                host_id: host_id.clone(),
                host_label: host_label.clone(),
                days,
                provider_series,
                model_series,
                total_tokens: report.totals.total_tokens,
                input_tokens: report.totals.input_tokens,
                output_tokens: report.totals.output_tokens,
                cache_tokens,
                resolved_cost_usd: report
                    .totals
                    .resolved_cost_usd
                    .or(report.totals.known_cost_usd),
                cost_status: report.totals.cost_status.clone(),
                unpriced_turns: report.totals.unpriced_turns,
                previous_total_tokens: report.previous_totals.total_tokens,
                previous_resolved_cost_usd: report
                    .previous_totals
                    .resolved_cost_usd
                    .or(report.previous_totals.known_cost_usd),
                previous_cost_status: report.previous_totals.cost_status.clone(),
            });
        }
        out
    }

    pub fn stale_banner_message(&self, lang: NaraDisplayLang) -> Option<String> {
        let stale_hosts: Vec<String> = self
            .limits_by_host
            .iter()
            .filter(|(host_id, _)| {
                self.host_filter
                    .as_deref()
                    .is_none_or(|f| f == host_id.as_str())
            })
            .filter(|(_, (_, limits))| {
                limits.windows.iter().any(|w| {
                    w.stale
                        && self
                            .provider_filter
                            .as_deref()
                            .is_none_or(|p| w.provider.eq_ignore_ascii_case(p))
                })
            })
            .map(|(_, (label, _))| label.clone())
            .collect();

        if self.refresh_error.is_some() {
            if !stale_hosts.is_empty() {
                let joined = stale_hosts.join(", ");
                return Some(match lang {
                    NaraDisplayLang::Ko => format!(
                        "{joined} 한도를 새로고침하지 못했어요. 마지막으로 확인한 값을 보여 줘요."
                    ),
                    NaraDisplayLang::En => format!(
                        "Could not refresh limits for {joined}. Showing the last checked values."
                    ),
                });
            }
            return Some(
                lang.text(
                    "사용량을 새로고침하지 못했어요. 마지막으로 확인한 값을 보여 줘요.",
                    "Could not refresh usage. Showing the last checked values.",
                )
                .to_string(),
            );
        }
        if matches!(
            self.active_tab,
            UsageOverlayTab::Cost | UsageOverlayTab::Tokens
        ) && self.report_error.is_some()
        {
            return Some(
                lang.text(
                    "사용량 리포트를 새로고침하지 못했어요. 마지막으로 확인한 값을 보여 줘요.",
                    "Could not refresh the usage report. Showing the last checked values.",
                )
                .to_string(),
            );
        }
        if !stale_hosts.is_empty() {
            let joined = stale_hosts.join(", ");
            return Some(match lang {
                NaraDisplayLang::Ko => format!(
                    "{joined} 한도를 새로고침하지 못했어요. 마지막으로 확인한 값을 보여 줘요."
                ),
                NaraDisplayLang::En => format!(
                    "Could not refresh limits for {joined}. Showing the last checked values."
                ),
            });
        }
        None
    }
}

pub fn parse_rfc3339_ms(raw: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(raw.trim())
        .ok()
        .map(|dt| dt.timestamp_millis())
}

pub fn current_usage_report_query(range: UsageOverlayRange) -> UsageReportQuery {
    let today = local_today_civil();
    let (from, to) = usage_range_dates(range, today.year, today.month, today.day);
    UsageReportQuery {
        from: Some(from),
        to: Some(to),
        project_id: None,
        tz_offset_minutes: Some(local_tz_offset_minutes()),
    }
}

impl DeskApp {
    pub(crate) fn current_usage_host(&self) -> (String, String) {
        let host_id = self
            .active_host_destination()
            .map(str::to_string)
            .unwrap_or_else(|| "local".to_string());
        let host_label = self.host_place();
        (host_id, host_label)
    }

    pub(crate) fn open_usage_overlay(&mut self, cx: &mut Context<Self>) {
        let (host_id, host_label) = self.current_usage_host();
        self.usage_overlay.open = true;
        self.usage_overlay.open_filter_menu = None;
        self.usage_overlay
            .set_connected_hosts(vec![UsageFilterOption {
                id: host_id,
                label: host_label,
            }]);
        self.refresh_usage_overlay(cx);
        cx.notify();
    }

    pub(crate) fn close_usage_overlay(&mut self, cx: &mut Context<Self>) {
        self.usage_overlay.close();
        cx.notify();
    }

    pub(crate) fn refresh_usage_overlay(&mut self, cx: &mut Context<Self>) {
        let (host_id, host_label) = self.current_usage_host();
        self.usage_overlay
            .set_connected_hosts(vec![UsageFilterOption {
                id: host_id,
                label: host_label,
            }]);
        if !self
            .usage_overlay
            .can_manual_refresh(self.surface_state.connection.connected)
        {
            self.usage_overlay.refreshing = false;
            self.usage_overlay.refresh_error = Some(
                self.display_lang
                    .text(
                        "서버와 연결이 끊겨 있어요.",
                        "Disconnected from the server.",
                    )
                    .to_string(),
            );
            cx.notify();
            return;
        }
        self.usage_overlay.refreshing = true;
        self.usage_overlay.loading_limits = self.usage_overlay.limits_by_host.is_empty();
        self.usage_overlay.loading_report = self.usage_overlay.reports_by_host.is_empty();
        self.backend.refresh_usage_limits();
        let request_gen = self.usage_overlay.next_report_gen();
        let query = current_usage_report_query(self.usage_overlay.active_range);
        self.backend.load_usage_report(request_gen, query);
        cx.notify();
    }

    pub(crate) fn render_usage_overlay(
        &self,
        palette: &'static ThemePalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.usage_overlay.open {
            return None;
        }
        let lang = self.display_lang;
        let viewport = window.viewport_size();
        let viewport_w = f32::from(viewport.width);
        let viewport_h = f32::from(viewport.height);
        let registry = &self.provider_accounts_state.registry;
        let hosts = self.usage_overlay.host_options();
        let providers = self.usage_overlay.provider_options(registry);
        let header = self.render_usage_overlay_header(&hosts, &providers, palette, lang, cx);
        let body = self.render_usage_overlay_body(registry, palette, lang, cx);
        let modal = render_usage_overlay_shell(
            header.into_any_element(),
            body.into_any_element(),
            viewport_w,
            viewport_h,
            palette,
        )
        .id("usage-overlay-modal")
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        });

        Some(
            div()
                .id("usage-overlay-backdrop")
                .absolute()
                .top_0()
                .right_0()
                .bottom_0()
                .left_0()
                .bg(rgba(palette.scrim))
                .flex()
                .items_center()
                .justify_center()
                .p(px(space::S4U))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.close_usage_overlay(cx);
                    }),
                )
                .child(modal)
                .into_any_element(),
        )
    }

    fn render_usage_overlay_header(
        &self,
        hosts: &[UsageFilterOption],
        providers: &[UsageFilterOption],
        palette: &'static ThemePalette,
        lang: NaraDisplayLang,
        cx: &mut Context<Self>,
    ) -> Div {
        let host_label = self
            .usage_overlay
            .host_filter
            .as_deref()
            .and_then(|id| hosts.iter().find(|h| h.id == id).map(|h| h.label.as_str()))
            .unwrap_or_else(|| lang.text("전체 컴퓨터", "All computers"));
        let provider_label = self
            .usage_overlay
            .provider_filter
            .as_deref()
            .and_then(|id| {
                providers
                    .iter()
                    .find(|p| p.id == id)
                    .map(|p| p.label.as_str())
            })
            .unwrap_or_else(|| lang.text("전체 AI", "All AI"));

        let host_filter_btn = render_filter_dropdown(
            FilterDropdownSpec {
                trigger_el: div().id("usage-overlay-host-filter-btn"),
                menu_el: div().id("usage-overlay-host-filter-menu"),
                menu_id: "usage-overlay-host-filter-menu",
                label: host_label,
                is_open: self.usage_overlay.open_filter_menu == Some(UsageFilterMenu::Host),
                menu_kind: UsageFilterMenu::Host,
                selected_id: self.usage_overlay.host_filter.as_deref(),
                all_label: lang.text("전체 컴퓨터", "All computers"),
                options: hosts,
                show_provider_marks: false,
            },
            palette,
            cx,
        );

        let provider_filter_btn = render_filter_dropdown(
            FilterDropdownSpec {
                trigger_el: div().id("usage-overlay-provider-filter-btn"),
                menu_el: div().id("usage-overlay-provider-filter-menu"),
                menu_id: "usage-overlay-provider-filter-menu",
                label: provider_label,
                is_open: self.usage_overlay.open_filter_menu == Some(UsageFilterMenu::Provider),
                menu_kind: UsageFilterMenu::Provider,
                selected_id: self.usage_overlay.provider_filter.as_deref(),
                all_label: lang.text("전체 AI", "All AI"),
                options: providers,
                show_provider_marks: true,
            },
            palette,
            cx,
        );

        let mut tabs = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .p(px(space::legacy::PX3))
            .rounded(px(radius::MD))
            .bg(rgb(palette.lift))
            .gap(px(space::S0_5U));
        for tab in UsageOverlayTab::ALL {
            let selected = self.usage_overlay.active_tab == tab;
            let tab_el = match tab {
                UsageOverlayTab::Limits => div().id("usage-overlay-tab-limits"),
                UsageOverlayTab::Cost => div().id("usage-overlay-tab-cost"),
                UsageOverlayTab::Tokens => div().id("usage-overlay-tab-tokens"),
            };
            tabs = tabs.child(
                tab_el
                    .h(px(component_size::CONTROL_SM))
                    .px(px(space::S3U))
                    .rounded(px(radius::SM))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(type_scale::UI))
                    .font_weight(if selected {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .bg(if selected {
                        rgb(palette.s3)
                    } else {
                        rgb(palette.lift)
                    })
                    .text_color(if selected {
                        rgb(palette.fg)
                    } else {
                        rgb(palette.fg3)
                    })
                    .hover(|s| s.text_color(rgb(palette.fg)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.usage_overlay.open_filter_menu = None;
                        this.usage_overlay.active_tab = tab;
                        if matches!(tab, UsageOverlayTab::Cost | UsageOverlayTab::Tokens) {
                            let request_gen = this.usage_overlay.next_report_gen();
                            let query = current_usage_report_query(this.usage_overlay.active_range);
                            this.backend.load_usage_report(request_gen, query);
                        }
                        cx.notify();
                    }))
                    .child(tab.label(lang)),
            );
        }

        let refreshing = self.usage_overlay.refreshing;
        let refresh_btn = div()
            .id("usage-overlay-refresh-btn")
            .size(px(component_size::CONTROL_MD))
            .flex_shrink_0()
            .rounded(px(radius::MD))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(|s| s.bg(rgba(palette.hov)))
            .child(icon_svg(
                IconName::Refresh,
                component_size::ICON_MD,
                Hsla::from(rgb(if refreshing { palette.fg } else { palette.fg2 })),
            ))
            .on_click(cx.listener(|this, _, _, cx| {
                this.usage_overlay.open_filter_menu = None;
                this.refresh_usage_overlay(cx);
            }));

        let close_btn = div()
            .id("usage-overlay-close-btn")
            .size(px(component_size::CONTROL_MD))
            .flex_shrink_0()
            .rounded(px(radius::MD))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(|s| s.bg(rgba(palette.hov)))
            .child(icon_svg(
                IconName::Close,
                component_size::ICON_MD,
                Hsla::from(rgb(palette.fg2)),
            ))
            .on_click(cx.listener(|this, _, _, cx| {
                this.close_usage_overlay(cx);
            }));

        div()
            .w_full()
            .flex_shrink_0()
            .px(px(space::S2U))
            .pb(px(space::S3U))
            .flex()
            .items_center()
            .gap(px(space::S2U))
            .child(
                div()
                    .flex_1()
                    .min_w(px(nara_layout::ZERO_PX))
                    .text_size(px(type_scale::H2))
                    .line_height(px(type_scale::LH_H2))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg))
                    .whitespace_nowrap()
                    .child(lang.text("사용량", "Usage")),
            )
            .child(host_filter_btn)
            .child(provider_filter_btn)
            .child(tabs)
            .child(refresh_btn)
            .child(close_btn)
    }

    fn render_usage_overlay_body(
        &self,
        registry: &ProviderRegistry,
        palette: &'static ThemePalette,
        lang: NaraDisplayLang,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let content = match self.usage_overlay.active_tab {
            UsageOverlayTab::Limits => self.render_limits_tab(registry, palette, lang, cx),
            UsageOverlayTab::Cost | UsageOverlayTab::Tokens => {
                self.render_report_tab(registry, self.usage_overlay.active_tab, palette, lang, cx)
            }
        };

        let stale_banner = self
            .usage_overlay
            .stale_banner_message(lang)
            .map(|msg| render_usage_stale_banner(msg, palette).id("usage-overlay-stale-banner"));

        div()
            .id("usage-overlay-body-scroll")
            .flex_1()
            .min_h(px(nara_layout::ZERO_PX))
            .overflow_y_scroll()
            .track_scroll(&self.usage_overlay.scroll_handle)
            .px(px(space::S2U))
            .pb(px(space::S6U))
            .flex()
            .flex_col()
            .gap(px(space::S4U))
            .child(content)
            .children(stale_banner)
    }

    fn render_limits_tab(
        &self,
        registry: &ProviderRegistry,
        palette: &'static ThemePalette,
        lang: NaraDisplayLang,
        cx: &mut Context<Self>,
    ) -> Div {
        if self.usage_overlay.loading_limits && self.usage_overlay.limits_by_host.is_empty() {
            return render_usage_loading_skeleton(palette);
        }
        let (provider_order, accounts) = self.usage_overlay.build_limit_inputs(registry, lang);
        let warn_threshold = self.usage_overlay.warn_remaining_threshold();
        let now_ms = i64::try_from(now_epoch_ms()).unwrap_or(i64::MAX);
        let groups = group_limit_accounts(
            &provider_order,
            &accounts,
            self.usage_overlay.host_filter.as_deref(),
            self.usage_overlay.provider_filter.as_deref(),
            warn_threshold,
            now_ms,
            lang,
        );

        if groups.is_empty() {
            let empty_text = if self.usage_overlay.host_filter.is_some() {
                lang.text(
                    "이 컴퓨터에는 한도를 볼 계정이 없어요.",
                    "No accounts with limits on this computer.",
                )
            } else {
                lang.text(
                    "아직 확인할 사용량 한도가 없어요.",
                    "No usage limits available yet.",
                )
            };
            return div()
                .w_full()
                .py(px(space::S8U))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(type_scale::BODY))
                .text_color(rgb(palette.fg3))
                .child(empty_text);
        }

        let mut show_pace_caption = false;
        let show_host_in_account =
            self.usage_overlay.host_filter.is_none() && self.usage_overlay.host_options().len() > 1;
        let mut root = div().w_full().flex().flex_col().gap(px(space::S6U));

        for group in groups {
            let mut section = div().w_full().flex().flex_col().gap(px(space::S2U)).child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(space::S2U))
                    .child(provider_mark(&group.provider, component_size::ICON_LG))
                    .child(
                        div()
                            .text_size(px(type_scale::BODY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child(group.provider_label.clone()),
                    ),
            );

            for (idx, acc) in group.accounts.iter().enumerate() {
                let is_primary = idx == 0;
                let expanded = is_primary
                    || self
                        .usage_overlay
                        .expanded_accounts
                        .contains(&acc.accordion_key);
                let subtitle = if show_host_in_account && !acc.host_label.trim().is_empty() {
                    Some(acc.host_label.clone())
                } else {
                    None
                };

                if is_primary {
                    let mut header = div()
                        .w_full()
                        .min_h(px(component_size::CONTROL_SM))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S2U))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .text_size(px(type_scale::UI))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(palette.fg2))
                                        .child(acc.account_label.clone()),
                                )
                                .children(subtitle.map(|sub| {
                                    div()
                                        .text_size(px(type_scale::XS2))
                                        .text_color(rgb(palette.fg3))
                                        .child(sub)
                                })),
                        );
                    if acc.windows.is_empty()
                        && let Some(status) = acc.status_label.as_deref()
                    {
                        header = header.child(
                            div()
                                .px(px(space::S2U))
                                .h(px(space::S6U))
                                .rounded(px(radius::SM))
                                .bg(rgb(palette.lift))
                                .flex()
                                .items_center()
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg2))
                                .child(status.to_string()),
                        );
                    }
                    section = section.child(header);
                } else {
                    let key = acc.accordion_key.clone();
                    let mut row = div()
                        .id(gpui::SharedString::from(format!("usage-acc-{key}")))
                        .w_full()
                        .min_h(px(component_size::CONTROL_MD))
                        .px(px(space::S2U))
                        .rounded(px(radius::MD))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S2U))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgba(palette.hov)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.usage_overlay.expanded_accounts.remove(&key) {
                                this.usage_overlay.expanded_accounts.insert(key.clone());
                            }
                            cx.notify();
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(nara_layout::ZERO_PX))
                                .flex()
                                .items_center()
                                .gap(px(space::S2U))
                                .child(
                                    div()
                                        .text_size(px(type_scale::UI))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(palette.fg))
                                        .child(acc.account_label.clone()),
                                )
                                .children(subtitle.map(|sub| {
                                    div()
                                        .text_size(px(type_scale::XS2))
                                        .text_color(rgb(palette.fg3))
                                        .child(sub)
                                })),
                        );

                    let mut trailing = div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(space::S2U));
                    if !expanded {
                        if let Some(status) = acc.status_label.as_deref() {
                            trailing = trailing.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(space::S1U))
                                    .text_size(px(type_scale::XS2))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.fg2))
                                    .child(status.to_string()),
                            );
                        }
                        if let Some(lowest) = acc.lowest_remaining_percent {
                            trailing = trailing.child(
                                div()
                                    .text_size(px(type_scale::XS2))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(if lowest == 0 {
                                        palette.failed
                                    } else {
                                        palette.fg2
                                    }))
                                    .child(match lang {
                                        NaraDisplayLang::Ko => format!("{lowest}% 남음"),
                                        NaraDisplayLang::En => format!("{lowest}% left"),
                                    }),
                            );
                        }
                    }
                    trailing = trailing.child(icon_svg(
                        if expanded {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        },
                        component_size::ICON_MD,
                        Hsla::from(rgb(palette.fg4)),
                    ));
                    row = row.child(trailing);
                    section = section.child(row);
                }

                if expanded {
                    if acc.windows.is_empty() {
                        if !is_primary {
                            let status = acc
                                .status_label
                                .as_deref()
                                .unwrap_or_else(|| lang.text("아직 몰라요", "Not measured yet"));
                            section = section.child(
                                render_usage_lift_card(
                                    gpui::SharedString::from(format!(
                                        "usage-empty-win-{}",
                                        acc.accordion_key
                                    )),
                                    palette,
                                )
                                .child(
                                    div()
                                        .text_size(px(type_scale::UI))
                                        .text_color(rgb(palette.fg2))
                                        .child(status.to_string()),
                                ),
                            );
                        }
                    } else {
                        let mut grid = div().w_full().flex().flex_wrap().gap(px(space::S2U));
                        for (w_idx, win) in acc.windows.iter().enumerate() {
                            if win.pace_tick_ratio.is_some() {
                                show_pace_caption = true;
                            }
                            let card = render_desktop_limit_card(
                                gpui::SharedString::from(format!(
                                    "usage-win-{}-{w_idx}",
                                    acc.accordion_key
                                )),
                                win,
                                palette,
                                lang,
                            );
                            grid = grid.child(card);
                        }
                        section = section.child(grid);
                    }
                }
            }

            root = root.child(section);
        }

        if show_pace_caption {
            root = root.child(
                div()
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .text_color(rgb(palette.fg3))
                    .child(lang.text(
                        "세로 눈금은 초기화까지 남은 시간이에요. 막대가 눈금보다 길면 여유가 있어요.",
                        "The vertical tick marks remaining time until reset. Bars longer than the tick have headroom.",
                    )),
            );
        }
        root
    }

    fn render_report_tab(
        &self,
        registry: &ProviderRegistry,
        tab: UsageOverlayTab,
        palette: &'static ThemePalette,
        lang: NaraDisplayLang,
        cx: &mut Context<Self>,
    ) -> Div {
        let is_tokens = tab == UsageOverlayTab::Tokens;
        let range = self.usage_overlay.active_range;

        let mut range_picker = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .p(px(space::legacy::PX3))
            .rounded(px(radius::MD))
            .bg(rgb(palette.lift))
            .gap(px(space::S0_5U));
        for option in UsageOverlayRange::ALL {
            let selected = range == option;
            let range_el = match option {
                UsageOverlayRange::Day => div().id("usage-overlay-range-day"),
                UsageOverlayRange::Week => div().id("usage-overlay-range-week"),
                UsageOverlayRange::Month => div().id("usage-overlay-range-month"),
            };
            range_picker = range_picker.child(
                range_el
                    .h(px(component_size::CONTROL_SM))
                    .px(px(space::S3U))
                    .rounded(px(radius::SM))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(type_scale::UI))
                    .font_weight(if selected {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .bg(if selected {
                        rgb(palette.s3)
                    } else {
                        rgb(palette.lift)
                    })
                    .text_color(if selected {
                        rgb(palette.fg)
                    } else {
                        rgb(palette.fg3)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.usage_overlay.active_range = option;
                        this.usage_overlay.loading_report = true;
                        let request_gen = this.usage_overlay.next_report_gen();
                        let query = current_usage_report_query(option);
                        this.backend.load_usage_report(request_gen, query);
                        cx.notify();
                    }))
                    .child(option.label(lang)),
            );
        }

        if self.usage_overlay.loading_report && self.usage_overlay.reports_by_host.is_empty() {
            return div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(space::S4U))
                .child(div().flex().justify_end().child(range_picker))
                .child(render_usage_loading_skeleton(palette));
        }

        let report_inputs = self.usage_overlay.build_report_inputs(registry);
        let view = aggregate_usage_report(
            &report_inputs,
            tab,
            range,
            self.usage_overlay.host_filter.as_deref(),
            self.usage_overlay.provider_filter.as_deref(),
            lang,
        );

        let mut root = div().w_full().flex().flex_col().gap(px(space::S4U));

        if !view.has_records {
            return root
                .child(div().flex().justify_end().child(range_picker))
                .child(
                    div()
                        .w_full()
                        .py(px(space::S8U))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(type_scale::BODY))
                        .text_color(rgb(palette.fg3))
                        .child(lang.text(
                            "여기에는 아직 사용 기록이 없어요.",
                            "No usage records here yet.",
                        )),
                );
        }

        let mut total_block = div()
            .flex()
            .flex_wrap()
            .items_baseline()
            .gap(px(space::S3U))
            .child(
                div()
                    .text_size(px(type_scale::HERO))
                    .line_height(px(type_scale::LH_HERO))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg))
                    .child(view.total_text.clone()),
            );
        if let Some(cmp) = view.comparison_text.as_deref() {
            total_block = total_block.child(
                div()
                    .text_size(px(type_scale::UI))
                    .text_color(rgb(palette.fg3))
                    .child(cmp.to_string()),
            );
        }

        root = root.child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S3U))
                .child(total_block)
                .child(range_picker),
        );

        if is_tokens && !view.token_parts.is_empty() {
            let mut parts_row = div().w_full().flex().flex_wrap().gap(px(space::S4U));
            for (label, value) in &view.token_parts {
                parts_row = parts_row.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(space::S1_5U))
                        .text_size(px(type_scale::UI))
                        .child(div().text_color(rgb(palette.fg3)).child(label.clone()))
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(palette.fg))
                                .child(value.clone()),
                        ),
                );
            }
            root = root.child(parts_row);
        }

        if !view.daily_points.is_empty() {
            let mut chart_box = div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(space::S2U))
                .child(render_usage_daily_bars(&view.daily_points, palette));
            if let Some(caption) = view.peak_caption.as_deref() {
                chart_box = chart_box.child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .child(caption.to_string()),
                );
            }
            root = root.child(chart_box);
        }

        let mut cards = div().w_full().flex().flex_wrap().gap(px(space::S2U));
        for card in &view.provider_cards {
            let mut el = render_usage_lift_card(
                gpui::SharedString::from(format!("usage-rep-{}-{}", tab.slug(), card.provider)),
                palette,
            )
            .flex_1()
            .min_w(px(nara_layout::USAGE_CARD_MIN_WIDTH_PX))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(space::S2U))
                    .child(provider_mark(&card.provider, component_size::ICON_LG))
                    .child(
                        div()
                            .text_size(px(type_scale::UI))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.fg2))
                            .child(card.provider_label.clone()),
                    ),
            )
            .child(
                div()
                    .text_size(px(type_scale::HERO))
                    .line_height(px(type_scale::LH_HERO))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg))
                    .child(card.value_text.clone()),
            );

            if let Some(ratio) = card.bar_ratio {
                el = el.child(render_usage_cost_bar(ratio, palette));
            }

            if !card.models.is_empty() {
                let mut model_list = div()
                    .w_full()
                    .pt(px(space::S1U))
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U));
                for model in &card.models {
                    model_list = model_list.child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(space::S3U))
                            .text_size(px(type_scale::UI))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(nara_layout::ZERO_PX))
                                    .truncate()
                                    .text_color(rgb(palette.fg2))
                                    .child(model.label.clone()),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_color(rgb(if model.is_unpriced {
                                        palette.fg3
                                    } else {
                                        palette.fg
                                    }))
                                    .child(model.value_text.clone()),
                            ),
                    );
                }
                el = el.child(model_list);
            }
            cards = cards.child(el);
        }
        root = root.child(cards);

        if !is_tokens && view.has_unpriced {
            root = root.child(
                div()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg3))
                    .child(lang.text(
                        "가격을 모르는 모델은 합계에서 뺐어요.",
                        "Models with unknown pricing are excluded from totals.",
                    )),
            );
        }

        let footnote = if is_tokens {
            lang.text(
                "캐시는 앞에서 읽은 글을 다시 쓴 양이에요.",
                "Cache counts tokens reused from earlier turns.",
            )
        } else {
            lang.text(
                "구독은 API 값으로 셈했어요.",
                "Subscriptions are estimated using API pricing.",
            )
        };
        root.child(
            div()
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg3))
                .child(footnote),
        )
    }
}

fn render_desktop_limit_card(
    id: impl Into<gpui::ElementId>,
    win: &desk_ui_kit::nara::UsageLimitWindowView,
    palette: &ThemePalette,
    lang: NaraDisplayLang,
) -> gpui::Stateful<Div> {
    let mut header = div()
        .w_full()
        .flex()
        .items_baseline()
        .justify_between()
        .gap(px(space::S3U))
        .child(
            div()
                .flex_1()
                .min_w(px(nara_layout::ZERO_PX))
                .truncate()
                .text_size(px(type_scale::UI))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.fg2))
                .child(win.label.clone()),
        );
    if let Some(measured) = win.measured_at_label.as_deref() {
        header = header.child(
            div()
                .flex_shrink_0()
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg3))
                .whitespace_nowrap()
                .child(measured.to_string()),
        );
    }

    let value_label = match win.remaining_percent {
        Some(pct) => match lang {
            NaraDisplayLang::Ko => format!("{pct}% 남음"),
            NaraDisplayLang::En => format!("{pct}% left"),
        },
        None => lang.text("아직 몰라요", "Not measured yet").to_string(),
    };

    let mut value_row = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(space::S2U))
        .child(
            div()
                .text_size(px(type_scale::HERO))
                .line_height(px(type_scale::LH_HERO))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(if win.is_exhausted {
                    palette.failed
                } else {
                    palette.fg
                }))
                .child(value_label),
        );

    if win.is_near_limit {
        value_row = value_row.child(
            div()
                .flex()
                .items_center()
                .gap(px(space::S1U))
                .text_size(px(type_scale::UI))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.fg2))
                .child(icon_svg(
                    IconName::Alert,
                    component_size::ICON_MD,
                    Hsla::from(rgb(palette.fg2)),
                ))
                .child(lang.text("곧 차요", "Almost full")),
        );
    }

    if let Some(reset) = win.resets_countdown.as_deref() {
        value_row = value_row.child(
            div()
                .ml_auto()
                .child(render_usage_reset_badge(reset.to_string(), palette)),
        );
    }

    render_usage_lift_card(id, palette)
        .flex_1()
        .min_w(px(nara_layout::USAGE_CARD_MIN_WIDTH_PX))
        .child(header)
        .child(value_row)
        .children(render_usage_limit_bar(
            win.remaining_percent,
            win.pace_tick_ratio,
            palette,
        ))
}

struct FilterDropdownSpec<'a> {
    trigger_el: gpui::Stateful<Div>,
    menu_el: gpui::Stateful<Div>,
    menu_id: &'static str,
    label: &'a str,
    is_open: bool,
    menu_kind: UsageFilterMenu,
    selected_id: Option<&'a str>,
    all_label: &'static str,
    options: &'a [UsageFilterOption],
    show_provider_marks: bool,
}

fn render_filter_dropdown(
    spec: FilterDropdownSpec<'_>,
    palette: &'static ThemePalette,
    cx: &mut Context<DeskApp>,
) -> Div {
    let FilterDropdownSpec {
        trigger_el,
        menu_el,
        menu_id,
        label,
        is_open,
        menu_kind,
        selected_id,
        all_label,
        options,
        show_provider_marks,
    } = spec;
    let trigger = trigger_el
        .h(px(component_size::CONTROL_MD))
        .max_w(px(USAGE_FILTER_MAX_WIDTH_PX))
        .pl(px(space::S3U))
        .pr(px(space::S2U))
        .rounded(px(radius::MD))
        .bg(rgb(if is_open { palette.s2 } else { palette.lift }))
        .hover(|s| s.bg(rgb(palette.s2)))
        .flex()
        .items_center()
        .gap(px(space::S1U))
        .cursor_pointer()
        .on_click(cx.listener(move |this, _, _, cx| {
            this.usage_overlay.open_filter_menu =
                if this.usage_overlay.open_filter_menu == Some(menu_kind) {
                    None
                } else {
                    Some(menu_kind)
                };
            cx.notify();
        }))
        .child(
            div()
                .min_w(px(nara_layout::ZERO_PX))
                .truncate()
                .text_size(px(type_scale::UI))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(if is_open { palette.fg } else { palette.fg2 }))
                .child(label.to_string()),
        )
        .child(icon_svg(
            IconName::ChevronDown,
            component_size::ICON_MD,
            Hsla::from(rgb(palette.fg4)),
        ));

    let mut wrap = div().relative().flex_shrink_0().child(trigger);

    if is_open {
        let mut menu = menu_el
            .absolute()
            .top(px(component_size::CONTROL_MD + space::S1U))
            .right_0()
            .w(px(USAGE_FILTER_MENU_WIDTH_PX))
            .p(px(space::S1U))
            .rounded(px(radius::LG))
            .bg(rgb(palette.s2))
            .shadow(palette.lift_2())
            .flex()
            .flex_col()
            .gap(px(space::S0_5U));

        let all_selected = selected_id.is_none();
        menu = menu.child(
            div()
                .id(gpui::SharedString::from(format!("{menu_id}-all")))
                .w_full()
                .min_h(px(component_size::CONTROL_MD))
                .px(px(space::S2_5U))
                .rounded(px(radius::MD))
                .flex()
                .items_center()
                .justify_between()
                .cursor_pointer()
                .hover(|s| s.bg(rgba(palette.hov)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    match menu_kind {
                        UsageFilterMenu::Host => this.usage_overlay.host_filter = None,
                        UsageFilterMenu::Provider => this.usage_overlay.provider_filter = None,
                    }
                    this.usage_overlay.open_filter_menu = None;
                    cx.notify();
                }))
                .child(
                    div()
                        .text_size(px(type_scale::UI))
                        .text_color(rgb(palette.fg))
                        .child(all_label),
                )
                .when(all_selected, |row| {
                    row.child(icon_svg(
                        IconName::Check,
                        component_size::ICON_MD,
                        Hsla::from(rgb(palette.fg2)),
                    ))
                }),
        );

        for opt in options {
            let opt_id = opt.id.clone();
            let opt_label = opt.label.clone();
            let selected = selected_id == Some(opt.id.as_str());
            let mut item = div()
                .id(gpui::SharedString::from(format!("{menu_id}-{}", opt.id)))
                .w_full()
                .min_h(px(component_size::CONTROL_MD))
                .px(px(space::S2_5U))
                .rounded(px(radius::MD))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .cursor_pointer()
                .hover(|s| s.bg(rgba(palette.hov)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    match menu_kind {
                        UsageFilterMenu::Host => {
                            this.usage_overlay.host_filter = Some(opt_id.clone());
                        }
                        UsageFilterMenu::Provider => {
                            this.usage_overlay.provider_filter = Some(opt_id.clone());
                        }
                    }
                    this.usage_overlay.open_filter_menu = None;
                    cx.notify();
                }));
            let mut left = div()
                .flex_1()
                .min_w(px(nara_layout::ZERO_PX))
                .flex()
                .items_center()
                .gap(px(space::S2U));
            if show_provider_marks {
                left = left.child(provider_mark(&opt.id, component_size::ICON_MD));
            }
            left = left.child(
                div()
                    .min_w(px(nara_layout::ZERO_PX))
                    .truncate()
                    .text_size(px(type_scale::UI))
                    .text_color(rgb(palette.fg))
                    .child(opt_label),
            );
            item = item.child(left);
            if selected {
                item = item.child(icon_svg(
                    IconName::Check,
                    component_size::ICON_MD,
                    Hsla::from(rgb(palette.fg2)),
                ));
            }
            menu = menu.child(item);
        }
        wrap = wrap.child(menu);
    }

    wrap
}

#[cfg(test)]
mod tests {
    use super::*;
    use desk_protocol::provider_accounts::{SubscriptionEntry, SubscriptionSummary};
    use desk_protocol::{RateLimitWindow, TokenCountsSummary, UsageSeriesRecord};

    #[test]
    fn deserializes_limits_and_report_with_nara_wave2_fields() {
        let limits: RateLimitsResponse = serde_json::from_str(
            r#"{
                "windows": [{
                    "provider": "claude",
                    "accountId": "acc-1",
                    "accountLabel": "내 계정",
                    "windowId": "five_hour",
                    "label": "5시간 세션",
                    "status": "ok",
                    "usedPercent": 29.0,
                    "usedPercentAt": "2026-12-28T04:00:00Z",
                    "resetsAt": "2026-12-28T07:00:00Z",
                    "windowMinutes": 300,
                    "observedAt": "2026-12-28T04:00:00Z",
                    "stale": false
                }],
                "warnPercent": 80,
                "billing": {},
                "summary": {
                    "refreshAfterSeconds": 60,
                    "entries": [{
                        "provider": "codex",
                        "accountId": "acc-2",
                        "displayName": "Codex",
                        "accountLabel": "예비 계정",
                        "source": "subscription",
                        "state": "needs_login",
                        "remainingPercent": null,
                        "observedAt": null,
                        "resetsAt": null,
                        "windowId": null,
                        "unavailableReason": "auth_failed",
                        "nextFetchAllowedAt": "2026-12-28T09:00:00Z"
                    }]
                }
            }"#,
        )
        .expect("deserialize limits");
        assert_eq!(limits.windows[0].window_minutes, Some(300));
        assert_eq!(
            limits.windows[0].used_percent_at.as_deref(),
            Some("2026-12-28T04:00:00Z")
        );
        let entry = &limits.summary.as_ref().unwrap().entries[0];
        assert_eq!(entry.unavailable_reason.as_deref(), Some("auth_failed"));
        assert_eq!(
            entry.next_fetch_allowed_at.as_deref(),
            Some("2026-12-28T09:00:00Z")
        );

        let report: UsageReportResponse = serde_json::from_str(
            r#"{
                "from": "2026-12-22",
                "to": "2026-12-28",
                "days": ["2026-12-28"],
                "totals": {
                    "totalTokens": 1200,
                    "resolvedCostUsd": null,
                    "costStatus": "unknown",
                    "unpricedTurns": 2
                },
                "previousTotals": {
                    "totalTokens": 400,
                    "resolvedCostUsd": 0.5,
                    "costStatus": "known"
                },
                "series": {
                    "provider": [{
                        "key": "local-llm",
                        "label": "Local",
                        "tokens": 1200,
                        "resolvedCostUsd": null,
                        "costStatus": "unknown",
                        "unpricedTurns": 2,
                        "dailyTokens": [1200],
                        "dailyResolvedCostUsd": [null]
                    }]
                }
            }"#,
        )
        .expect("deserialize report");
        assert_eq!(report.totals.cost_status, "unknown");
        assert_eq!(report.totals.resolved_cost_usd, None);
        assert_eq!(report.previous_totals.total_tokens, 400);
        assert_eq!(report.series["provider"][0].cost_status, "unknown");
    }

    #[test]
    fn stale_banner_persists_across_all_tabs_and_close_clears_transient_error() {
        let mut state = UsageOverlayState::default();
        state.open = true;
        state.set_connected_hosts(vec![UsageFilterOption {
            id: "local".to_string(),
            label: "로컬 · 이 Mac".to_string(),
        }]);
        state.apply_limits_result(
            "local",
            "로컬 · 이 Mac",
            Ok(RateLimitsResponse {
                summary: Some(SubscriptionSummary {
                    refresh_after_seconds: 60,
                    entries: vec![SubscriptionEntry {
                        provider: "claude".to_string(),
                        account_id: "a1".to_string(),
                        display_name: "Claude".to_string(),
                        account_label: Some("내 계정".to_string()),
                        source: "subscription".to_string(),
                        state: "ok".to_string(),
                        remaining_percent: Some(65),
                        observed_at: None,
                        resets_at: None,
                        window_id: None,
                        unavailable_reason: None,
                        validity: None,
                        next_fetch_allowed_at: Some("2099-01-01T00:00:00Z".to_string()),
                        manual_refresh_allowed: None,
                        min_interval_seconds: None,
                    }],
                }),
                windows: vec![RateLimitWindow {
                    provider: "claude".to_string(),
                    account_id: Some("a1".to_string()),
                    account_label: Some("내 계정".to_string()),
                    window_id: "five_hour".to_string(),
                    status: "ok".to_string(),
                    used_percent: Some(35.0),
                    used_percent_at: None,
                    resets_at: None,
                    window_minutes: Some(300),
                    observed_at: "2026-12-28T04:00:00Z".to_string(),
                    label: "5시간 세션".to_string(),
                    stale: false,
                }],
                warn_percent: Some(80.0),
                billing: serde_json::json!({}),
            }),
        );
        state.apply_report_result(
            "local",
            "로컬 · 이 Mac",
            "2026-12-28",
            "2026-12-28",
            Ok(UsageReportResponse {
                totals: TokenCountsSummary {
                    total_tokens: 500,
                    ..Default::default()
                },
                series: BTreeMap::from([(
                    "provider".to_string(),
                    vec![UsageSeriesRecord {
                        key: "claude".to_string(),
                        label: "Claude".to_string(),
                        tokens: 500,
                        resolved_cost_usd: Some(1.2),
                        cost_status: "known".to_string(),
                        ..Default::default()
                    }],
                )]),
                ..Default::default()
            }),
        );
        assert!(state.can_manual_refresh(true));
        assert!(!state.can_manual_refresh(false));

        state.apply_limits_result("local", "로컬 · 이 Mac", Err("network down".to_string()));
        assert!(state.limits_by_host.contains_key("local"));
        for tab in UsageOverlayTab::ALL {
            state.active_tab = tab;
            assert!(
                state.stale_banner_message(NaraDisplayLang::Ko).is_some(),
                "missing stale banner on tab {tab:?}"
            );
        }

        state.open_filter_menu = Some(UsageFilterMenu::Host);
        assert!(state.handle_escape());
        assert!(state.open);
        assert_eq!(state.open_filter_menu, None);

        assert!(state.handle_escape());
        assert!(!state.open);
        assert_eq!(state.refresh_error, None);
        assert_eq!(state.report_error, None);
    }
}
