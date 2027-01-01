use std::collections::{BTreeMap, BTreeSet};

use desk_protocol::{
    ProviderAccountWithStatus, ProviderRegistry, RateLimitWindow, RateLimitsResponse,
    UsageReportQuery, UsageReportResponse,
};
use gpui::{
    AnyElement, Context, Div, FontWeight, Hsla, InteractiveElement, IntoElement, MouseButton,
    ParentElement, ScrollHandle, Stateful, StatefulInteractiveElement, Styled, Window, deferred,
    div, prelude::FluentBuilder, px, rgb, rgba,
};

use crate::icons::{IconName, icon_svg, provider_mark};
use crate::reports_pane::{local_today_civil, local_tz_offset_minutes};
use crate::theme::{ThemePalette, component_size, nara_layout, radius, space, type_scale};
use crate::ui_components::nara::{
    NaraDisplayLang, USAGE_FILTER_MAX_WIDTH_PX, USAGE_FILTER_MENU_WIDTH_PX,
    UsageAccountReportSeriesInput, UsageFilterOption, UsageGroupMode, UsageLimitAccountInput,
    UsageLimitWindowInput, UsageOverlayRange, UsageOverlayTab, UsageReportInput,
    UsageReportSeriesInput, aggregate_usage_account_report, aggregate_usage_report,
    flatten_limit_accounts, format_remaining_percent_label, format_used_percent_pair,
    group_limit_accounts, mask_account_id_hint, previous_calendar_week_dates,
    primary_usable_account_index, quota_origin_label, quota_scope_label, render_usage_cost_bar,
    render_usage_daily_bars, render_usage_lift_card, render_usage_limit_bar_with_state,
    render_usage_loading_skeleton, render_usage_overlay_shell, render_usage_quota_origin_badge,
    render_usage_reset_badge, render_usage_stale_banner, usage_range_dates,
};
use crate::ui_components::{
    format_provider_display_name, quota_measured_at_label_at, quota_reset_label_at,
};
use crate::{DeskApp, now_epoch_ms};

pub const OVERLAY_REPORT_GEN_BASE: u64 = 1 << 62;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsageFilterMenu {
    Host,
    Provider,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct UsageReportCacheKey {
    pub host_id: String,
    pub from: String,
    pub to: String,
    pub provider_filter: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingOverlayReport {
    pub host_id: String,
    pub host_label: String,
    pub connection_gen: u64,
    pub from: String,
    pub to: String,
    pub provider_filter: Option<String>,
    pub is_prior_week: bool,
}

#[derive(Clone)]
pub struct UsageOverlayState {
    pub open: bool,
    pub active_tab: UsageOverlayTab,
    pub active_range: UsageOverlayRange,
    pub group_mode: UsageGroupMode,
    pub selected_account_key: Option<String>,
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
    pub active_report_request_gen: Option<u64>,
    pub active_prior_week_request_gen: Option<u64>,
    pub active_host_id: String,
    pub active_connection_gen: u64,
    pub connected_hosts: Vec<UsageFilterOption>,
    pub limits_by_host: BTreeMap<String, (String, RateLimitsResponse)>,
    pub report_cache: BTreeMap<UsageReportCacheKey, (String, UsageReportResponse)>,
    pub prior_week_cache: BTreeMap<UsageReportCacheKey, UsageReportResponse>,
    pub pending_reports: BTreeMap<u64, PendingOverlayReport>,
    pub scroll_handle: ScrollHandle,
}

impl Default for UsageOverlayState {
    fn default() -> Self {
        Self {
            open: false,
            active_tab: UsageOverlayTab::Limits,
            active_range: UsageOverlayRange::Week,
            group_mode: UsageGroupMode::Provider,
            selected_account_key: None,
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
            active_report_request_gen: None,
            active_prior_week_request_gen: None,
            active_host_id: String::new(),
            active_connection_gen: 0,
            connected_hosts: Vec::new(),
            limits_by_host: BTreeMap::new(),
            report_cache: BTreeMap::new(),
            prior_week_cache: BTreeMap::new(),
            pending_reports: BTreeMap::new(),
            scroll_handle: ScrollHandle::new(),
        }
    }
}

impl UsageOverlayState {
    pub fn next_report_gen(&mut self) -> u64 {
        self.report_seq = self.report_seq.wrapping_add(1).max(1);
        OVERLAY_REPORT_GEN_BASE | self.report_seq
    }

    pub fn begin_report_request(
        &mut self,
        host_id: String,
        host_label: String,
        connection_gen: u64,
        from: String,
        to: String,
        provider_filter: Option<String>,
        is_prior_week: bool,
    ) -> u64 {
        let request_gen = self.next_report_gen();
        if is_prior_week {
            self.active_prior_week_request_gen = Some(request_gen);
        } else {
            self.active_report_request_gen = Some(request_gen);
            self.report_error = None;
        }
        self.pending_reports.insert(
            request_gen,
            PendingOverlayReport {
                host_id,
                host_label,
                connection_gen,
                from,
                to,
                provider_filter: normalize_provider_filter(provider_filter.as_deref()),
                is_prior_week,
            },
        );
        request_gen
    }

    #[cfg(test)]
    pub fn is_overlay_report_gen(&self, request_gen: u64) -> bool {
        request_gen >= OVERLAY_REPORT_GEN_BASE && self.pending_reports.contains_key(&request_gen)
    }

    pub fn close(&mut self) {
        self.open = false;
        self.open_filter_menu = None;
        self.selected_account_key = None;
        self.refresh_error = None;
        self.report_error = None;
        self.loading_limits = false;
        self.loading_report = false;
        self.refreshing = false;
        self.active_report_request_gen = None;
        self.active_prior_week_request_gen = None;
    }

    pub fn handle_escape(&mut self) -> bool {
        if self.open_filter_menu.is_some() {
            self.open_filter_menu = None;
            return true;
        }
        if self.selected_account_key.is_some() {
            self.selected_account_key = None;
            return true;
        }
        if self.open {
            self.close();
            return true;
        }
        false
    }

    pub fn sync_host_context(&mut self, host_id: &str, host_label: &str, connection_gen: u64) {
        let host_changed = !self.active_host_id.is_empty() && self.active_host_id != host_id;
        let gen_changed =
            self.active_connection_gen != 0 && self.active_connection_gen != connection_gen;
        if host_changed || gen_changed {
            self.pending_reports.clear();
            self.active_report_request_gen = None;
            self.active_prior_week_request_gen = None;
            self.loading_limits = false;
            self.loading_report = false;
            self.refreshing = false;
        }
        self.active_host_id = host_id.to_string();
        self.active_connection_gen = connection_gen;
        self.set_connected_hosts(vec![UsageFilterOption {
            id: host_id.to_string(),
            label: host_label.to_string(),
        }]);
        if host_changed {
            self.loading_limits = !self.limits_by_host.contains_key(host_id);
            self.loading_report = !self.has_cached_report_for_active_range();
        }
    }

    pub fn set_connected_hosts(&mut self, hosts: Vec<UsageFilterOption>) {
        let connected_ids: BTreeSet<String> = hosts
            .iter()
            .filter(|h| !h.id.trim().is_empty())
            .map(|h| h.id.clone())
            .collect();
        self.connected_hosts = hosts;
        self.limits_by_host
            .retain(|host_id, _| connected_ids.contains(host_id));
        self.report_cache
            .retain(|key, _| connected_ids.contains(&key.host_id));
        self.prior_week_cache
            .retain(|key, _| connected_ids.contains(&key.host_id));
        if let Some(selected) = self.host_filter.as_deref()
            && !self.host_options().iter().any(|h| h.id == selected)
        {
            self.host_filter = None;
        }
    }

    fn connected_host_ids(&self) -> BTreeSet<&str> {
        self.connected_hosts
            .iter()
            .filter(|h| !h.id.trim().is_empty())
            .map(|h| h.id.as_str())
            .collect()
    }

    pub fn apply_limits_result(
        &mut self,
        host_id: &str,
        host_label: &str,
        result: Result<RateLimitsResponse, String>,
    ) {
        let conn_gen = self.active_connection_gen;
        self.apply_limits_result_for(host_id, host_label, conn_gen, conn_gen, result);
    }

    pub fn apply_limits_result_for(
        &mut self,
        host_id: &str,
        host_label: &str,
        request_conn_gen: u64,
        current_conn_gen: u64,
        result: Result<RateLimitsResponse, String>,
    ) -> bool {
        if request_conn_gen != current_conn_gen {
            return false;
        }
        if !self.active_host_id.is_empty() && host_id != self.active_host_id {
            return false;
        }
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
        true
    }

    pub fn apply_pending_report_result(
        &mut self,
        request_gen: u64,
        response_conn_gen: u64,
        current_conn_gen: u64,
        result: Result<UsageReportResponse, String>,
    ) -> bool {
        let Some(pending) = self.pending_reports.remove(&request_gen) else {
            return false;
        };
        if response_conn_gen != pending.connection_gen || response_conn_gen != current_conn_gen {
            return false;
        }
        if !self.active_host_id.is_empty() && pending.host_id != self.active_host_id {
            return false;
        }
        if pending.is_prior_week {
            if self.active_prior_week_request_gen != Some(request_gen) {
                return false;
            }
            if let Ok(report) = result {
                self.prior_week_cache.insert(
                    UsageReportCacheKey {
                        host_id: pending.host_id,
                        from: pending.from,
                        to: pending.to,
                        provider_filter: pending.provider_filter,
                    },
                    report,
                );
            }
            self.active_prior_week_request_gen = None;
            return true;
        }
        if self.active_report_request_gen != Some(request_gen) {
            return false;
        }
        match result {
            Ok(report) => {
                self.report_cache.insert(
                    UsageReportCacheKey {
                        host_id: pending.host_id,
                        from: pending.from,
                        to: pending.to,
                        provider_filter: pending.provider_filter,
                    },
                    (pending.host_label, report),
                );
                self.loading_report = false;
                self.report_error = None;
                self.active_report_request_gen = None;
            }
            Err(err) => {
                self.loading_report = false;
                self.report_error = Some(err);
                self.active_report_request_gen = None;
            }
        }
        true
    }

    pub fn apply_report_result(
        &mut self,
        host_id: &str,
        host_label: &str,
        from: &str,
        to: &str,
        result: Result<UsageReportResponse, String>,
    ) {
        self.apply_report_result_scoped(host_id, host_label, from, to, None, result);
    }

    pub fn apply_report_result_scoped(
        &mut self,
        host_id: &str,
        host_label: &str,
        from: &str,
        to: &str,
        provider_filter: Option<&str>,
        result: Result<UsageReportResponse, String>,
    ) {
        self.loading_report = false;
        match result {
            Ok(report) => {
                self.report_error = None;
                self.report_cache.insert(
                    UsageReportCacheKey {
                        host_id: host_id.to_string(),
                        from: from.to_string(),
                        to: to.to_string(),
                        provider_filter: normalize_provider_filter(provider_filter),
                    },
                    (host_label.to_string(), report),
                );
            }
            Err(err) => {
                self.report_error = Some(err);
            }
        }
    }

    pub fn has_cached_report_for_active_range(&self) -> bool {
        let (from, to) = active_report_dates(self.active_range);
        let scoped_prov = normalize_provider_filter(self.provider_filter.as_deref());
        let connected_ids = self.connected_host_ids();
        self.report_cache.keys().any(|key| {
            connected_ids.contains(key.host_id.as_str())
                && key.from == from
                && key.to == to
                && (key.provider_filter == scoped_prov || key.provider_filter.is_none())
                && self.host_filter.as_deref().is_none_or(|h| key.host_id == h)
        })
    }

    pub fn can_manual_refresh(&self, connected: bool) -> bool {
        connected && !self.refreshing
    }

    pub fn host_options(&self) -> Vec<UsageFilterOption> {
        let mut out: Vec<UsageFilterOption> = Vec::new();
        let mut seen: BTreeSet<String> = BTreeSet::new();
        for host in &self.connected_hosts {
            if !host.id.trim().is_empty() && seen.insert(host.id.clone()) {
                out.push(host.clone());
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

        let connected_ids = self.connected_host_ids();
        for (host_id, (_, limits)) in &self.limits_by_host {
            if !connected_ids.contains(host_id.as_str()) {
                continue;
            }
            if let Some(summary) = limits.summary.as_ref() {
                for entry in &summary.entries {
                    push_provider(&entry.provider, Some(&entry.display_name));
                }
            }
            for win in &limits.windows {
                push_provider(&win.provider, None);
            }
        }
        for (key, (_, report)) in &self.report_cache {
            if !connected_ids.contains(key.host_id.as_str()) {
                continue;
            }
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

    pub fn min_cooldown_wait_seconds(
        &self,
        registry: &ProviderRegistry,
        provider_accounts: &[ProviderAccountWithStatus],
        now_ms: i64,
        lang: NaraDisplayLang,
    ) -> Option<i64> {
        let (_, accounts) = self.build_limit_inputs(registry, provider_accounts, lang);
        let refreshable: Vec<&UsageLimitAccountInput> = accounts
            .iter()
            .filter(|a| self.host_filter.as_deref().is_none_or(|h| a.host_id == h))
            .filter(|a| {
                self.provider_filter
                    .as_deref()
                    .is_none_or(|p| a.provider.eq_ignore_ascii_case(p))
            })
            .filter(|a| !a.host_disconnected && !a.billing_inactive)
            .collect();
        if refreshable.is_empty() {
            return None;
        }
        let mut min_wait_ms: Option<i64> = None;
        for acc in refreshable {
            let next_ms = acc.next_fetch_allowed_at_ms?;
            if next_ms <= now_ms {
                return None;
            }
            let wait = next_ms.saturating_sub(now_ms);
            min_wait_ms = Some(min_wait_ms.map_or(wait, |cur| cur.min(wait)));
        }
        min_wait_ms.map(|ms| (ms + 999) / 1_000)
    }

    pub fn build_limit_inputs(
        &self,
        registry: &ProviderRegistry,
        provider_accounts: &[ProviderAccountWithStatus],
        lang: NaraDisplayLang,
    ) -> (Vec<String>, Vec<UsageLimitAccountInput>) {
        let mut provider_order: Vec<String> = Vec::new();
        let mut seen_providers: BTreeSet<String> = BTreeSet::new();
        let mut accounts: Vec<UsageLimitAccountInput> = Vec::new();
        let now_ms = i64::try_from(now_epoch_ms()).unwrap_or(i64::MAX);
        let now_secs = now_ms / 1_000;
        let connected_ids = self.connected_host_ids();

        for (host_id, (host_label, limits)) in &self.limits_by_host {
            if !connected_ids.contains(host_id.as_str()) {
                continue;
            }
            let host_disconnected = false;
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

            for (prov, acc_id) in account_order {
                let summary_entry = limits.summary.as_ref().and_then(|s| {
                    s.entries.iter().find(|e| {
                        registry
                            .normalize_or_raw(&e.provider)
                            .eq_ignore_ascii_case(&prov)
                            && e.account_id == acc_id
                    })
                });
                let account_status = provider_accounts.iter().find(|item| {
                    registry
                        .normalize_or_raw(&item.account.provider_kind)
                        .eq_ignore_ascii_case(&prov)
                        && item.account.id == acc_id
                });
                let wins = windows_by_account
                    .remove(&(prov.clone(), acc_id.clone()))
                    .unwrap_or_default();
                let provider_label = summary_entry
                    .map(|e| e.display_name.trim())
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .unwrap_or_else(|| format_provider_display_name(registry, &prov));
                let account_label =
                    crate::provider_accounts_view::resolve_usage_account_display_name(
                        registry,
                        provider_accounts,
                        account_status,
                        summary_entry.and_then(|e| e.account_label.as_deref()),
                        wins.iter().filter_map(|w| w.account_label.as_deref()),
                        &acc_id,
                        lang,
                    );

                let billing_inactive = account_status.is_some_and(|item| {
                    item.status.failure_class.as_deref() == Some("billing_inactive")
                });
                let unavailable_reason = summary_entry.and_then(|e| e.unavailable_reason.clone());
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
                            .map(str::trim)
                            .filter(|s| !s.is_empty());
                        let measured_at_label = measured_raw
                            .and_then(|s| quota_measured_at_label_at(s, now_secs, None, lang));
                        let resets_at_ms = w.resets_at.as_deref().and_then(parse_rfc3339_ms);
                        let resets_at_label = w
                            .resets_at
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .and_then(|s| quota_reset_label_at(s, now_secs, None, lang));
                        let expired = w.status.eq_ignore_ascii_case("expired")
                            || resets_at_ms.is_some_and(|ms| ms <= now_ms);
                        let is_limited = w.status.eq_ignore_ascii_case("limited")
                            || w.status.eq_ignore_ascii_case("restricted");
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
                            resets_at_ms,
                            resets_at_label,
                            window_minutes: w.window_minutes,
                            measured_at_label,
                            stale: w.stale,
                            expired,
                            is_limited,
                            quota_origin: w.quota_origin.map(|o| o.as_str().to_string()),
                            quota_scope: w.quota_scope.map(|s| s.as_str().to_string()),
                            shared_pool_id: w.shared_pool_id.clone(),
                            remaining_is_zero: w.remaining_is_zero,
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
                    host_disconnected,
                    billing_inactive,
                    state,
                    unavailable_reason,
                    remaining_percent,
                    next_fetch_allowed_at_ms,
                    quota_origin: summary_entry
                        .and_then(|e| e.quota_origin)
                        .map(|o| o.as_str().to_string()),
                    quota_scope: summary_entry
                        .and_then(|e| e.quota_scope)
                        .map(|s| s.as_str().to_string()),
                    shared_pool_id: summary_entry.and_then(|e| e.shared_pool_id.clone()),
                    shared_account_count: summary_entry.and_then(|e| e.shared_account_count),
                    remaining_is_zero: summary_entry.and_then(|e| e.remaining_is_zero),
                    windows: window_inputs,
                });
            }
        }
        (provider_order, accounts)
    }

    pub fn build_report_inputs(&self, registry: &ProviderRegistry) -> Vec<UsageReportInput> {
        self.build_report_inputs_with_accounts(registry, &[], NaraDisplayLang::Ko)
    }

    pub fn build_report_inputs_with_accounts(
        &self,
        registry: &ProviderRegistry,
        provider_accounts: &[ProviderAccountWithStatus],
        lang: NaraDisplayLang,
    ) -> Vec<UsageReportInput> {
        let (from, to) = active_report_dates(self.active_range);
        let active_provider = normalize_provider_filter(self.provider_filter.as_deref());
        let prior_week_dates = if self.active_range == UsageOverlayRange::Week {
            let today = local_today_civil();
            Some(previous_calendar_week_dates(
                today.year,
                today.month,
                today.day,
            ))
        } else {
            None
        };

        let connected_ids = self.connected_host_ids();
        let mut host_ids: BTreeSet<String> = BTreeSet::new();
        for key in self.report_cache.keys() {
            if key.from == from && key.to == to && connected_ids.contains(key.host_id.as_str()) {
                host_ids.insert(key.host_id.clone());
            }
        }

        let mut out: Vec<UsageReportInput> = Vec::new();
        for host_id in host_ids {
            let exact_key = UsageReportCacheKey {
                host_id: host_id.clone(),
                from: from.clone(),
                to: to.clone(),
                provider_filter: active_provider.clone(),
            };
            let fallback_key = UsageReportCacheKey {
                host_id: host_id.clone(),
                from: from.clone(),
                to: to.clone(),
                provider_filter: None,
            };
            let (used_scope, (host_label, report)) =
                if let Some(entry) = self.report_cache.get(&exact_key) {
                    (active_provider.clone(), entry)
                } else if active_provider.is_some()
                    && let Some(entry) = self.report_cache.get(&fallback_key)
                {
                    (None, entry)
                } else {
                    continue;
                };

            let by_provider_tokens: BTreeMap<String, (i64, i64, i64)> = report
                .by_provider
                .iter()
                .map(|b| {
                    let pkey = registry.normalize_or_raw(&b.key).to_ascii_lowercase();
                    let cache = b
                        .totals
                        .cache_read_tokens
                        .saturating_add(b.totals.cache_write_tokens);
                    (
                        pkey,
                        (b.totals.input_tokens, b.totals.shown_output_tokens(), cache),
                    )
                })
                .collect();

            let provider_series = match report.series.get("provider") {
                Some(items) if !items.is_empty() => items
                    .iter()
                    .map(|item| {
                        let pkey = registry.normalize_or_raw(&item.key).to_ascii_lowercase();
                        let (in_tok, out_tok, cache_tok) =
                            by_provider_tokens.get(&pkey).copied().unwrap_or((0, 0, 0));
                        UsageReportSeriesInput {
                            key: pkey,
                            label: if item.label.trim().is_empty() {
                                format_provider_display_name(registry, &item.key)
                            } else {
                                item.label.clone()
                            },
                            tokens: item.tokens,
                            unknown_token_turns: item.unknown_token_turns,
                            input_tokens: in_tok,
                            output_tokens: out_tok,
                            cache_tokens: cache_tok,
                            cost_usd: item.cost_usd,
                            resolved_cost_usd: item.resolved_cost_usd,
                            cost_status: item.cost_status.clone(),
                            unpriced_turns: item.unpriced_turns,
                            daily_tokens: item.daily_tokens.clone(),
                            daily_cost_usd: item.daily_cost_usd.clone(),
                            daily_resolved_cost_usd: item.daily_resolved_cost_usd.clone(),
                        }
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
                        let cache = b
                            .totals
                            .cache_read_tokens
                            .saturating_add(b.totals.cache_write_tokens);
                        UsageReportSeriesInput {
                            key: registry.normalize_or_raw(&b.key).to_ascii_lowercase(),
                            label: if b.label.trim().is_empty() {
                                format_provider_display_name(registry, &b.key)
                            } else {
                                b.label.clone()
                            },
                            tokens: b.totals.total_tokens,
                            unknown_token_turns: b.totals.unknown_token_turns,
                            input_tokens: b.totals.input_tokens,
                            output_tokens: b.totals.shown_output_tokens(),
                            cache_tokens: cache,
                            cost_usd: b.totals.cost_usd,
                            resolved_cost_usd: resolved,
                            cost_status: status,
                            unpriced_turns: b.totals.unpriced_turns,
                            daily_tokens: Vec::new(),
                            daily_cost_usd: Vec::new(),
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
                        unknown_token_turns: item.unknown_token_turns,
                        input_tokens: 0,
                        output_tokens: 0,
                        cache_tokens: 0,
                        cost_usd: item.cost_usd,
                        resolved_cost_usd: item.resolved_cost_usd,
                        cost_status: item.cost_status.clone(),
                        unpriced_turns: item.unpriced_turns,
                        daily_tokens: item.daily_tokens.clone(),
                        daily_cost_usd: item.daily_cost_usd.clone(),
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
                        let cache = b
                            .totals
                            .cache_read_tokens
                            .saturating_add(b.totals.cache_write_tokens);
                        UsageReportSeriesInput {
                            key: b.key.clone(),
                            label: b.label.clone(),
                            tokens: b.totals.total_tokens,
                            unknown_token_turns: b.totals.unknown_token_turns,
                            input_tokens: b.totals.input_tokens,
                            output_tokens: b.totals.shown_output_tokens(),
                            cache_tokens: cache,
                            cost_usd: b.totals.cost_usd,
                            resolved_cost_usd: resolved,
                            cost_status: status,
                            unpriced_turns: b.totals.unpriced_turns,
                            daily_tokens: Vec::new(),
                            daily_cost_usd: Vec::new(),
                            daily_resolved_cost_usd: Vec::new(),
                        }
                    })
                    .collect(),
            };

            let model_provider_hints = build_model_provider_hints(report, registry);
            let days = if !report.days.is_empty() {
                report.days.clone()
            } else {
                report.by_day.iter().map(|b| b.key.clone()).collect()
            };
            let cache_tokens = report
                .totals
                .cache_read_tokens
                .saturating_add(report.totals.cache_write_tokens);

            let (
                prev_tokens,
                prev_unknown_tokens,
                prev_cost_usd,
                prev_resolved,
                prev_status,
                prev_unpriced,
            ) = if let Some((prev_from, prev_to)) = prior_week_dates.as_ref() {
                let prior_key = UsageReportCacheKey {
                    host_id: host_id.clone(),
                    from: prev_from.clone(),
                    to: prev_to.clone(),
                    provider_filter: used_scope.clone(),
                };
                if let Some(prev_rep) = self.prior_week_cache.get(&prior_key) {
                    (
                        prev_rep.totals.total_tokens,
                        prev_rep.totals.unknown_token_turns,
                        prev_rep.totals.cost_usd,
                        prev_rep
                            .totals
                            .resolved_cost_usd
                            .or(prev_rep.totals.known_cost_usd),
                        prev_rep.totals.cost_status.clone(),
                        prev_rep.totals.unpriced_turns,
                    )
                } else {
                    (0, 0, 0.0, None, "no_data".to_string(), 0)
                }
            } else {
                (
                    report.previous_totals.total_tokens,
                    report.previous_totals.unknown_token_turns,
                    report.previous_totals.cost_usd,
                    report
                        .previous_totals
                        .resolved_cost_usd
                        .or(report.previous_totals.known_cost_usd),
                    report.previous_totals.cost_status.clone(),
                    report.previous_totals.unpriced_turns,
                )
            };

            let mut daily_by_acc: BTreeMap<(String, String), BTreeMap<String, (i64, f64)>> =
                BTreeMap::new();
            for row in &report.daily_by_account {
                let rp = registry
                    .normalize_or_raw(&row.provider)
                    .to_ascii_lowercase();
                let key = (rp, row.account_id.clone());
                let cost = row
                    .totals
                    .resolved_cost_usd
                    .or(row.totals.known_cost_usd)
                    .unwrap_or(row.totals.cost_usd);
                daily_by_acc
                    .entry(key)
                    .or_default()
                    .insert(row.date.clone(), (row.totals.total_tokens, cost));
            }

            let account_series: Vec<UsageAccountReportSeriesInput> =
                if !report.by_account.is_empty() {
                    report
                        .by_account
                        .iter()
                        .map(|b| {
                            let bp = registry.normalize_or_raw(&b.provider).to_ascii_lowercase();
                            let key = (bp.clone(), b.account_id.clone());
                            let day_map = daily_by_acc.get(&key);
                            let daily_tokens = days
                                .iter()
                                .map(|d| day_map.and_then(|m| m.get(d)).map_or(0, |(t, _)| *t))
                                .collect();
                            let daily_cost_usd = days
                                .iter()
                                .map(|d| day_map.and_then(|m| m.get(d)).map_or(0.0, |(_, c)| *c))
                                .collect();
                            let cache = b
                                .totals
                                .cache_read_tokens
                                .saturating_add(b.totals.cache_write_tokens);
                            let matched_account = provider_accounts.iter().find(|item| {
                                registry
                                    .normalize_or_raw(&item.account.provider_kind)
                                    .eq_ignore_ascii_case(&bp)
                                    && item.account.id == b.account_id
                            });
                            let label =
                                crate::provider_accounts_view::resolve_usage_account_display_name(
                                    registry,
                                    provider_accounts,
                                    matched_account,
                                    Some(b.label.as_str()),
                                    std::iter::empty(),
                                    &b.account_id,
                                    lang,
                                );
                            UsageAccountReportSeriesInput {
                                host_id: host_id.clone(),
                                provider: bp,
                                account_id: b.account_id.clone(),
                                label,
                                account_source: b.account_source.clone(),
                                tokens: b.totals.total_tokens,
                                unknown_token_turns: b.totals.unknown_token_turns,
                                input_tokens: b.totals.input_tokens,
                                output_tokens: b.totals.shown_output_tokens(),
                                cache_tokens: cache,
                                turns: b.totals.turns,
                                cost_usd: b.totals.cost_usd,
                                resolved_cost_usd: b
                                    .totals
                                    .resolved_cost_usd
                                    .or(b.totals.known_cost_usd),
                                cost_status: b.totals.cost_status.clone(),
                                unpriced_turns: b.totals.unpriced_turns,
                                daily_tokens,
                                daily_cost_usd,
                            }
                        })
                        .collect()
                } else {
                    report
                        .account_series
                        .iter()
                        .map(|s| {
                            let sp = s
                                .provider
                                .as_deref()
                                .or_else(|| s.key.split(':').next())
                                .unwrap_or_default();
                            let norm_p = registry.normalize_or_raw(sp).to_ascii_lowercase();
                            let acc_id = s.account_id.clone().unwrap_or_else(|| s.key.clone());
                            let matched_account = provider_accounts.iter().find(|item| {
                                registry
                                    .normalize_or_raw(&item.account.provider_kind)
                                    .eq_ignore_ascii_case(&norm_p)
                                    && item.account.id == acc_id
                            });
                            let label =
                                crate::provider_accounts_view::resolve_usage_account_display_name(
                                    registry,
                                    provider_accounts,
                                    matched_account,
                                    Some(s.label.as_str()),
                                    std::iter::empty(),
                                    &acc_id,
                                    lang,
                                );
                            UsageAccountReportSeriesInput {
                                host_id: host_id.clone(),
                                provider: norm_p,
                                account_id: acc_id,
                                label,
                                account_source: s.account_source.clone(),
                                tokens: s.tokens,
                                unknown_token_turns: s.unknown_token_turns,
                                input_tokens: 0,
                                output_tokens: 0,
                                cache_tokens: 0,
                                turns: s.turns,
                                cost_usd: s.cost_usd,
                                resolved_cost_usd: s.resolved_cost_usd,
                                cost_status: s.cost_status.clone(),
                                unpriced_turns: s.unpriced_turns,
                                daily_tokens: s.daily_tokens.clone(),
                                daily_cost_usd: s.daily_cost_usd.clone(),
                            }
                        })
                        .collect()
                };

            out.push(UsageReportInput {
                host_id: host_id.clone(),
                host_label: host_label.clone(),
                scoped_provider: used_scope,
                days,
                provider_series,
                account_series,
                model_series,
                model_provider_hints,
                total_tokens: report.totals.total_tokens,
                input_tokens: report.totals.input_tokens,
                output_tokens: report.totals.shown_output_tokens(),
                cache_tokens,
                cost_usd: report.totals.cost_usd,
                resolved_cost_usd: report
                    .totals
                    .resolved_cost_usd
                    .or(report.totals.known_cost_usd),
                cost_status: report.totals.cost_status.clone(),
                unpriced_turns: report.totals.unpriced_turns,
                previous_total_tokens: prev_tokens,
                previous_unknown_token_turns: prev_unknown_tokens,
                previous_cost_usd: prev_cost_usd,
                previous_resolved_cost_usd: prev_resolved,
                previous_cost_status: prev_status,
                previous_unpriced_turns: prev_unpriced,
            });
        }
        out
    }

    pub fn clear_transient_errors(&mut self) {
        self.refresh_error = None;
        self.report_error = None;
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

fn normalize_provider_filter(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase)
}

fn build_model_provider_hints(
    report: &UsageReportResponse,
    registry: &ProviderRegistry,
) -> BTreeMap<String, String> {
    let mut candidate: BTreeMap<String, Option<String>> = BTreeMap::new();
    for session in &report.top_sessions {
        let model = session.model.trim();
        let prov = registry
            .normalize_or_raw(&session.provider)
            .to_ascii_lowercase();
        if model.is_empty() || prov.is_empty() {
            continue;
        }
        candidate
            .entry(model.to_string())
            .and_modify(|existing| {
                if existing.as_deref() != Some(prov.as_str()) {
                    *existing = None;
                }
            })
            .or_insert(Some(prov));
    }
    candidate
        .into_iter()
        .filter_map(|(model, prov)| prov.map(|p| (model, p)))
        .collect()
}

pub fn active_report_dates(range: UsageOverlayRange) -> (String, String) {
    let today = local_today_civil();
    usage_range_dates(range, today.year, today.month, today.day)
}

pub fn parse_rfc3339_ms(raw: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(raw.trim())
        .ok()
        .map(|dt| dt.timestamp_millis())
}

pub fn current_usage_report_query(range: UsageOverlayRange) -> UsageReportQuery {
    current_usage_report_query_scoped(range, None)
}

pub fn current_usage_report_query_scoped(
    range: UsageOverlayRange,
    provider_filter: Option<&str>,
) -> UsageReportQuery {
    let (from, to) = active_report_dates(range);
    UsageReportQuery {
        from: Some(from),
        to: Some(to),
        host_id: None,
        project_id: None,
        provider: normalize_provider_filter(provider_filter),
        account_id: None,
        tz_offset_minutes: Some(local_tz_offset_minutes()),
    }
}

pub fn previous_week_report_query_scoped(provider_filter: Option<&str>) -> UsageReportQuery {
    let today = local_today_civil();
    let (from, to) = previous_calendar_week_dates(today.year, today.month, today.day);
    UsageReportQuery {
        from: Some(from),
        to: Some(to),
        host_id: None,
        project_id: None,
        provider: normalize_provider_filter(provider_filter),
        account_id: None,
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

    pub(crate) fn dispatch_usage_overlay_reports(&mut self, range: UsageOverlayRange) {
        if !self.surface_state.connection.connected {
            self.usage_overlay.loading_report = false;
            return;
        }
        let (host_id, host_label) = self.current_usage_host();
        let connection_gen = self.backend.connection_generation();
        let provider_filter =
            normalize_provider_filter(self.usage_overlay.provider_filter.as_deref());
        let query = current_usage_report_query_scoped(range, provider_filter.as_deref());
        let from = query.from.clone().unwrap_or_default();
        let to = query.to.clone().unwrap_or_default();
        let request_gen = self.usage_overlay.begin_report_request(
            host_id.clone(),
            host_label.clone(),
            connection_gen,
            from,
            to,
            provider_filter.clone(),
            false,
        );
        self.backend.load_usage_report(request_gen, query);

        if range == UsageOverlayRange::Week {
            let prev_query = previous_week_report_query_scoped(provider_filter.as_deref());
            let prev_from = prev_query.from.clone().unwrap_or_default();
            let prev_to = prev_query.to.clone().unwrap_or_default();
            let prev_gen = self.usage_overlay.begin_report_request(
                host_id,
                host_label,
                connection_gen,
                prev_from,
                prev_to,
                provider_filter,
                true,
            );
            self.backend.load_usage_report(prev_gen, prev_query);
        }
    }

    pub(crate) fn open_usage_overlay(&mut self, cx: &mut Context<Self>) {
        self.dismiss_settings_for_navigation(cx);
        self.usage_overlay.open = true;
        self.usage_overlay.open_filter_menu = None;
        self.refresh_usage_overlay(cx);
        cx.notify();
    }

    pub(crate) fn close_usage_overlay(&mut self, cx: &mut Context<Self>) {
        self.usage_overlay.close();
        cx.notify();
    }

    pub(crate) fn refresh_usage_overlay(&mut self, cx: &mut Context<Self>) {
        let (host_id, host_label) = self.current_usage_host();
        let connection_gen = self.backend.connection_generation();
        if !self.surface_state.connection.connected {
            let host_changed = !self.usage_overlay.active_host_id.is_empty()
                && self.usage_overlay.active_host_id != host_id;
            self.usage_overlay.refreshing = false;
            self.usage_overlay.loading_limits = false;
            self.usage_overlay.loading_report = false;
            if host_changed || self.usage_overlay.active_connection_gen != connection_gen {
                self.usage_overlay.pending_reports.clear();
                self.usage_overlay.active_report_request_gen = None;
                self.usage_overlay.active_prior_week_request_gen = None;
                if host_changed {
                    self.usage_overlay.set_connected_hosts(Vec::new());
                }
                self.usage_overlay.active_host_id = host_id;
                self.usage_overlay.active_connection_gen = connection_gen;
            }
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
        self.usage_overlay
            .sync_host_context(&host_id, &host_label, connection_gen);
        if self.usage_overlay.refreshing {
            return;
        }
        self.usage_overlay.refreshing = true;
        self.usage_overlay.loading_limits = self.usage_overlay.limits_by_host.is_empty();
        self.usage_overlay.loading_report =
            !self.usage_overlay.has_cached_report_for_active_range();
        self.backend.refresh_usage_limits();
        self.dispatch_usage_overlay_reports(self.usage_overlay.active_range);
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
        let header =
            self.render_usage_overlay_header(&hosts, &providers, viewport_w, palette, lang, cx);
        let body = self.render_usage_overlay_body(registry, palette, lang, cx);
        let footer = self.render_usage_overlay_footer(palette, lang, cx);
        let modal = render_usage_overlay_shell(
            header.into_any_element(),
            body.into_any_element(),
            Some(footer.into_any_element()),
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
        viewport_w: f32,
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
                            if this.surface_state.connection.connected {
                                this.usage_overlay.loading_report =
                                    !this.usage_overlay.has_cached_report_for_active_range();
                                this.dispatch_usage_overlay_reports(
                                    this.usage_overlay.active_range,
                                );
                            } else {
                                this.usage_overlay.loading_report = false;
                            }
                        }
                        cx.notify();
                    }))
                    .child(tab.label(lang)),
            );
        }

        let refreshing = self.usage_overlay.refreshing;
        let can_refresh = self
            .usage_overlay
            .can_manual_refresh(self.surface_state.connection.connected);
        let refresh_btn = div()
            .id("usage-overlay-refresh-btn")
            .h(px(component_size::CONTROL_MD))
            .min_w(px(component_size::CONTROL_MD))
            .when(refreshing, |el| el.px(px(space::S2U)).gap(px(space::S1U)))
            .flex_shrink_0()
            .rounded(px(radius::MD))
            .flex()
            .items_center()
            .justify_center()
            .when(can_refresh, |el| {
                el.cursor_pointer().hover(|s| s.bg(rgba(palette.hov)))
            })
            .when(!can_refresh, |el| {
                el.opacity(if refreshing {
                    crate::theme::opacity::ACTIVE
                } else {
                    crate::theme::opacity::MUTED
                })
            })
            .child(icon_svg(
                IconName::Refresh,
                component_size::ICON_MD,
                Hsla::from(rgb(if refreshing { palette.fg } else { palette.fg2 })),
            ))
            .when(refreshing, |el| {
                el.child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg2))
                        .whitespace_nowrap()
                        .child(lang.text("다시 재는 중", "Refreshing")),
                )
            })
            .when(can_refresh, |el| {
                el.on_click(cx.listener(|this, _, _, cx| {
                    this.usage_overlay.open_filter_menu = None;
                    this.refresh_usage_overlay(cx);
                }))
            });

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

        let is_narrow = viewport_w <= nara_layout::NARA_USAGE_OVERLAY_NARROW_WRAP_PX;
        let title = div()
            .flex_1()
            .min_w(px(nara_layout::ZERO_PX))
            .text_size(px(type_scale::H2))
            .line_height(px(type_scale::LH_H2))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(palette.fg))
            .whitespace_nowrap()
            .child(lang.text("사용량", "Usage"));

        if is_narrow {
            div()
                .w_full()
                .flex_shrink_0()
                .px(px(space::S2U))
                .pb(px(space::S3U))
                .flex()
                .flex_col()
                .gap(px(space::S2U))
                .child(
                    div()
                        .w_full()
                        .min_w(px(nara_layout::ZERO_PX))
                        .flex()
                        .items_center()
                        .gap(px(space::S2U))
                        .child(title)
                        .child(refresh_btn)
                        .child(close_btn),
                )
                .child(
                    div()
                        .w_full()
                        .min_w(px(nara_layout::ZERO_PX))
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(space::S2U))
                        .child(host_filter_btn)
                        .child(provider_filter_btn)
                        .child(tabs),
                )
        } else {
            div()
                .w_full()
                .flex_shrink_0()
                .px(px(space::S2U))
                .pb(px(space::S3U))
                .flex()
                .items_center()
                .gap(px(space::S2U))
                .child(title)
                .child(host_filter_btn)
                .child(provider_filter_btn)
                .child(tabs)
                .child(refresh_btn)
                .child(close_btn)
        }
    }

    fn render_usage_overlay_footer(
        &self,
        palette: &'static ThemePalette,
        lang: NaraDisplayLang,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let make_link = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .px(px(space::S2U))
                .py(px(space::S1U))
                .rounded(px(radius::SM))
                .cursor_pointer()
                .hover(|s| s.bg(rgba(palette.hov)).text_color(rgb(palette.fg)))
                .text_size(px(type_scale::XS2))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.fg2))
                .whitespace_nowrap()
                .child(label)
        };
        div()
            .id("usage-overlay-footer-links")
            .w_full()
            .flex_shrink_0()
            .px(px(space::S2U))
            .py(px(space::S2_5U))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S2U))
            .child(
                make_link(
                    "usage-overlay-link-reports",
                    lang.text("어디에 썼나요", "Where you spent"),
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.close_usage_overlay(cx);
                    this.reports_pane
                        .update(cx, |pane, cx| pane.focus_spend_section(cx));
                    this.switch_session_submode(crate::CenterMode::Reports, window, cx);
                })),
            )
            .child(
                make_link(
                    "usage-overlay-link-budgets",
                    lang.text("한도와 경고", "Limits & alerts"),
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.close_usage_overlay(cx);
                    this.reports_pane
                        .update(cx, |pane, cx| pane.focus_budgets_section(cx));
                    this.switch_session_submode(crate::CenterMode::Reports, window, cx);
                })),
            )
            .child(
                make_link(
                    "usage-overlay-link-outcomes",
                    lang.text("작업 성과", "Work outcomes"),
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.close_usage_overlay(cx);
                    this.choose_settings_page(crate::SettingsPage::ReviewOutcomes, cx);
                    this.switch_session_submode(crate::CenterMode::Settings, window, cx);
                })),
            )
    }

    fn render_usage_overlay_body(
        &self,
        registry: &ProviderRegistry,
        palette: &'static ThemePalette,
        lang: NaraDisplayLang,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let view_bar = self.render_overlay_view_bar(palette, lang, cx);
        let content: AnyElement =
            if let Some(selected_key) = self.usage_overlay.selected_account_key.as_deref() {
                self.render_account_detail_view(selected_key, registry, palette, lang, cx)
                    .map(IntoElement::into_any_element)
                    .unwrap_or_else(|| match self.usage_overlay.active_tab {
                        UsageOverlayTab::Limits => self
                            .render_limits_tab(registry, view_bar, palette, lang, cx)
                            .into_any_element(),
                        UsageOverlayTab::Cost | UsageOverlayTab::Tokens => self
                            .render_report_tab(
                                registry,
                                self.usage_overlay.active_tab,
                                view_bar,
                                palette,
                                lang,
                                cx,
                            )
                            .into_any_element(),
                    })
            } else {
                match self.usage_overlay.active_tab {
                    UsageOverlayTab::Limits => self
                        .render_limits_tab(registry, view_bar, palette, lang, cx)
                        .into_any_element(),
                    UsageOverlayTab::Cost | UsageOverlayTab::Tokens => self
                        .render_report_tab(
                            registry,
                            self.usage_overlay.active_tab,
                            view_bar,
                            palette,
                            lang,
                            cx,
                        )
                        .into_any_element(),
                }
            };

        let stale_banner = self
            .surface_state
            .connection
            .connected
            .then(|| self.usage_overlay.stale_banner_message(lang))
            .flatten()
            .map(|msg| {
                let can_retry = self
                    .usage_overlay
                    .can_manual_refresh(self.surface_state.connection.connected);
                render_usage_stale_banner(msg, palette)
                    .id("usage-overlay-stale-banner")
                    .when(can_retry, |banner| {
                        banner.child(
                            div()
                                .id("usage-overlay-stale-retry-btn")
                                .flex_shrink_0()
                                .px(px(space::S2_5U))
                                .py(px(space::S1U))
                                .rounded(px(radius::SM))
                                .bg(rgb(palette.lift))
                                .cursor_pointer()
                                .hover(|s| s.bg(rgb(palette.s2)))
                                .text_size(px(type_scale::XS2))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(palette.fg))
                                .whitespace_nowrap()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.refresh_usage_overlay(cx);
                                }))
                                .child(lang.text("다시 시도", "Retry")),
                        )
                    })
            });

        div()
            .id("usage-overlay-body-scroll")
            .min_h(px(nara_layout::ZERO_PX))
            .overflow_y_scroll()
            .track_scroll(&self.usage_overlay.scroll_handle)
            .px(px(space::S2U))
            .pb(px(space::S4U))
            .flex()
            .flex_col()
            .gap(px(space::S4U))
            .child(content)
            .children(stale_banner)
    }

    fn render_range_picker(
        &self,
        palette: &'static ThemePalette,
        lang: NaraDisplayLang,
        cx: &mut Context<Self>,
    ) -> Div {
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
                        if this.surface_state.connection.connected {
                            this.usage_overlay.loading_report =
                                !this.usage_overlay.has_cached_report_for_active_range();
                            this.dispatch_usage_overlay_reports(option);
                        } else {
                            this.usage_overlay.loading_report = false;
                        }
                        cx.notify();
                    }))
                    .child(option.label(lang)),
            );
        }
        range_picker
    }

    fn render_overlay_view_bar(
        &self,
        palette: &'static ThemePalette,
        lang: NaraDisplayLang,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut group_picker = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .p(px(space::legacy::PX3))
            .rounded(px(radius::MD))
            .bg(rgb(palette.lift))
            .gap(px(space::S0_5U));
        for mode in UsageGroupMode::ALL {
            let selected = self.usage_overlay.group_mode == mode;
            let mode_el = match mode {
                UsageGroupMode::Provider => div().id("usage-overlay-group-provider"),
                UsageGroupMode::Account => div().id("usage-overlay-group-account"),
            };
            group_picker = group_picker.child(
                mode_el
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
                        this.usage_overlay.group_mode = mode;
                        cx.notify();
                    }))
                    .child(mode.label(lang)),
            );
        }

        let range_picker = self.render_range_picker(palette, lang, cx);

        div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(space::S2U))
            .child(group_picker)
            .child(range_picker)
    }

    fn render_account_detail_view(
        &self,
        selected_key: &str,
        registry: &ProviderRegistry,
        palette: &'static ThemePalette,
        lang: NaraDisplayLang,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let (provider_order, accounts) = self.usage_overlay.build_limit_inputs(
            registry,
            &self.provider_accounts_state.accounts,
            lang,
        );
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
        let flat_accounts = flatten_limit_accounts(&groups);
        let limit_acc = flat_accounts
            .iter()
            .find(|a| a.accordion_key == selected_key);

        let report_inputs = self.usage_overlay.build_report_inputs_with_accounts(
            registry,
            &self.provider_accounts_state.accounts,
            lang,
        );
        let report_view = aggregate_usage_account_report(
            &report_inputs,
            self.usage_overlay.active_tab,
            self.usage_overlay.active_range,
            self.usage_overlay.host_filter.as_deref(),
            self.usage_overlay.provider_filter.as_deref(),
            lang,
        );
        let report_card = report_view
            .cards
            .iter()
            .find(|c| c.key == selected_key)
            .or_else(|| {
                limit_acc.and_then(|la| {
                    report_view.cards.iter().find(|c| {
                        !c.is_unattributed
                            && c.provider == la.provider
                            && c.account_id == la.account_id
                    })
                })
            });

        if limit_acc.is_none() && report_card.is_none() {
            return None;
        }

        let provider = limit_acc
            .map(|a| a.provider.as_str())
            .or_else(|| report_card.map(|c| c.provider.as_str()))
            .unwrap_or_default();
        let provider_label = limit_acc
            .map(|a| a.provider_label.as_str())
            .or_else(|| report_card.map(|c| c.provider_label.as_str()))
            .unwrap_or(provider);
        let account_label = limit_acc
            .map(|a| a.account_label.as_str())
            .or_else(|| report_card.map(|c| c.account_label.as_str()))
            .unwrap_or_default();
        let account_id = limit_acc
            .map(|a| a.account_id.as_str())
            .or_else(|| report_card.map(|c| c.account_id.as_str()))
            .unwrap_or_default();
        let subtitle_parts: Vec<String> = [
            Some(provider_label.to_string()),
            mask_account_id_hint(account_id),
            limit_acc.map(|a| a.host_label.clone()),
        ]
        .into_iter()
        .flatten()
        .filter(|s| !s.trim().is_empty())
        .collect();

        let mut root = div()
            .id("usage-overlay-account-detail")
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S4U))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(space::S2_5U))
                    .child(
                        div()
                            .id("usage-overlay-account-detail-back")
                            .h(px(component_size::CONTROL_SM))
                            .px(px(space::S2_5U))
                            .rounded(px(radius::MD))
                            .bg(rgb(palette.lift))
                            .flex()
                            .items_center()
                            .gap(px(space::S1U))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(palette.s2)))
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.fg2))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.usage_overlay.selected_account_key = None;
                                cx.notify();
                            }))
                            .child(lang.text("← 목록으로", "← Back")),
                    )
                    .child(provider_mark(provider, component_size::ICON_LG))
                    .child(
                        div()
                            .min_w(px(nara_layout::ZERO_PX))
                            .flex_1()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(type_scale::BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(account_label.to_string()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.fg3))
                                    .child(subtitle_parts.join(" · ")),
                            ),
                    ),
            );

        if let Some(acc) = limit_acc {
            let mut origin_row = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::S2U))
                .child(render_usage_quota_origin_badge(
                    quota_origin_label(&acc.quota_origin, lang).to_string(),
                    &acc.quota_origin,
                    palette,
                ))
                .child(
                    div()
                        .px(px(space::S2U))
                        .py(px(space::legacy::PX1))
                        .rounded(px(radius::SM))
                        .bg(rgb(palette.s3))
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg2))
                        .child(quota_scope_label(&acc.quota_scope, lang)),
                );
            if acc.quota_origin == "shared"
                && let Some(count) = acc.shared_account_count
                && count > 1
            {
                origin_row = origin_row.child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .child(match lang {
                            NaraDisplayLang::Ko => format!("공유 풀 {count}개 계정"),
                            NaraDisplayLang::En => format!("{count} accounts in pool"),
                        }),
                );
            }
            let mut limit_card = render_usage_lift_card("usage-detail-limits", palette)
                .w_full()
                .child(origin_row);
            if acc.quota_origin == "shared" {
                limit_card = limit_card.child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .child(lang.text(
                            "공유 풀의 실측 한도입니다. 계정 수로 나누거나 복제하지 않았어요.",
                            "Shared pool measurement. Not split or duplicated across accounts.",
                        )),
                );
            }
            if let Some(pool_id) = acc.shared_pool_id.as_deref() {
                limit_card = limit_card.child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .child(match lang {
                            NaraDisplayLang::Ko => format!("풀 ID · {pool_id}"),
                            NaraDisplayLang::En => format!("Pool ID · {pool_id}"),
                        }),
                );
            }
            if acc.windows.is_empty() {
                limit_card = limit_card.child(
                    div()
                        .text_size(px(type_scale::UI))
                        .text_color(rgb(palette.fg3))
                        .child(acc.status_label.clone().unwrap_or_else(|| {
                            lang.text("아직 측정된 한도가 없어요.", "No limit reading yet.")
                                .to_string()
                        })),
                );
            } else {
                let mut grid = div().w_full().flex().flex_wrap().gap(px(space::S2U));
                for (w_idx, win) in acc.windows.iter().enumerate() {
                    grid = grid.child(render_desktop_limit_card(
                        gpui::SharedString::from(format!("usage-detail-win-{w_idx}")),
                        win,
                        palette,
                        lang,
                        true,
                    ));
                }
                limit_card = limit_card.child(grid);
            }
            root = root.child(limit_card);
        }

        let detail_range_picker = self.render_range_picker(palette, lang, cx);
        let mut period_card = render_usage_lift_card("usage-detail-period", palette)
            .w_full()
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
                            .text_size(px(type_scale::UI))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child(lang.text("기간 사용량", "Period usage")),
                    )
                    .child(detail_range_picker),
            );
        let has_cached_report = self.usage_overlay.has_cached_report_for_active_range();
        if let Some(rc) = report_card {
            period_card = period_card.child(
                div()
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
                            .child(rc.tokens_text.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(type_scale::UI))
                            .text_color(rgb(palette.fg2))
                            .child(rc.cost_text.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg3))
                            .child(match lang {
                                NaraDisplayLang::Ko => format!("{}턴", rc.turns),
                                NaraDisplayLang::En => format!("{} turns", rc.turns),
                            }),
                    ),
            );
            if rc.input_tokens > 0 || rc.output_tokens > 0 || rc.cache_tokens > 0 {
                period_card = period_card.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(space::S4U))
                        .text_size(px(type_scale::UI))
                        .child(
                            div()
                                .flex()
                                .gap(px(space::S1_5U))
                                .child(
                                    div()
                                        .text_color(rgb(palette.fg3))
                                        .child(lang.text("입력", "Input")),
                                )
                                .child(
                                    div()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(palette.fg))
                                        .child(desk_ui_kit::nara::format_tokens_display(
                                            rc.input_tokens,
                                            lang,
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .gap(px(space::S1_5U))
                                .child(
                                    div()
                                        .text_color(rgb(palette.fg3))
                                        .child(lang.text("출력", "Output")),
                                )
                                .child(
                                    div()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(palette.fg))
                                        .child(desk_ui_kit::nara::format_tokens_display(
                                            rc.output_tokens,
                                            lang,
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .gap(px(space::S1_5U))
                                .child(
                                    div()
                                        .text_color(rgb(palette.fg3))
                                        .child(lang.text("캐시", "Cache")),
                                )
                                .child(
                                    div()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(palette.fg))
                                        .child(desk_ui_kit::nara::format_tokens_display(
                                            rc.cache_tokens,
                                            lang,
                                        )),
                                ),
                        ),
                );
            }
            if !rc.daily_points.is_empty() {
                period_card = period_card.child(render_usage_daily_bars(&rc.daily_points, palette));
            }
        } else if self.usage_overlay.loading_report && !has_cached_report {
            period_card = period_card.child(render_usage_loading_skeleton(palette));
        } else if self.usage_overlay.report_error.is_some() && !has_cached_report {
            period_card = period_card.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg2))
                            .child(lang.text(
                                "사용 기록을 불러오지 못했어요.",
                                "Could not load usage report.",
                            )),
                    )
                    .when(self.surface_state.connection.connected, |el| {
                        el.child(
                            div()
                                .id("usage-overlay-detail-retry-btn")
                                .px(px(space::S2_5U))
                                .py(px(space::S1U))
                                .rounded(px(radius::SM))
                                .bg(rgb(palette.s3))
                                .cursor_pointer()
                                .hover(|s| s.bg(rgb(palette.s2)))
                                .text_size(px(type_scale::XS2))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(palette.fg))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if !this.surface_state.connection.connected {
                                        return;
                                    }
                                    this.usage_overlay.loading_report = true;
                                    this.usage_overlay.report_error = None;
                                    this.dispatch_usage_overlay_reports(
                                        this.usage_overlay.active_range,
                                    );
                                    cx.notify();
                                }))
                                .child(lang.text("다시 시도", "Retry")),
                        )
                    }),
            );
        } else if !self.surface_state.connection.connected && !has_cached_report {
            period_card = period_card.child(
                div()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg3))
                    .child(lang.text(
                        "연결이 끊겨 사용 기록을 확인할 수 없어요.",
                        "Cannot check usage report while disconnected.",
                    )),
            );
        } else if !has_cached_report {
            period_card = period_card.child(
                div()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg3))
                    .child(lang.text(
                        "아직 사용 기록을 받지 못했어요.",
                        "Usage report has not been received yet.",
                    )),
            );
        } else {
            period_card = period_card.child(
                div()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg3))
                    .child(lang.text(
                        "선택한 기간에 이 계정의 사용 기록이 없어요.",
                        "No usage recorded for this account in the selected period.",
                    )),
            );
        }
        root = root.child(period_card);

        root = root.child(
            div()
                .id("usage-overlay-account-detail-settings")
                .w_full()
                .min_h(px(component_size::CONTROL_MD))
                .px(px(space::S3U))
                .rounded(px(radius::MD))
                .bg(rgb(palette.lift))
                .flex()
                .items_center()
                .justify_between()
                .cursor_pointer()
                .hover(|s| s.bg(rgb(palette.s2)))
                .text_size(px(type_scale::UI))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.fg2))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.close_usage_overlay(cx);
                    this.choose_settings_page(
                        crate::SettingsPage::Native(crate::SettingsTab::Models),
                        cx,
                    );
                    this.switch_session_submode(crate::CenterMode::Settings, window, cx);
                }))
                .child(lang.text("계정 설정으로", "Open account settings"))
                .child(icon_svg(
                    IconName::ChevronRight,
                    component_size::ICON_MD,
                    Hsla::from(rgb(palette.fg4)),
                )),
        );

        Some(root)
    }

    fn render_limits_tab(
        &self,
        registry: &ProviderRegistry,
        view_bar: Div,
        palette: &'static ThemePalette,
        lang: NaraDisplayLang,
        cx: &mut Context<Self>,
    ) -> Div {
        if self.usage_overlay.loading_limits && self.usage_overlay.limits_by_host.is_empty() {
            return div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(space::S4U))
                .child(view_bar)
                .child(render_usage_loading_skeleton(palette));
        }
        let (provider_order, accounts) = self.usage_overlay.build_limit_inputs(
            registry,
            &self.provider_accounts_state.accounts,
            lang,
        );
        let warn_threshold = self.usage_overlay.warn_remaining_threshold();
        let now_ms = i64::try_from(now_epoch_ms()).unwrap_or(i64::MAX);
        let cooldown_wait_secs = self.usage_overlay.min_cooldown_wait_seconds(
            registry,
            &self.provider_accounts_state.accounts,
            now_ms,
            lang,
        );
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
                .flex()
                .flex_col()
                .gap(px(space::S4U))
                .child(view_bar)
                .child(
                    div()
                        .w_full()
                        .py(px(space::S8U))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(type_scale::BODY))
                        .text_color(rgb(palette.fg3))
                        .child(empty_text),
                );
        }

        let show_host_in_account =
            self.usage_overlay.host_filter.is_none() && self.usage_overlay.host_options().len() > 1;
        let mut root = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S4U))
            .child(view_bar);

        if self.usage_overlay.group_mode == UsageGroupMode::Account {
            let flat = flatten_limit_accounts(&groups);
            let mut list = div()
                .id("usage-overlay-limits-by-account")
                .w_full()
                .flex()
                .flex_col()
                .gap(px(space::S2U));
            for acc in flat {
                let key = acc.accordion_key.clone();
                let status_text = if acc.is_billing_inactive {
                    lang.text("결제 중단", "Billing stopped").to_string()
                } else if let Some(s) = acc.status_label.clone() {
                    s
                } else {
                    format_remaining_percent_label(
                        acc.lowest_remaining_percent,
                        acc.is_sub_one_percent,
                        lang,
                    )
                };
                let mut sub_parts = vec![acc.provider_label.clone()];
                if let Some(suf) = acc.display_suffix.as_deref() {
                    sub_parts.push(suf.to_string());
                }
                if show_host_in_account && !acc.host_label.trim().is_empty() {
                    sub_parts.push(acc.host_label.clone());
                }
                list = list.child(
                    div()
                        .id(gpui::SharedString::from(format!("usage-acc-flat-{key}")))
                        .w_full()
                        .px(px(space::S4U))
                        .py(px(space::S3U))
                        .rounded(px(radius::LG))
                        .bg(rgb(palette.lift))
                        .hover(|s| s.bg(rgb(palette.s2)))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap(px(space::S3U))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.usage_overlay.selected_account_key = Some(key.clone());
                            cx.notify();
                        }))
                        .child(provider_mark(&acc.provider, component_size::ICON_LG))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(nara_layout::ZERO_PX))
                                .flex()
                                .flex_col()
                                .gap(px(space::S0_5U))
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(space::S1_5U))
                                        .child(
                                            div()
                                                .text_size(px(type_scale::UI))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(palette.fg))
                                                .child(acc.account_label.clone()),
                                        )
                                        .child(render_usage_quota_origin_badge(
                                            quota_origin_label(&acc.quota_origin, lang).to_string(),
                                            &acc.quota_origin,
                                            palette,
                                        )),
                                )
                                .child(
                                    div()
                                        .text_size(px(type_scale::XS2))
                                        .text_color(rgb(palette.fg3))
                                        .child(sub_parts.join(" · ")),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .gap(px(space::S2U))
                                .child(
                                    div()
                                        .text_size(px(type_scale::UI))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(if acc.is_exhausted {
                                            palette.failed
                                        } else {
                                            palette.fg
                                        }))
                                        .child(status_text),
                                )
                                .child(icon_svg(
                                    IconName::ChevronRight,
                                    component_size::ICON_MD,
                                    Hsla::from(rgb(palette.fg4)),
                                )),
                        ),
                );
            }
            return root.child(list);
        }

        let mut show_pace_caption = false;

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

            let primary_idx = primary_usable_account_index(&group.accounts);
            for (idx, acc) in group.accounts.iter().enumerate() {
                let is_primary = idx == primary_idx;
                let expanded = is_primary
                    || (!acc.is_billing_inactive
                        && self
                            .usage_overlay
                            .expanded_accounts
                            .contains(&acc.accordion_key));
                let subtitle = {
                    let mut parts: Vec<String> = Vec::new();
                    if show_host_in_account && !acc.host_label.trim().is_empty() {
                        parts.push(acc.host_label.clone());
                    }
                    if acc.host_disconnected {
                        parts.push(
                            lang.text("연결 끊김 · 마지막 측정", "Disconnected · last measured")
                                .to_string(),
                        );
                    }
                    if parts.is_empty() {
                        None
                    } else {
                        Some(parts.join(" · "))
                    }
                };

                if !is_primary && acc.is_billing_inactive {
                    let row = div()
                        .id(gpui::SharedString::from(format!(
                            "usage-acc-bill-{}",
                            acc.accordion_key
                        )))
                        .w_full()
                        .min_h(px(component_size::CONTROL_MD))
                        .px(px(space::S2U))
                        .rounded(px(radius::MD))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S2U))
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
                                        .text_color(rgb(palette.fg2))
                                        .child(acc.account_label.clone()),
                                )
                                .children(subtitle.map(|sub| {
                                    div()
                                        .text_size(px(type_scale::XS2))
                                        .text_color(rgb(palette.fg3))
                                        .child(sub)
                                })),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .px(px(space::S2U))
                                .h(px(space::S6U))
                                .rounded(px(radius::SM))
                                .bg(rgb(palette.lift))
                                .flex()
                                .items_center()
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg2))
                                .child(lang.text("결제 중단", "Billing stopped")),
                        );
                    section = section.child(row);
                    continue;
                }

                if is_primary {
                    let detail_key = acc.accordion_key.clone();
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
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(space::S1_5U))
                                        .child(
                                            div()
                                                .text_size(px(type_scale::UI))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(rgb(palette.fg2))
                                                .child(acc.account_label.clone()),
                                        )
                                        .when_some(acc.display_suffix.as_deref(), |el, suf| {
                                            el.child(
                                                div()
                                                    .text_size(px(type_scale::XS2))
                                                    .text_color(rgb(palette.fg3))
                                                    .child(suf.to_string()),
                                            )
                                        })
                                        .when(
                                            matches!(
                                                acc.quota_origin.as_str(),
                                                "shared" | "stale" | "unknown"
                                            ),
                                            |el| {
                                                el.child(render_usage_quota_origin_badge(
                                                    quota_origin_label(&acc.quota_origin, lang)
                                                        .to_string(),
                                                    &acc.quota_origin,
                                                    palette,
                                                ))
                                            },
                                        ),
                                )
                                .children(subtitle.map(|sub| {
                                    div()
                                        .text_size(px(type_scale::XS2))
                                        .text_color(rgb(palette.fg3))
                                        .child(sub)
                                })),
                        );
                    let mut right_actions = div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(space::S2U));
                    if acc.windows.is_empty()
                        && let Some(status) = acc.status_label.as_deref()
                    {
                        right_actions = right_actions.child(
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
                    right_actions = right_actions.child(
                        div()
                            .id(gpui::SharedString::from(format!(
                                "usage-overlay-acc-detail-btn-{detail_key}"
                            )))
                            .px(px(space::S2U))
                            .py(px(space::S0_5U))
                            .rounded(px(radius::SM))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgba(palette.hov)).text_color(rgb(palette.fg)))
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.fg3))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.usage_overlay.selected_account_key = Some(detail_key.clone());
                                cx.notify();
                            }))
                            .child(lang.text("상세", "Details")),
                    );
                    header = header.child(right_actions);
                    section = section.child(header);
                } else {
                    let key = acc.accordion_key.clone();
                    let detail_key = acc.accordion_key.clone();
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
                                    .text_color(rgb(if acc.is_exhausted {
                                        palette.failed
                                    } else {
                                        palette.fg2
                                    }))
                                    .child(format_remaining_percent_label(
                                        Some(lowest),
                                        acc.is_sub_one_percent,
                                        lang,
                                    )),
                            );
                        }
                    }
                    trailing = trailing
                        .child(
                            div()
                                .id(gpui::SharedString::from(format!(
                                    "usage-overlay-acc-detail-btn-{detail_key}"
                                )))
                                .px(px(space::S2U))
                                .py(px(space::S0_5U))
                                .rounded(px(radius::SM))
                                .cursor_pointer()
                                .hover(|s| s.bg(rgba(palette.hov)).text_color(rgb(palette.fg)))
                                .text_size(px(type_scale::XS2))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(palette.fg3))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.usage_overlay.selected_account_key =
                                        Some(detail_key.clone());
                                    cx.notify();
                                }))
                                .child(lang.text("상세", "Details")),
                        )
                        .child(icon_svg(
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
                                false,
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
                        "세로 눈금은 초기화까지 남은 시간이에요. 막대가 눈금보다 길면 여유가 있어요. 남은 시간 비율은 호출량이 아니며, 서로 다른 구간과 계정의 %는 더하지 않아요.",
                        "The vertical tick marks remaining time until reset. Bars longer than the tick have headroom. Remaining time is not call quota, and percentages from different windows or accounts are never added.",
                    )),
            );
        }
        if let Some(wait_secs) = cooldown_wait_secs {
            root = root.child(
                div()
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .text_color(rgb(palette.fg3))
                    .child(match lang {
                        NaraDisplayLang::Ko => {
                            format!("{wait_secs}초 뒤에 다시 잴 수 있어요.")
                        }
                        NaraDisplayLang::En => {
                            format!("You can refresh again in {wait_secs}s.")
                        }
                    }),
            );
        }
        root
    }

    fn render_report_tab(
        &self,
        registry: &ProviderRegistry,
        tab: UsageOverlayTab,
        view_bar: Div,
        palette: &'static ThemePalette,
        lang: NaraDisplayLang,
        cx: &mut Context<Self>,
    ) -> Div {
        let is_tokens = tab == UsageOverlayTab::Tokens;
        let range = self.usage_overlay.active_range;

        if self.usage_overlay.loading_report
            && !self.usage_overlay.has_cached_report_for_active_range()
        {
            return div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(space::S4U))
                .child(view_bar)
                .child(render_usage_loading_skeleton(palette));
        }

        let report_inputs = self.usage_overlay.build_report_inputs_with_accounts(
            registry,
            &self.provider_accounts_state.accounts,
            lang,
        );
        let view = aggregate_usage_report(
            &report_inputs,
            tab,
            range,
            self.usage_overlay.host_filter.as_deref(),
            self.usage_overlay.provider_filter.as_deref(),
            lang,
        );

        let mut root = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S4U))
            .child(view_bar);

        if !self.surface_state.connection.connected
            && !self.usage_overlay.has_cached_report_for_active_range()
        {
            return root.child(
                div()
                    .w_full()
                    .py(px(space::S8U))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(type_scale::BODY))
                    .text_color(rgb(palette.fg3))
                    .child(lang.text(
                        "연결이 끊겨 사용 기록을 확인할 수 없어요.",
                        "Cannot check usage report while disconnected.",
                    )),
            );
        }

        if !self.usage_overlay.has_cached_report_for_active_range() {
            return root.child(
                div()
                    .w_full()
                    .py(px(space::S8U))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(type_scale::BODY))
                    .text_color(rgb(palette.fg3))
                    .child(lang.text(
                        "아직 사용 기록을 받지 못했어요.",
                        "Usage report has not been received yet.",
                    )),
            );
        }

        if !view.has_records {
            return root.child(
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

        root = root.child(total_block);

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

        if self.usage_overlay.group_mode == UsageGroupMode::Account {
            let acc_view = aggregate_usage_account_report(
                &report_inputs,
                tab,
                range,
                self.usage_overlay.host_filter.as_deref(),
                self.usage_overlay.provider_filter.as_deref(),
                lang,
            );
            if !acc_view.has_attribution {
                root = root.child(
                    div()
                        .id("usage-overlay-report-account-unavailable")
                        .w_full()
                        .p(px(space::S4U))
                        .rounded(px(radius::LG))
                        .bg(rgb(palette.lift))
                        .text_size(px(type_scale::UI))
                        .text_color(rgb(palette.fg3))
                        .child(lang.text(
                            "이 기록은 계정별 구분이 없어 프로바이더 합계만 표시해요.",
                            "Account attribution is unavailable for these records.",
                        )),
                );
            } else {
                let mut cards = div()
                    .id("usage-overlay-report-by-account")
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .gap(px(space::S2U));
                for card in &acc_view.cards {
                    let key = card.key.clone();
                    let is_unattr = card.is_unattributed;
                    let mut el = render_usage_lift_card(
                        gpui::SharedString::from(format!(
                            "usage-rep-acc-{}-{}",
                            tab.slug(),
                            card.key
                        )),
                        palette,
                    )
                    .flex_1()
                    .min_w(px(nara_layout::USAGE_CARD_MIN_WIDTH_PX))
                    .when(!is_unattr, |c| {
                        c.cursor_pointer()
                            .hover(|s| s.bg(rgb(palette.s2)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.usage_overlay.selected_account_key = Some(key.clone());
                                cx.notify();
                            }))
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(space::S2U))
                            .child(provider_mark(&card.provider, component_size::ICON_LG))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(nara_layout::ZERO_PX))
                                    .truncate()
                                    .text_size(px(type_scale::UI))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.fg2))
                                    .child(card.account_label.clone()),
                            )
                            .when_some(
                                (!is_unattr)
                                    .then(|| mask_account_id_hint(&card.account_id))
                                    .flatten(),
                                |row, hint| {
                                    row.child(
                                        div()
                                            .flex_shrink_0()
                                            .text_size(px(type_scale::XS2))
                                            .text_color(rgb(palette.fg3))
                                            .child(hint),
                                    )
                                },
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .justify_between()
                            .gap(px(space::S2U))
                            .child(
                                div()
                                    .text_size(px(type_scale::HERO))
                                    .line_height(px(type_scale::LH_HERO))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(card.value_text.clone()),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.fg3))
                                    .child(card.provider_label.clone()),
                            ),
                    );
                    if let Some(ratio) = card.bar_ratio {
                        el = el.child(render_usage_cost_bar(ratio, palette));
                    }
                    if is_unattr {
                        el = el.child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg3))
                                .child(lang.text(
                                    "계정이 확인되지 않은 기록이라 임의로 나누지 않았어요.",
                                    "Not split across accounts because account identity is missing.",
                                )),
                        );
                    }
                    cards = cards.child(el);
                }
                root = root.child(cards);
            }
        } else {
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
                        .when(card.provider != "__other_models__", |row| {
                            row.child(provider_mark(&card.provider, component_size::ICON_LG))
                        })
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
        }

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
    palette: &'static ThemePalette,
    lang: NaraDisplayLang,
    show_origin: bool,
) -> gpui::Stateful<Div> {
    let display_origin = show_origin
        || matches!(
            win.quota_origin.as_str(),
            "shared" | "stale" | "unknown" | "zero"
        )
        || win.used_percent_display == Some(0);
    let mut header = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S2U))
        .child(
            div()
                .flex_1()
                .min_w(px(nara_layout::ZERO_PX))
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::S1_5U))
                .child(
                    div()
                        .truncate()
                        .text_size(px(type_scale::UI))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.fg2))
                        .child(win.label.clone()),
                )
                .when(display_origin, |el| {
                    el.child(render_usage_quota_origin_badge(
                        quota_origin_label(&win.quota_origin, lang).to_string(),
                        &win.quota_origin,
                        palette,
                    ))
                }),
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

    let value_label = if win.expired {
        lang.text("초기화 후 미확인", "Unknown after reset")
            .to_string()
    } else if win.stale {
        lang.text("오래된 값", "Stale").to_string()
    } else if win.is_exhausted && win.remaining_percent.is_none() {
        lang.text("한도 도달", "Limit reached").to_string()
    } else if win.remaining_percent.is_none() {
        lang.text("확인 안 됨", "Unknown").to_string()
    } else {
        format_remaining_percent_label(win.remaining_percent, win.is_sub_one_percent, lang)
    };
    let pair_label = if win.stale || win.expired {
        match (win.last_remaining_percent, win.last_used_percent) {
            (Some(rem), Some(used)) => Some(match lang {
                NaraDisplayLang::Ko => format!("이전 측정 {rem}% 남음 · {used}% 사용"),
                NaraDisplayLang::En => format!("Previous {rem}% left · {used}% used"),
            }),
            _ => None,
        }
    } else if win.remaining_percent.is_none() && !win.is_exhausted {
        Some(
            lang.text("측정 기록 없음 (0% 아님)", "No reading (not 0%)")
                .to_string(),
        )
    } else {
        format_used_percent_pair(win.remaining_percent, win.is_sub_one_percent, lang)
    };
    let muted_hero =
        win.stale || win.expired || (win.remaining_percent.is_none() && !win.is_exhausted);

    let mut value_row = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_baseline()
        .gap(px(space::S2U))
        .child(
            div()
                .text_size(px(type_scale::HERO))
                .line_height(px(type_scale::LH_HERO))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(if win.is_exhausted {
                    palette.failed
                } else if muted_hero {
                    palette.fg3
                } else {
                    palette.fg
                }))
                .child(value_label),
        );

    if let Some(pair) = pair_label {
        value_row = value_row.child(
            div()
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg3))
                .child(pair),
        );
    }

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

    let mut meta = div().w_full().flex().flex_col().gap(px(space::S0_5U));
    let mut has_meta = false;
    if let Some(reset_instant) = win.resets_at_label.as_deref() {
        has_meta = true;
        meta = meta.child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg3))
                .child(lang.text("한도 초기화", "Limit resets"))
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.fg2))
                        .child(reset_instant.to_string()),
                ),
        );
    }
    if let Some(ratio) = win.pace_tick_ratio.filter(|r| r.is_finite()) {
        has_meta = true;
        let time_pct = (ratio.clamp(0.0, 1.0) * 100.0).round() as u8;
        meta = meta.child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg3))
                .child(lang.text(
                    "구간 남은 시간 (호출량 아님)",
                    "Window time left (not call quota)",
                ))
                .child(format!("{time_pct}%")),
        );
    }
    if win.stale {
        has_meta = true;
        meta = meta.child(
            div()
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg3))
                .child(lang.text(
                    "이전 기록이라 최신 막대를 그리지 않아요.",
                    "Previous reading; live bar is hidden.",
                )),
        );
    }

    render_usage_lift_card(id, palette)
        .tooltip(crate::ui_components::build_room_hint_tooltip(
            desk_ui_kit::nara::format_quota_window_accessibility_label(win, lang),
            palette,
        ))
        .w(px(crate::theme::dim::legacy::D360))
        .max_w_full()
        .child(header)
        .child(value_row)
        .children(render_usage_limit_bar_with_state(
            win.remaining_percent,
            win.is_exhausted,
            win.is_sub_one_percent,
            win.pace_tick_ratio,
            palette,
        ))
        .when(has_meta, |card| card.child(meta))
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
                        UsageFilterMenu::Provider => {
                            this.usage_overlay.provider_filter = None;
                            if matches!(
                                this.usage_overlay.active_tab,
                                UsageOverlayTab::Cost | UsageOverlayTab::Tokens
                            ) {
                                this.usage_overlay.loading_report =
                                    !this.usage_overlay.has_cached_report_for_active_range();
                                this.dispatch_usage_overlay_reports(
                                    this.usage_overlay.active_range,
                                );
                            }
                        }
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
                            if matches!(
                                this.usage_overlay.active_tab,
                                UsageOverlayTab::Cost | UsageOverlayTab::Tokens
                            ) {
                                this.usage_overlay.loading_report =
                                    !this.usage_overlay.has_cached_report_for_active_range();
                                this.dispatch_usage_overlay_reports(
                                    this.usage_overlay.active_range,
                                );
                            }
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
        wrap = wrap.child(deferred(menu.occlude()).with_priority(2));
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
        state.sync_host_context("local", "로컬 · 이 Mac", 1);
        state.apply_limits_result(
            "local",
            "로컬 · 이 Mac",
            Ok(RateLimitsResponse {
                host_id: None,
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
                        ..Default::default()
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
                    ..Default::default()
                }],
                warn_percent: Some(80.0),
                billing: serde_json::json!({}),
            }),
        );
        let (day_from, day_to) = active_report_dates(UsageOverlayRange::Day);
        state.apply_report_result(
            "local",
            "로컬 · 이 Mac",
            &day_from,
            &day_to,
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
                        cost_usd: 1.2,
                        resolved_cost_usd: Some(1.2),
                        cost_status: "reported".to_string(),
                        ..Default::default()
                    }],
                )]),
                ..Default::default()
            }),
        );
        state.active_range = UsageOverlayRange::Day;
        assert!(state.has_cached_report_for_active_range());
        state.active_range = UsageOverlayRange::Month;
        assert_eq!(
            state.has_cached_report_for_active_range(),
            day_from == day_to && day_to.ends_with("-01")
        );
        state.active_range = UsageOverlayRange::Day;

        assert!(state.can_manual_refresh(true));
        assert!(!state.can_manual_refresh(false));

        let registry = ProviderRegistry::default();
        let wait_secs =
            state.min_cooldown_wait_seconds(&registry, &[], 1_700_000_000_000, NaraDisplayLang::Ko);
        assert!(wait_secs.is_some_and(|s| s > 0));

        let (_, accounts) = state.build_limit_inputs(&registry, &[], NaraDisplayLang::Ko);
        assert_eq!(accounts[0].windows[0].measured_at_label, None);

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

    #[test]
    fn host_switch_discards_stale_responses_and_billing_inactive_uses_account_status() {
        let mut state = UsageOverlayState::default();
        state.sync_host_context("mac-a", "Mac A", 1);
        let req_gen = state.begin_report_request(
            "mac-a".to_string(),
            "Mac A".to_string(),
            1,
            "2026-12-28".to_string(),
            "2026-12-28".to_string(),
            None,
            false,
        );
        assert!(state.is_overlay_report_gen(req_gen));

        state.sync_host_context("mac-b", "Mac B", 2);
        assert_eq!(state.host_options().len(), 1);
        assert_eq!(state.host_options()[0].id, "mac-b");
        assert!(!state.apply_pending_report_result(
            req_gen,
            1,
            2,
            Ok(UsageReportResponse::default()),
        ));
        assert!(!state.apply_limits_result_for(
            "mac-a",
            "Mac A",
            1,
            2,
            Ok(RateLimitsResponse::default()),
        ));

        let fake_billing_limits = RateLimitsResponse {
            host_id: None,
            summary: Some(SubscriptionSummary {
                refresh_after_seconds: 60,
                entries: vec![SubscriptionEntry {
                    provider: "codex".to_string(),
                    account_id: "acc-bill".to_string(),
                    display_name: "Codex".to_string(),
                    account_label: Some("default:codex".to_string()),
                    source: "subscription".to_string(),
                    state: "ok".to_string(),
                    remaining_percent: Some(50),
                    observed_at: None,
                    resets_at: None,
                    window_id: None,
                    unavailable_reason: None,
                    validity: None,
                    next_fetch_allowed_at: None,
                    manual_refresh_allowed: None,
                    min_interval_seconds: None,
                    ..Default::default()
                }],
            }),
            windows: Vec::new(),
            warn_percent: Some(80.0),
            billing: serde_json::json!({ "other": "billing_inactive" }),
        };
        assert!(state.apply_limits_result_for("mac-b", "Mac B", 2, 2, Ok(fake_billing_limits),));

        let registry = ProviderRegistry::default();
        let (_, no_status) = state.build_limit_inputs(&registry, &[], NaraDisplayLang::Ko);
        assert_eq!(no_status[0].account_label, "내 계정");
        assert!(!no_status[0].billing_inactive);
        assert_ne!(
            no_status[0].unavailable_reason.as_deref(),
            Some("billing_inactive")
        );

        let acc_status = ProviderAccountWithStatus {
            account: desk_protocol::provider_accounts::ProviderAccount {
                id: "acc-bill".to_string(),
                provider_kind: "codex".to_string(),
                label: "예비 계정".to_string(),
                default_display_number: None,
                display_alias: None,
                auth_generation: None,
                auth_mode:
                    desk_protocol::provider_accounts::ProviderAccountAuthMode::SubscriptionCli,
                profile_isolation: desk_protocol::provider_accounts::ProfileIsolation::IsolatedDir,
                profile_dir: None,
                vault_secret_ref: None,
                endpoint_url: None,
                enabled: true,
                priority: 0,
                default_model: None,
                default_effort: None,
                created_at: "2026-12-28T00:00:00Z".to_string(),
                updated_at: "2026-12-28T00:00:00Z".to_string(),
                archived_at: None,
            },
            status: desk_protocol::provider_accounts::ProviderAccountStatus {
                account_id: "acc-bill".to_string(),
                auth_state: desk_protocol::provider_accounts::AccountAuthState::default(),
                verification_state: None,
                isolation_status: None,
                identity_source: None,
                identity_subject: None,
                identity_org: None,
                auth_generation: None,
                failure_class: Some("billing_inactive".to_string()),
                usage: None,
                account_email: None,
                login_expires_at: None,
                quota_snapshot: desk_protocol::provider_accounts::AccountQuotaSnapshot::default(),
                cooldown_until: None,
                last_checked_at: None,
                host_compatibility: desk_protocol::provider_accounts::HostCompatibility::LocalOnly,
                error_message: None,
            },
        };

        let (_, with_status) =
            state.build_limit_inputs(&registry, &[acc_status], NaraDisplayLang::Ko);
        assert!(with_status[0].billing_inactive);
    }

    #[test]
    fn switching_hosts_prunes_previous_host_data_and_triggers_loading_for_new_host() {
        let mut state = UsageOverlayState::default();
        let registry = ProviderRegistry::default();
        let (today_from, today_to) = active_report_dates(UsageOverlayRange::Week);
        state.active_range = UsageOverlayRange::Week;
        state.sync_host_context("mac-a", "Mac A", 1);
        state.apply_limits_result(
            "mac-a",
            "Mac A",
            Ok(RateLimitsResponse {
                host_id: None,
                summary: Some(SubscriptionSummary {
                    refresh_after_seconds: 60,
                    entries: vec![SubscriptionEntry {
                        provider: "claude".to_string(),
                        account_id: "a-mac-a".to_string(),
                        display_name: "Claude".to_string(),
                        account_label: Some("Mac A 계정".to_string()),
                        source: "subscription".to_string(),
                        state: "ok".to_string(),
                        remaining_percent: Some(80),
                        observed_at: None,
                        resets_at: None,
                        window_id: None,
                        unavailable_reason: None,
                        validity: None,
                        next_fetch_allowed_at: None,
                        manual_refresh_allowed: None,
                        min_interval_seconds: None,
                        ..Default::default()
                    }],
                }),
                windows: Vec::new(),
                warn_percent: Some(80.0),
                billing: serde_json::json!({}),
            }),
        );
        state.apply_report_result(
            "mac-a",
            "Mac A",
            &today_from,
            &today_to,
            Ok(UsageReportResponse {
                totals: TokenCountsSummary {
                    total_tokens: 1_500,
                    cost_usd: 3.0,
                    resolved_cost_usd: Some(3.0),
                    cost_status: "reported".to_string(),
                    ..Default::default()
                },
                series: BTreeMap::from([(
                    "provider".to_string(),
                    vec![UsageSeriesRecord {
                        key: "claude".to_string(),
                        label: "Claude".to_string(),
                        tokens: 1_500,
                        cost_usd: 3.0,
                        resolved_cost_usd: Some(3.0),
                        cost_status: "reported".to_string(),
                        ..Default::default()
                    }],
                )]),
                ..Default::default()
            }),
        );
        assert!(state.has_cached_report_for_active_range());
        assert_eq!(state.build_report_inputs(&registry).len(), 1);
        assert_eq!(
            state
                .build_limit_inputs(&registry, &[], NaraDisplayLang::Ko)
                .1
                .len(),
            1
        );

        state.sync_host_context("mac-b", "Mac B", 2);
        assert_eq!(state.host_options().len(), 1);
        assert_eq!(state.host_options()[0].id, "mac-b");
        assert!(state.limits_by_host.is_empty());
        assert!(state.report_cache.is_empty());
        assert!(state.build_report_inputs(&registry).is_empty());
        assert!(
            state
                .build_limit_inputs(&registry, &[], NaraDisplayLang::Ko)
                .1
                .is_empty()
        );
        assert!(state.provider_options(&registry).is_empty());
        assert!(!state.has_cached_report_for_active_range());
        assert!(state.loading_limits);
        assert!(state.loading_report);
    }

    #[test]
    fn stale_report_error_does_not_overwrite_active_request_loading_or_error() {
        let mut state = UsageOverlayState::default();
        state.sync_host_context("local", "로컬 · 이 Mac", 1);
        state.loading_report = true;

        let stale_gen = state.begin_report_request(
            "local".to_string(),
            "로컬 · 이 Mac".to_string(),
            1,
            "2026-12-28".to_string(),
            "2026-12-28".to_string(),
            None,
            false,
        );
        let active_gen = state.begin_report_request(
            "local".to_string(),
            "로컬 · 이 Mac".to_string(),
            1,
            "2026-12-21".to_string(),
            "2026-12-28".to_string(),
            Some("claude".to_string()),
            false,
        );

        assert!(!state.apply_pending_report_result(
            stale_gen,
            1,
            1,
            Err("stale timeout".to_string()),
        ));
        assert!(state.loading_report);
        assert_eq!(state.report_error, None);

        assert!(state.apply_pending_report_result(
            active_gen,
            1,
            1,
            Ok(UsageReportResponse::default()),
        ));
        assert!(!state.loading_report);
        assert_eq!(state.report_error, None);
    }

    #[test]
    fn deserializes_4342_account_fields_and_escape_steps_back_from_detail() {
        let limits: RateLimitsResponse = serde_json::from_str(
            r#"{
                "hostId": "env-abc123",
                "windows": [{
                    "hostId": "env-abc123",
                    "provider": "claude",
                    "accountId": "acc-1",
                    "windowId": "five_hour",
                    "status": "ok",
                    "usedPercent": 99.6,
                    "observedAt": "2026-12-28T04:00:00Z",
                    "quotaOrigin": "shared",
                    "quotaScope": "shared_account_pool",
                    "sharedPoolId": "env-abc123:claude:pool:deadbeef",
                    "remainingIsZero": false
                }],
                "summary": {
                    "refreshAfterSeconds": 60,
                    "entries": [{
                        "hostId": "env-abc123",
                        "provider": "claude",
                        "accountId": "acc-1",
                        "displayName": "Claude",
                        "accountLabel": "공유 계정",
                        "source": "account",
                        "state": "available",
                        "remainingPercent": 0,
                        "observedAt": null,
                        "resetsAt": null,
                        "windowId": "five_hour",
                        "quotaOrigin": "future_unknown_variant",
                        "quotaScope": "future_scope_variant",
                        "sharedAccountCount": 2,
                        "remainingIsZero": false
                    }]
                }
            }"#,
        )
        .expect("deserialize #4342 limits");
        assert_eq!(limits.host_id.as_deref(), Some("env-abc123"));
        assert_eq!(
            limits.windows[0].quota_origin,
            Some(desk_protocol::QuotaOrigin::Shared)
        );
        assert_eq!(
            limits.windows[0].quota_scope,
            Some(desk_protocol::QuotaScope::SharedAccountPool)
        );
        assert_eq!(limits.windows[0].remaining_is_zero, Some(false));
        let entry = &limits.summary.as_ref().unwrap().entries[0];
        assert_eq!(
            entry.quota_origin,
            Some(desk_protocol::QuotaOrigin::Unknown)
        );
        assert_eq!(entry.quota_scope, Some(desk_protocol::QuotaScope::Unknown));
        assert_eq!(entry.shared_account_count, Some(2));

        let report: UsageReportResponse = serde_json::from_str(
            r#"{
                "hostId": "env-abc123",
                "from": "2026-12-22",
                "to": "2026-12-28",
                "days": ["2026-12-28"],
                "byAccount": [{
                    "key": "claude:acc-1",
                    "hostId": "env-abc123",
                    "provider": "claude",
                    "accountId": "acc-1",
                    "label": "내 계정",
                    "totals": { "totalTokens": 500, "turns": 1 }
                }],
                "dailyByAccount": [{
                    "date": "2026-12-28",
                    "hostId": "env-abc123",
                    "provider": "claude",
                    "accountId": "acc-1",
                    "label": "내 계정",
                    "totals": { "totalTokens": 500, "turns": 1 }
                }]
            }"#,
        )
        .expect("deserialize #4342 report");
        assert_eq!(report.host_id.as_deref(), Some("env-abc123"));
        assert_eq!(report.by_account[0].account_id, "acc-1");
        assert_eq!(report.daily_by_account[0].date, "2026-12-28");

        let mut state = UsageOverlayState::default();
        state.open = true;
        state.open_filter_menu = Some(UsageFilterMenu::Host);
        state.selected_account_key = Some("us_env-abc123_claude_acc-1".to_string());
        assert!(state.handle_escape());
        assert_eq!(state.open_filter_menu, None);
        assert!(state.selected_account_key.is_some());
        assert!(state.open);

        assert!(state.handle_escape());
        assert_eq!(state.selected_account_key, None);
        assert!(state.open);

        assert!(state.handle_escape());
        assert!(!state.open);

        let mut filter_state = UsageOverlayState::default();
        filter_state.sync_host_context("local", "이 Mac", 1);
        filter_state.apply_limits_result("local", "이 Mac", Ok(limits));
        let (day_from, day_to) = active_report_dates(UsageOverlayRange::Week);
        filter_state.apply_report_result("local", "이 Mac", &day_from, &day_to, Ok(report));
        let registry = ProviderRegistry::default();
        let (_, limit_inputs) =
            filter_state.build_limit_inputs(&registry, &[], NaraDisplayLang::Ko);
        assert_eq!(limit_inputs[0].host_id, "local");
        assert_eq!(limit_inputs[0].windows[0].host_id, "local");
        let report_inputs = filter_state.build_report_inputs(&registry);
        assert_eq!(report_inputs[0].host_id, "local");
        assert_eq!(report_inputs[0].account_series[0].host_id, "local");
    }
}
