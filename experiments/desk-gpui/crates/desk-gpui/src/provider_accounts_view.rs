use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use desk_protocol::{
    AccountAuthState, AccountLoginCommandResponse, AutoFailoverScopes, FailoverModelRef,
    HostDeploymentKind, KNOWN_PROVIDER_IDS, ProviderAccountAuthMode, ProviderAccountWithStatus,
    ProviderInfo, RateLimitWindow, Snapshot,
};
use gpui::{
    Div, FontWeight, Hsla, InteractiveElement, ParentElement, Stateful, Styled, div, prelude::*,
    px, rgb, rgba,
};
use serde_json::{Value, json};

use crate::icons::{IconName, icon_svg};
use crate::theme::{
    StatusTone, ThemePalette, danger_pill_colors, primary_action_style, radius, status_pill,
};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StatusBarQuotaWindow {
    pub window_id: String,
    pub window_label_ko: String,
    pub remaining_percent: i64,
    pub resets_at_short: Option<String>,
    pub severity_label_ko: Option<String>,
    pub is_warning: bool,
    pub is_limited: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct StatusBarQuotaMeter {
    pub account_key: String,
    pub provider_kind: String,
    pub label: String,
    pub remaining_percent: Option<u8>,
    pub status_label_ko: Option<String>,
    pub is_warning: bool,
    pub is_limited: bool,
    pub primary_window: Option<StatusBarQuotaWindow>,
    pub windows: Vec<StatusBarQuotaWindow>,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProviderAccountSearchState {
    pub search_query: String,
}

#[allow(dead_code)]
impl ProviderAccountSearchState {
    pub fn set_query(&mut self, query: impl Into<String>) {
        self.search_query = query.into();
    }

    pub fn clear(&mut self) {
        self.search_query.clear();
    }

    pub fn is_active(&self) -> bool {
        !self.search_query.trim().is_empty()
    }

    pub fn filter_accounts<'a>(
        &self,
        state: &'a ProviderAccountsViewState,
    ) -> Vec<(usize, &'a ProviderAccountWithStatus)> {
        state.filter_accounts(&self.search_query)
    }
}

#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderAccountSearchAction {
    FocusSearch,
    SetQuery(String),
    ClearQuery,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderToggleRow {
    pub id: String,
    pub display_name: String,
    pub model_count: usize,
    pub is_disabled: bool,
    pub can_toggle: bool,
}

pub fn normalize_provider_id(id: &str) -> &str {
    match id.trim() {
        "claude-code" => "claude",
        other => other,
    }
}

pub fn is_provider_in_disabled_list(id: &str, disabled: &[String]) -> bool {
    let norm = normalize_provider_id(id);
    !norm.is_empty()
        && disabled
            .iter()
            .any(|entry| normalize_provider_id(entry) == norm)
}

pub fn extract_disabled_providers_from_settings(settings: &Value) -> Vec<String> {
    settings
        .get("providers")
        .and_then(|p| p.get("disabled"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default()
}

#[derive(Debug, Clone)]
pub enum ProviderSettingsAction {
    OpenAddAccount,
    ToggleProviderEnabled { id: String, enabled: bool },
    ToggleAccountEnabled { id: String, enabled: bool },
    ReorderAccounts(Vec<String>),
    ProbeAccount(String),
    ShowLoginCommand(String),
    DeleteAccount(String),
    DismissLoginCommand,
    PatchFailoverSettings(Value),
}

#[derive(Debug, Clone)]
pub struct ProviderAccountsViewState {
    pub installed_providers: Vec<ProviderInfo>,
    pub disabled_providers: Vec<String>,
    pub accounts: Vec<ProviderAccountWithStatus>,
    pub host_kind: HostDeploymentKind,
    pub is_b_off: bool,
    pub windows: Vec<RateLimitWindow>,
    pub auto_switch_on_limit: bool,
    pub return_on_reset: bool,
    pub scopes: AutoFailoverScopes,
    pub failover_chain: Vec<FailoverModelRef>,
    pub busy: bool,
    pub error_message: Option<String>,
    pub probing_account_id: Option<String>,
    pub login_command: Option<AccountLoginCommandResponse>,
}

impl Default for ProviderAccountsViewState {
    fn default() -> Self {
        Self {
            installed_providers: Vec::new(),
            disabled_providers: Vec::new(),
            accounts: Vec::new(),
            host_kind: HostDeploymentKind::LocalOther,
            is_b_off: false,
            windows: Vec::new(),
            auto_switch_on_limit: true,
            return_on_reset: true,
            scopes: AutoFailoverScopes::default(),
            failover_chain: Vec::new(),
            busy: false,
            error_message: None,
            probing_account_id: None,
            login_command: None,
        }
    }
}

impl ProviderAccountsViewState {
    pub fn sync_from_snapshot(&mut self, snap: &Snapshot) {
        self.installed_providers = snap.runner.providers.clone();
        self.sync_from_settings(&snap.settings);
    }

    pub fn sync_from_settings(&mut self, settings: &Value) {
        self.disabled_providers = extract_disabled_providers_from_settings(settings);
        let Some(providers) = settings.get("providers") else {
            return;
        };
        if let Some(b) = providers.get("autoSwitchOnLimit").and_then(Value::as_bool) {
            self.auto_switch_on_limit = b;
        }
        if let Some(b) = providers.get("returnOnReset").and_then(Value::as_bool) {
            self.return_on_reset = b;
        }
        if let Some(scopes_val) = providers.get("autoFailoverScopes")
            && let Ok(parsed) = serde_json::from_value::<AutoFailoverScopes>(scopes_val.clone())
        {
            self.scopes = parsed;
        }
        if let Some(chain_val) = providers.get("failoverChain")
            && let Ok(parsed) = serde_json::from_value::<Vec<FailoverModelRef>>(chain_val.clone())
        {
            self.failover_chain = parsed;
        }
    }

    pub fn is_provider_disabled(&self, provider_id: &str) -> bool {
        is_provider_in_disabled_list(provider_id, &self.disabled_providers)
    }

    pub fn provider_toggle_rows(&self) -> Vec<ProviderToggleRow> {
        let mut rows: Vec<ProviderToggleRow> = Vec::new();
        if self.installed_providers.is_empty() {
            for id in KNOWN_PROVIDER_IDS {
                rows.push(ProviderToggleRow {
                    id: (*id).to_string(),
                    display_name: display_provider_name(id).to_string(),
                    model_count: 0,
                    is_disabled: self.is_provider_disabled(id),
                    can_toggle: true,
                });
            }
        } else {
            for p in &self.installed_providers {
                let norm = normalize_provider_id(&p.id);
                let display_name = if p.display_name.trim().is_empty() {
                    display_provider_name(norm).to_string()
                } else {
                    p.display_name.clone()
                };
                rows.push(ProviderToggleRow {
                    id: norm.to_string(),
                    display_name,
                    model_count: p.models.len(),
                    is_disabled: self.is_provider_disabled(norm),
                    can_toggle: KNOWN_PROVIDER_IDS.contains(&norm),
                });
            }
        }
        for disabled_id in &self.disabled_providers {
            let norm = normalize_provider_id(disabled_id);
            if !norm.is_empty() && !rows.iter().any(|r| r.id == norm) {
                rows.push(ProviderToggleRow {
                    id: norm.to_string(),
                    display_name: display_provider_name(norm).to_string(),
                    model_count: 0,
                    is_disabled: true,
                    can_toggle: KNOWN_PROVIDER_IDS.contains(&norm),
                });
            }
        }
        rows
    }

    pub fn eligible_chain_candidates(&self) -> Vec<&ProviderAccountWithStatus> {
        self.accounts
            .iter()
            .filter(|item| {
                if !item.account.enabled
                    || item.account.archived_at.is_some()
                    || self.is_provider_disabled(&item.account.provider_kind)
                {
                    return false;
                }
                if matches!(
                    item.status.auth_state,
                    AccountAuthState::NotConnected
                        | AccountAuthState::NeedsLogin
                        | AccountAuthState::MissingKey
                        | AccountAuthState::Error
                ) {
                    return false;
                }
                if item.status.auth_state == AccountAuthState::Ready
                    || item.account.auth_mode == ProviderAccountAuthMode::LocalNone
                {
                    return true;
                }
                if item.account.auth_mode == ProviderAccountAuthMode::ApiKey
                    && item.account.vault_secret_ref.is_some()
                {
                    return true;
                }
                item.status.auth_state == AccountAuthState::Unknown
                    && item.account.id.starts_with("default:")
            })
            .collect()
    }

    pub fn active_account_ids_by_provider(&self) -> HashMap<String, String> {
        let mut selected: HashMap<String, (u8, String)> = HashMap::new();
        for item in &self.accounts {
            if !item.account.enabled
                || item.account.archived_at.is_some()
                || self.is_provider_disabled(&item.account.provider_kind)
            {
                continue;
            }
            let tier = match item.status.auth_state {
                AccountAuthState::Ready => 0,
                AccountAuthState::Expiring => 1,
                AccountAuthState::Unknown
                    if item.account.auth_mode == ProviderAccountAuthMode::LocalNone =>
                {
                    2
                }
                _ => continue,
            };
            let provider_key = normalize_provider_id(&item.account.provider_kind).to_string();
            let replace = match selected.get(&provider_key) {
                None => true,
                Some((best_tier, _)) => tier < *best_tier,
            };
            if replace {
                selected.insert(provider_key, (tier, item.account.id.clone()));
            }
        }
        selected
            .into_iter()
            .map(|(provider, (_, id))| (provider, id))
            .collect()
    }

    #[allow(dead_code)]
    pub fn is_active_account(&self, account_id: &str) -> bool {
        self.active_account_ids_by_provider()
            .values()
            .any(|id| id == account_id)
    }

    pub fn account_matches_query(item: &ProviderAccountWithStatus, query: &str) -> bool {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return true;
        }
        let acct = &item.account;
        let status = &item.status;
        let provider_norm = normalize_provider_id(&acct.provider_kind);
        let provider_display = display_provider_name(&acct.provider_kind);
        let provider_norm_display = display_provider_name(provider_norm);
        let (auth_ko, _) = auth_state_badge(status.auth_state);
        let auth_wire = auth_state_search_key(status.auth_state);
        let auth_mode_ko = auth_mode_text(acct.auth_mode);
        let enabled_text = if acct.enabled { "활성 사용중" } else { "비활성" };

        let haystack = [
            acct.label.as_str(),
            acct.provider_kind.as_str(),
            provider_norm,
            provider_display,
            provider_norm_display,
            acct.id.as_str(),
            status.account_email.as_deref().unwrap_or(""),
            auth_ko,
            auth_wire,
            auth_mode_ko,
            enabled_text,
        ];

        trimmed.split_whitespace().all(|token| {
            let needle = token.to_lowercase();
            let norm_needle = normalize_provider_id(&needle);
            haystack.iter().any(|field| {
                if field.is_empty() {
                    return false;
                }
                let lower = field.to_lowercase();
                lower.contains(&needle) || (norm_needle != needle && lower.contains(norm_needle))
            })
        })
    }

    pub fn filter_accounts(&self, query: &str) -> Vec<(usize, &ProviderAccountWithStatus)> {
        self.accounts
            .iter()
            .enumerate()
            .filter(|(_, item)| Self::account_matches_query(item, query))
            .collect()
    }

    pub fn status_bar_meters(&self) -> Vec<StatusBarQuotaMeter> {
        self.status_bar_meters_with_tz_offset(local_tz_offset_minutes())
    }

    pub fn status_bar_meters_with_tz_offset(
        &self,
        tz_offset_minutes: i32,
    ) -> Vec<StatusBarQuotaMeter> {
        let mut windows_by_account: HashMap<String, Vec<&RateLimitWindow>> = HashMap::new();
        let mut window_order: Vec<String> = Vec::new();
        for w in &self.windows {
            if is_window_inactive(w) {
                continue;
            }
            let key = w
                .account_id
                .clone()
                .unwrap_or_else(|| format!("default:{}", w.provider));
            let entry = windows_by_account.entry(key.clone()).or_insert_with(|| {
                window_order.push(key);
                Vec::new()
            });
            let norm_id = normalize_window_id(&w.window_id);
            if let Some(pos) = entry
                .iter()
                .position(|prev| normalize_window_id(&prev.window_id) == norm_id)
            {
                if window_used_score(w) > window_used_score(entry[pos]) {
                    entry[pos] = w;
                }
            } else {
                entry.push(w);
            }
        }

        let all_account_ids: HashSet<&str> = self
            .accounts
            .iter()
            .map(|item| item.account.id.as_str())
            .collect();
        let visible_accounts: Vec<&ProviderAccountWithStatus> = self
            .accounts
            .iter()
            .filter(|item| {
                if !item.account.enabled || item.account.archived_at.is_some() {
                    return false;
                }
                let has_active_window = windows_by_account.contains_key(&item.account.id)
                    || item
                        .status
                        .quota_snapshot
                        .windows
                        .iter()
                        .any(|w| !is_window_inactive(w));
                let is_connected_state = matches!(
                    item.status.auth_state,
                    AccountAuthState::Ready | AccountAuthState::Expiring
                );
                let is_custom_active = !item.account.id.starts_with("default:")
                    && !matches!(
                        item.status.auth_state,
                        AccountAuthState::NotConnected | AccountAuthState::Unknown
                    );
                has_active_window || is_connected_state || is_custom_active
            })
            .collect();
        let orphan_keys: Vec<String> = window_order
            .into_iter()
            .filter(|key| !all_account_ids.contains(key.as_str()))
            .collect();

        let mut provider_counts: HashMap<&str, usize> = HashMap::new();
        for item in &visible_accounts {
            *provider_counts
                .entry(item.account.provider_kind.as_str())
                .or_insert(0) += 1;
        }
        for key in &orphan_keys {
            if let Some(ws) = windows_by_account.get(key)
                && let Some(first) = ws.first()
            {
                *provider_counts.entry(first.provider.as_str()).or_insert(0) += 1;
            }
        }

        let mut meters = Vec::with_capacity(visible_accounts.len() + orphan_keys.len());
        for item in visible_accounts {
            let provider_kind = &item.account.provider_kind;
            let base_name = display_provider_name(provider_kind);
            let multi = provider_counts.get(provider_kind.as_str()).copied().unwrap_or(0) > 1;
            let trimmed_label = item.account.label.trim();
            let label = if multi && !trimmed_label.is_empty() {
                format!("{base_name} · {trimmed_label}")
            } else {
                base_name.to_string()
            };

            let raw_windows: Vec<&RateLimitWindow> = windows_by_account
                .get(&item.account.id)
                .cloned()
                .unwrap_or_else(|| {
                    item.status
                        .quota_snapshot
                        .windows
                        .iter()
                        .filter(|w| !is_window_inactive(w))
                        .collect()
                });
            let (windows, primary_window) =
                collect_sorted_windows(&raw_windows, tz_offset_minutes);

            if let Some(primary) = &primary_window {
                meters.push(StatusBarQuotaMeter {
                    account_key: item.account.id.clone(),
                    provider_kind: provider_kind.clone(),
                    label,
                    remaining_percent: Some(primary.remaining_percent.clamp(0, 100) as u8),
                    status_label_ko: None,
                    is_warning: primary.is_warning,
                    is_limited: primary.is_limited,
                    primary_window,
                    windows,
                });
                continue;
            }

            let (status_text, auth_warning) = status_bar_auth_copy(item.status.auth_state);
            let window_warning = raw_windows
                .iter()
                .any(|w| w.status.trim().eq_ignore_ascii_case("warning"));
            meters.push(StatusBarQuotaMeter {
                account_key: item.account.id.clone(),
                provider_kind: provider_kind.clone(),
                label,
                remaining_percent: None,
                status_label_ko: Some(status_text.to_string()),
                is_warning: auth_warning || window_warning,
                is_limited: false,
                primary_window: None,
                windows: Vec::new(),
            });
        }

        for key in orphan_keys {
            let Some(raw_windows) = windows_by_account.get(&key) else {
                continue;
            };
            let Some(first) = raw_windows.first() else {
                continue;
            };
            let (windows, primary_window) =
                collect_sorted_windows(raw_windows, tz_offset_minutes);
            let multi = provider_counts
                .get(first.provider.as_str())
                .copied()
                .unwrap_or(0)
                > 1;
            let base_name = display_provider_name(&first.provider);
            let label = match first
                .account_label
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(acct) if multi => format!("{base_name} · {acct}"),
                _ => base_name.to_string(),
            };
            let remaining = primary_window
                .as_ref()
                .map(|w| w.remaining_percent.clamp(0, 100) as u8);
            let is_limited = primary_window
                .as_ref()
                .map(|w| w.is_limited)
                .unwrap_or_else(|| {
                    raw_windows
                        .iter()
                        .any(|w| w.status.trim().eq_ignore_ascii_case("limited"))
                });
            let is_warning = primary_window
                .as_ref()
                .map(|w| w.is_warning)
                .unwrap_or_else(|| {
                    !is_limited
                        && raw_windows
                            .iter()
                            .any(|w| w.status.trim().eq_ignore_ascii_case("warning"))
                });
            meters.push(StatusBarQuotaMeter {
                account_key: key,
                provider_kind: first.provider.clone(),
                label,
                remaining_percent: remaining,
                status_label_ko: if remaining.is_none() {
                    Some("—".to_string())
                } else {
                    None
                },
                is_warning,
                is_limited,
                primary_window,
                windows,
            });
        }

        meters
    }

    pub fn reorder_accounts_ids(&self, index: usize, delta: isize) -> Option<Vec<String>> {
        let target = index as isize + delta;
        if target < 0 || (target as usize) >= self.accounts.len() {
            return None;
        }
        let mut ids: Vec<String> = self
            .accounts
            .iter()
            .map(|a| a.account.id.clone())
            .collect();
        ids.swap(index, target as usize);
        Some(ids)
    }

    pub fn append_chain_candidate(&self, account_id: &str) -> Option<Vec<FailoverModelRef>> {
        if self.failover_chain.len() >= 8 {
            return None;
        }
        let candidate = self
            .eligible_chain_candidates()
            .into_iter()
            .find(|c| c.account.id == account_id)?;
        let mut next = self.failover_chain.clone();
        next.push(FailoverModelRef {
            provider: candidate.account.provider_kind.clone(),
            model: candidate
                .account
                .default_model
                .clone()
                .unwrap_or_else(|| "default".to_string()),
            effort: candidate.account.default_effort.clone(),
            account_id: Some(candidate.account.id.clone()),
        });
        Some(next)
    }

    pub fn reorder_chain(&self, index: usize, delta: isize) -> Option<Vec<FailoverModelRef>> {
        let target = index as isize + delta;
        if target < 0 || (target as usize) >= self.failover_chain.len() {
            return None;
        }
        let mut next = self.failover_chain.clone();
        next.swap(index, target as usize);
        Some(next)
    }

    pub fn remove_chain(&self, index: usize) -> Vec<FailoverModelRef> {
        let mut next = self.failover_chain.clone();
        if index < next.len() {
            next.remove(index);
        }
        next
    }
}

pub fn display_provider_name(kind: &str) -> &str {
    match kind {
        "claude" => "Claude",
        "codex" => "Codex",
        "agy" => "Antigravity",
        "opencode" => "OpenCode",
        "cursor" => "Cursor",
        "grok" => "Grok",
        "gemini" => "Gemini",
        "ollama" => "Ollama",
        "lmstudio" => "LM Studio",
        "openai_compat" => "OpenAI 호환",
        _ => kind,
    }
}

fn is_window_inactive(w: &RateLimitWindow) -> bool {
    w.stale || w.status.trim().eq_ignore_ascii_case("expired")
}

fn normalize_window_id(id: &str) -> String {
    match id.trim().to_ascii_lowercase().as_str() {
        "five_hour" | "5hour" | "5h" => "5h".to_string(),
        "seven_day" | "7d" | "week" | "weekly" => "weekly".to_string(),
        "seven_day_opus" | "weekly_opus" | "weekly-opus" => "weekly-opus".to_string(),
        "seven_day_sonnet" | "weekly_sonnet" | "weekly-sonnet" => "weekly-sonnet".to_string(),
        "1d" | "24h" | "daily" => "daily".to_string(),
        "30d" | "monthly" => "monthly".to_string(),
        other => other.to_string(),
    }
}

fn window_sort_rank(window_id: &str) -> u8 {
    match normalize_window_id(window_id).as_str() {
        "5h" | "session" => 0,
        "daily" => 1,
        "weekly" => 2,
        "weekly-opus" => 3,
        "weekly-sonnet" => 4,
        "monthly" => 5,
        _ => 6,
    }
}

pub fn format_window_label_ko(window_id: &str, label: &str) -> String {
    match normalize_window_id(window_id).as_str() {
        "5h" | "5시간" => return "5시간 남음".to_string(),
        "weekly" | "주간" => return "주간 남음".to_string(),
        "weekly-opus" => return "주간(Opus) 남음".to_string(),
        "weekly-sonnet" => return "주간(Sonnet) 남음".to_string(),
        "daily" | "일간" => return "일간 남음".to_string(),
        "monthly" | "월간" => return "월간 남음".to_string(),
        "session" => return "세션 남음".to_string(),
        "rpm" => return "분당 요청 남음".to_string(),
        "tpm" => return "분당 토큰 남음".to_string(),
        _ => {}
    }
    let norm_label = normalize_window_id(label);
    match norm_label.as_str() {
        "5h" | "5시간" => return "5시간 남음".to_string(),
        "weekly" | "주간" => return "주간 남음".to_string(),
        "weekly-opus" => return "주간(Opus) 남음".to_string(),
        "weekly-sonnet" => return "주간(Sonnet) 남음".to_string(),
        "daily" | "일간" => return "일간 남음".to_string(),
        "monthly" | "월간" => return "월간 남음".to_string(),
        _ => {}
    }
    let base = if !label.trim().is_empty() {
        label.trim()
    } else {
        window_id.trim()
    };
    if base.is_empty() {
        "한도 남음".to_string()
    } else if base.ends_with("남음") {
        base.to_string()
    } else {
        format!("{base} 남음")
    }
}

fn window_used_score(w: &RateLimitWindow) -> f64 {
    w.used_percent.unwrap_or(if w.status.trim().eq_ignore_ascii_case("limited") {
        100.0
    } else {
        -1.0
    })
}

fn window_remaining_percent(w: &RateLimitWindow) -> Option<u8> {
    let used = w.used_percent.map(|u| u.round().clamp(0.0, 100.0) as u8).or(
        if w.status.trim().eq_ignore_ascii_case("limited") {
            Some(100)
        } else {
            None
        },
    );
    used.map(|u| 100u8.saturating_sub(u))
}

fn build_status_bar_window(
    w: &RateLimitWindow,
    tz_offset_minutes: i32,
) -> Option<StatusBarQuotaWindow> {
    let remaining = window_remaining_percent(w)?;
    let is_limited = w.status.trim().eq_ignore_ascii_case("limited") || remaining == 0;
    let is_warning =
        !is_limited && (w.status.trim().eq_ignore_ascii_case("warning") || remaining <= 20);
    let severity_label_ko = if is_limited {
        Some("없음".to_string())
    } else if is_warning {
        Some("적음".to_string())
    } else {
        None
    };
    let resets_at_short = w
        .resets_at
        .as_deref()
        .and_then(|raw| format_resets_at_short_with_offset(raw, tz_offset_minutes));
    Some(StatusBarQuotaWindow {
        window_id: w.window_id.clone(),
        window_label_ko: format_window_label_ko(&w.window_id, &w.label),
        remaining_percent: i64::from(remaining),
        resets_at_short,
        severity_label_ko,
        is_warning,
        is_limited,
    })
}

fn collect_sorted_windows(
    raw_windows: &[&RateLimitWindow],
    tz_offset_minutes: i32,
) -> (Vec<StatusBarQuotaWindow>, Option<StatusBarQuotaWindow>) {
    let mut windows: Vec<StatusBarQuotaWindow> = raw_windows
        .iter()
        .filter_map(|w| build_status_bar_window(w, tz_offset_minutes))
        .collect();
    windows.sort_by_key(|w| window_sort_rank(&w.window_id));
    let primary_window = windows
        .iter()
        .max_by_key(|w| (w.is_limited, w.is_warning, std::cmp::Reverse(w.remaining_percent)))
        .cloned();
    (windows, primary_window)
}

fn is_leap_year(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(days_since_epoch: i64) -> (i64, u8, u8) {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mut y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    if m <= 2 {
        y += 1;
    }
    (y, m as u8, d as u8)
}

fn parse_utc_offset_minutes(raw: &str) -> Option<i32> {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("z") {
        return Some(0);
    }
    let sign = match trimmed.as_bytes().first().copied() {
        Some(b'+') => 1,
        Some(b'-') => -1,
        _ => return None,
    };
    let digits = &trimmed[1..];
    let (hours, minutes): (i32, i32) = if let Some((h, m)) = digits.split_once(':') {
        if h.len() != 2 || m.len() != 2 {
            return None;
        }
        (h.parse().ok()?, m.parse().ok()?)
    } else if digits.len() == 4 {
        (digits[..2].parse().ok()?, digits[2..4].parse().ok()?)
    } else if digits.len() == 2 {
        (digits.parse().ok()?, 0)
    } else {
        return None;
    };
    if hours > 14 || minutes >= 60 {
        return None;
    }
    Some(sign * (hours * 60 + minutes))
}

fn local_tz_offset_minutes() -> i32 {
    static OFFSET: OnceLock<i32> = OnceLock::new();
    *OFFSET.get_or_init(|| {
        std::process::Command::new("date")
            .arg("+%z")
            .output()
            .ok()
            .filter(|out| out.status.success())
            .and_then(|out| String::from_utf8(out.stdout).ok())
            .and_then(|s| parse_utc_offset_minutes(&s))
            .unwrap_or(540)
    })
}

#[allow(dead_code)]
pub fn format_resets_at_short(raw: &str) -> Option<String> {
    format_resets_at_short_with_offset(raw, local_tz_offset_minutes())
}

pub fn format_resets_at_short_with_offset(raw: &str, tz_offset_minutes: i32) -> Option<String> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if s.len() == 10 && s.as_bytes()[4] == b'-' && s.as_bytes()[7] == b'-' {
        let year: i64 = s[0..4].parse().ok()?;
        let month: i64 = s[5..7].parse().ok()?;
        let day: i64 = s[8..10].parse().ok()?;
        if !(1..=12).contains(&month) || !(1..=days_in_month(year, month)).contains(&day) {
            return None;
        }
        return Some(format!("{month}/{day}"));
    }
    if s.len() < 16 {
        return None;
    }
    let bytes = s.as_bytes();
    if bytes[4] != b'-'
        || bytes[7] != b'-'
        || !matches!(bytes[10], b'T' | b't' | b' ')
        || bytes[13] != b':'
    {
        return None;
    }
    let year: i64 = s[0..4].parse().ok()?;
    let month: i64 = s[5..7].parse().ok()?;
    let day: i64 = s[8..10].parse().ok()?;
    let hour: i64 = s[11..13].parse().ok()?;
    let minute: i64 = s[14..16].parse().ok()?;
    if !(1..=12).contains(&month)
        || !(1..=days_in_month(year, month)).contains(&day)
        || !(0..=23).contains(&hour)
        || !(0..=59).contains(&minute)
    {
        return None;
    }
    let mut rest = &s[16..];
    let mut second: i64 = 0;
    if let Some(after_colon) = rest.strip_prefix(':') {
        let sec_str = after_colon.get(..2)?;
        if !sec_str.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        second = sec_str.parse().ok()?;
        if !(0..=60).contains(&second) {
            return None;
        }
        rest = &after_colon[2..];
    }
    if let Some(after_dot) = rest.strip_prefix('.').or_else(|| rest.strip_prefix(',')) {
        let frac_len = after_dot.bytes().take_while(u8::is_ascii_digit).count();
        if frac_len == 0 {
            return None;
        }
        rest = &after_dot[frac_len..];
    }
    let tz = rest.trim();
    let (local_month, local_day, local_hour, local_minute) = if tz.is_empty() {
        (month as u8, day as u8, hour, minute)
    } else {
        let src_offset_mins = parse_utc_offset_minutes(tz)?;
        let utc_secs = days_from_civil(year, month, day) * 86_400
            + hour * 3600
            + minute * 60
            + second
            - i64::from(src_offset_mins) * 60;
        let local_secs = utc_secs + i64::from(tz_offset_minutes) * 60;
        let local_days = local_secs.div_euclid(86_400);
        let sec_of_day = local_secs.rem_euclid(86_400);
        let (_, m, d) = civil_from_days(local_days);
        (m, d, sec_of_day / 3600, (sec_of_day % 3600) / 60)
    };
    if local_hour == 0 && local_minute == 0 {
        Some(format!("{local_month}/{local_day}"))
    } else {
        Some(format!(
            "{local_month}/{local_day} {local_hour:02}:{local_minute:02}"
        ))
    }
}

fn status_bar_auth_copy(state: AccountAuthState) -> (&'static str, bool) {
    match state {
        AccountAuthState::NeedsLogin => ("로그아웃됨", true),
        AccountAuthState::MissingKey => ("키 없음", true),
        AccountAuthState::Error => ("오류", true),
        AccountAuthState::NotConnected => ("연결 안 함", false),
        AccountAuthState::Ready | AccountAuthState::Expiring | AccountAuthState::Unknown => {
            ("—", false)
        }
    }
}

fn auth_state_search_key(state: AccountAuthState) -> &'static str {
    match state {
        AccountAuthState::Ready => "ready",
        AccountAuthState::NotConnected => "not_connected",
        AccountAuthState::NeedsLogin => "needs_login",
        AccountAuthState::MissingKey => "missing_key",
        AccountAuthState::Expiring => "expiring",
        AccountAuthState::Error => "error",
        AccountAuthState::Unknown => "unknown",
    }
}

fn auth_state_badge(state: AccountAuthState) -> (&'static str, StatusTone) {
    match state {
        AccountAuthState::Ready => ("준비됨", StatusTone::Done),
        AccountAuthState::NotConnected => ("연결 안 함", StatusTone::Idle),
        AccountAuthState::NeedsLogin => ("로그인 필요", StatusTone::Needs),
        AccountAuthState::MissingKey => ("키 없음", StatusTone::Needs),
        AccountAuthState::Expiring => ("만료 임박", StatusTone::Needs),
        AccountAuthState::Error => ("오류", StatusTone::Failed),
        AccountAuthState::Unknown => ("확인 필요", StatusTone::Idle),
    }
}

fn auth_mode_text(mode: ProviderAccountAuthMode) -> &'static str {
    match mode {
        ProviderAccountAuthMode::SubscriptionCli => "CLI 로그인",
        ProviderAccountAuthMode::ApiKey => "API 키",
        ProviderAccountAuthMode::LocalNone => "로컬",
    }
}

pub fn render_provider_accounts_settings(
    state: &ProviderAccountsViewState,
    palette: &'static ThemePalette,
    on_action: impl Fn(ProviderSettingsAction) + Clone + 'static,
) -> Div {
    render_provider_accounts_settings_observed(state, palette, on_action, None)
}

pub fn render_provider_accounts_settings_observed(
    state: &ProviderAccountsViewState,
    palette: &'static ThemePalette,
    on_action: impl Fn(ProviderSettingsAction) + Clone + 'static,
    probe: Option<crate::bots_pane::LayoutProbe>,
) -> Div {
    render_provider_accounts_settings_observed_internal(state, "", palette, on_action, None, probe)
}

#[allow(dead_code)]
pub fn render_provider_accounts_settings_with_search(
    state: &ProviderAccountsViewState,
    search_query: &str,
    palette: &'static ThemePalette,
    on_action: impl Fn(ProviderSettingsAction) + Clone + 'static,
    on_search: impl Fn(ProviderAccountSearchAction) + Clone + 'static,
) -> Div {
    render_provider_accounts_settings_observed_with_search(
        state,
        search_query,
        palette,
        on_action,
        on_search,
        None,
    )
}

#[allow(dead_code)]
pub fn render_provider_accounts_settings_observed_with_search(
    state: &ProviderAccountsViewState,
    search_query: &str,
    palette: &'static ThemePalette,
    on_action: impl Fn(ProviderSettingsAction) + Clone + 'static,
    on_search: impl Fn(ProviderAccountSearchAction) + Clone + 'static,
    probe: Option<crate::bots_pane::LayoutProbe>,
) -> Div {
    render_provider_accounts_settings_observed_internal(
        state,
        search_query,
        palette,
        on_action,
        Some(std::sync::Arc::new(on_search)),
        probe,
    )
}

type SearchCallback = Option<std::sync::Arc<dyn Fn(ProviderAccountSearchAction) + 'static>>;

fn render_provider_accounts_settings_observed_internal(
    state: &ProviderAccountsViewState,
    search_query: &str,
    palette: &'static ThemePalette,
    on_action: impl Fn(ProviderSettingsAction) + Clone + 'static,
    on_search: SearchCallback,
    probe: Option<crate::bots_pane::LayoutProbe>,
) -> Div {
    let (action_bg, action_fg) = primary_action_style(palette, true);
    let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
    let is_filtering = !search_query.trim().is_empty();
    let filtered_accounts = state.filter_accounts(search_query);
    let active_by_provider = state.active_account_ids_by_provider();
    let active_ids: HashSet<&str> = active_by_provider.values().map(String::as_str).collect();

    let mut accounts_card = div()
        .relative()
        .w_full()
        .max_w(px(760.0))
        .flex_shrink_0()
        .p(px(16.0))
        .rounded(px(radius::XL))
        .bg(rgb(palette.s1))
        .border_1()
        .border_color(rgba(palette.line))
        .shadow(palette.lift_1())
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .child(
                    div()
                        .min_w(px(160.0))
                        .max_w_full()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .gap(px(3.0))
                        .child(
                            div()
                                .text_size(px(13.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.text_primary))
                                .child("AI 제공자 및 계정"),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(rgb(palette.text_tertiary))
                                .child(if state.host_kind == HostDeploymentKind::CloudVm {
                                    "클라우드 호스트에서는 API 키 계정을 우선 권장합니다."
                                } else {
                                    "계정마다 격리된 프로필 폴더와 별도 한도를 사용합니다."
                                }),
                        ),
                )
                .child({
                    let cb = on_action.clone();
                    div()
                        .flex_shrink_0()
                        .max_w_full()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.0))
                        .when(state.busy, |row| {
                            row.child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(rgb(palette.text_tertiary))
                                    .child("동기화 중…"),
                            )
                        })
                        .child(
                            div()
                                .id("settings-add-account-btn")
                                .px(px(12.0))
                                .py(px(6.0))
                                .rounded(px(radius::MD))
                                .bg(action_bg)
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(action_fg)
                                .cursor_pointer()
                                .on_click(move |_, _, _| {
                                    cb(ProviderSettingsAction::OpenAddAccount)
                                })
                                .child("+ 계정 추가"),
                        )
                }),
        );

    if let Some(err) = &state.error_message {
        accounts_card = accounts_card.child(
            div()
                .px(px(10.0))
                .py(px(7.0))
                .rounded(px(radius::MD))
                .bg(danger_bg)
                .border_1()
                .border_color(danger_border)
                .text_size(px(11.0))
                .text_color(danger_fg)
                .child(err.clone()),
        );
    }

    if !state.accounts.is_empty() && (on_search.is_some() || is_filtering) {
        let count_text = if is_filtering {
            format!("{}/{}개", filtered_accounts.len(), state.accounts.len())
        } else {
            format!("{}개", state.accounts.len())
        };
        let search_click = on_search.clone();
        let mut search_bar = div()
            .id("provider-accounts-search-bar")
            .w_full()
            .min_w_0()
            .px(px(10.0))
            .py(px(7.0))
            .rounded(px(radius::MD))
            .bg(rgb(palette.s2))
            .border_1()
            .border_color(if is_filtering {
                palette.tint_border(palette.running)
            } else {
                rgba(palette.line2)
            })
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .when_some(search_click, |el, cb| {
                el.cursor_text().on_click(move |_, _, _| {
                    cb(ProviderAccountSearchAction::FocusSearch);
                })
            })
            .child(
                div()
                    .min_w(px(160.0))
                    .flex_1()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(icon_svg(
                        IconName::Search,
                        13.0,
                        Hsla::from(rgb(palette.text_tertiary)),
                    ))
                    .child(
                        div()
                            .min_w(px(100.0))
                            .flex_1()
                            .truncate()
                            .text_size(px(11.5))
                            .text_color(rgb(if is_filtering {
                                palette.text_primary
                            } else {
                                palette.text_tertiary
                            }))
                            .child(if is_filtering {
                                search_query.to_string()
                            } else {
                                "계정 이름, 제공자, 이메일 또는 상태 검색…".to_string()
                            }),
                    ),
            );

        let mut search_meta = div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .px(px(6.0))
                    .py(px(2.0))
                    .rounded(px(radius::PILL))
                    .bg(rgb(palette.s3))
                    .text_size(px(10.0))
                    .text_color(rgb(palette.text_secondary))
                    .child(count_text),
            );

        if is_filtering && let Some(clear_cb) = on_search.clone() {
            search_meta = search_meta.child(small_btn(
                palette,
                "provider-accounts-search-clear",
                "초기화",
                move || clear_cb(ProviderAccountSearchAction::ClearQuery),
            ));
        }

        search_bar = search_bar.child(search_meta);
        accounts_card = accounts_card.child(search_bar);
    }

    if state.accounts.is_empty() {
        accounts_card = accounts_card.child(
            div()
                .text_size(px(11.5))
                .text_color(rgb(palette.text_tertiary))
                .child("등록된 AI 제공자 계정이 없습니다."),
        );
    } else if filtered_accounts.is_empty() {
        let mut empty_row = div()
            .w_full()
            .min_w_0()
            .p(px(12.0))
            .rounded(px(radius::LG))
            .bg(rgb(palette.s2))
            .border_1()
            .border_color(rgba(palette.line))
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                div()
                    .min_w(px(160.0))
                    .flex_1()
                    .text_size(px(11.5))
                    .text_color(rgb(palette.text_tertiary))
                    .child("검색 조건에 맞는 계정이 없습니다."),
            );
        if let Some(clear_cb) = on_search.clone() {
            empty_row = empty_row.child(small_btn(
                palette,
                "provider-accounts-search-empty-clear",
                "검색 초기화",
                move || clear_cb(ProviderAccountSearchAction::ClearQuery),
            ));
        }
        accounts_card = accounts_card.child(empty_row);
    } else {
        for (visible_pos, (idx, item)) in filtered_accounts.into_iter().enumerate() {
            let acct = &item.account;
            let status = &item.status;
            let is_active_account = active_ids.contains(acct.id.as_str());
            let (badge_label, badge_tone) = auth_state_badge(status.auth_state);
            let quota_copy = if status.auth_state == AccountAuthState::NotConnected {
                "연결되지 않음".to_string()
            } else {
                status
                    .quota_snapshot
                    .worst_remaining_percent
                    .map(|p| format!("잔여 {}%", p.round() as i64))
                    .unwrap_or_else(|| "한도 미수집".to_string())
            };
            let mut row = div()
                .when(visible_pos == 0, |el| {
                    el.when_some(probe.clone(), |el, probe| {
                        el.on_children_prepainted(move |children, _, _| {
                            if let Ok(mut map) = probe.lock() {
                                if let Some(b) = children.first().copied() {
                                    map.insert("acct-row-0-info", b);
                                }
                                if let Some(b) = children.get(1).copied() {
                                    map.insert("acct-row-0-actions", b);
                                }
                            }
                        })
                    })
                })
                .id(("provider-acct-row", idx))
                .w_full()
                .min_w_0()
                .p(px(10.0))
                .rounded(px(radius::LG))
                .bg(rgb(palette.s2))
                .border_1()
                .border_color(if is_active_account {
                    palette.tint_border(palette.running)
                } else {
                    rgba(palette.line)
                })
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .child(
                    div()
                        .min_w(px(180.0))
                        .max_w_full()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(
                            div()
                                .w_full()
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .flex_wrap()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .min_w(px(120.0))
                                        .max_w_full()
                                        .truncate()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.text_primary))
                                        .child(acct.label.clone()),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .whitespace_nowrap()
                                        .px(px(6.0))
                                        .py(px(1.5))
                                        .rounded(px(radius::SM))
                                        .bg(rgb(palette.s3))
                                        .text_size(px(10.0))
                                        .text_color(rgb(palette.text_secondary))
                                        .child(format!(
                                            "{} · {}",
                                            display_provider_name(&acct.provider_kind),
                                            auth_mode_text(acct.auth_mode)
                                        )),
                                )
                                .child(status_pill(palette, "●", badge_label, badge_tone))
                                .when(is_active_account, |badges| {
                                    badges.child(status_pill(
                                        palette,
                                        "★",
                                        "사용 중",
                                        StatusTone::Running,
                                    ))
                                }),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .truncate()
                                .text_size(px(10.5))
                                .text_color(rgb(palette.text_tertiary))
                                .child(match &status.account_email {
                                    Some(email) => format!("{email} · {quota_copy}"),
                                    None => quota_copy,
                                }),
                        ),
                );

            let mut actions_row = div()
                .flex_shrink_0()
                .max_w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.0));
            if !is_filtering
                && let Some(reordered) = state.reorder_accounts_ids(idx, -1)
            {
                let cb = on_action.clone();
                actions_row = actions_row.child(small_btn(
                    palette,
                    ("acct-up", idx),
                    "↑",
                    move || cb(ProviderSettingsAction::ReorderAccounts(reordered.clone())),
                ));
            }
            if !is_filtering
                && let Some(reordered) = state.reorder_accounts_ids(idx, 1)
            {
                let cb = on_action.clone();
                actions_row = actions_row.child(small_btn(
                    palette,
                    ("acct-down", idx),
                    "↓",
                    move || cb(ProviderSettingsAction::ReorderAccounts(reordered.clone())),
                ));
            }
            if acct.auth_mode == ProviderAccountAuthMode::SubscriptionCli {
                let cb = on_action.clone();
                let id = acct.id.clone();
                actions_row = actions_row.child(small_btn(
                    palette,
                    ("acct-login", idx),
                    "로그인",
                    move || cb(ProviderSettingsAction::ShowLoginCommand(id.clone())),
                ));
            }
            {
                let cb = on_action.clone();
                let id = acct.id.clone();
                let probe_txt = if state.probing_account_id.as_deref() == Some(acct.id.as_str()) {
                    "확인 중"
                } else {
                    "점검"
                };
                actions_row = actions_row.child(small_btn(
                    palette,
                    ("acct-probe", idx),
                    probe_txt,
                    move || cb(ProviderSettingsAction::ProbeAccount(id.clone())),
                ));
            }
            {
                let cb = on_action.clone();
                let id = acct.id.clone();
                let next_enabled = !acct.enabled;
                let toggle_label = if acct.enabled { "활성" } else { "비활성" };
                actions_row = actions_row.child(small_btn(
                    palette,
                    ("acct-toggle", idx),
                    toggle_label,
                    move || {
                        cb(ProviderSettingsAction::ToggleAccountEnabled {
                            id: id.clone(),
                            enabled: next_enabled,
                        })
                    },
                ));
            }
            if !acct.id.starts_with("default:") {
                let cb = on_action.clone();
                let id = acct.id.clone();
                actions_row = actions_row.child(small_btn(
                    palette,
                    ("acct-del", idx),
                    "삭제",
                    move || cb(ProviderSettingsAction::DeleteAccount(id.clone())),
                ));
            }

            row = row.child(actions_row);
            accounts_card = accounts_card.child(row);
        }
    }

    if let Some(cmd) = &state.login_command {
        let cb = on_action.clone();
        accounts_card = accounts_card.child(
            div()
                .p(px(10.0))
                .rounded(px(radius::MD))
                .bg(rgb(palette.sunk))
                .border_1()
                .border_color(rgba(palette.line2))
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.text_primary))
                                .child("격리 프로필 로그인 명령"),
                        )
                        .child(small_btn(palette, "acct-login-close", "닫기", move || {
                            cb(ProviderSettingsAction::DismissLoginCommand)
                        })),
                )
                .child(
                    div()
                        .font_family(crate::theme::MONO_FONT_FAMILY)
                        .text_size(px(11.0))
                        .text_color(rgb(palette.fg))
                        .child(cmd.command.clone()),
                ),
        );
    }

    let mut failover_card = div()
        .relative()
        .w_full()
        .max_w(px(760.0))
        .flex_shrink_0()
        .p(px(16.0))
        .rounded(px(radius::XL))
        .bg(rgb(palette.s1))
        .border_1()
        .border_color(rgba(palette.line))
        .shadow(palette.lift_1())
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .child(
                    div()
                        .min_w(px(160.0))
                        .max_w_full()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .gap(px(3.0))
                        .child(
                            div()
                                .text_size(px(13.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.text_primary))
                                .child("사용량 한도 자동 전환"),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(rgb(palette.text_tertiary))
                                .child(if state.is_b_off {
                                    "안전 차단 모드에서 자동 전환이 비활성화되었습니다."
                                } else {
                                    "한도에 도달하면 인증된 다음 계정으로 자동 전환합니다."
                                }),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .max_w_full()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.0))
                        .child({
                            let cb = on_action.clone();
                            let next = !state.auto_switch_on_limit;
                            toggle_chip(
                                palette,
                                "failover-master-toggle",
                                "자동 전환",
                                state.auto_switch_on_limit,
                                move || {
                                    cb(ProviderSettingsAction::PatchFailoverSettings(json!({
                                        "providers": { "autoSwitchOnLimit": next }
                                    })))
                                },
                            )
                        })
                        .child({
                            let cb = on_action.clone();
                            let next = !state.return_on_reset;
                            toggle_chip(
                                palette,
                                "failover-return-toggle",
                                "초기화 시 복귀",
                                state.return_on_reset,
                                move || {
                                    cb(ProviderSettingsAction::PatchFailoverSettings(json!({
                                        "providers": { "returnOnReset": next }
                                    })))
                                },
                            )
                        }),
                ),
        )
        .child(
            div()
                .w_full()
                .flex_shrink_0()
                .flex()
                .items_center()
                .flex_wrap()
                .gap(px(6.0))
                .child({
                    let cb = on_action.clone();
                    let next = !state.scopes.roles;
                    toggle_chip(palette, "scope-roles", "역할 세션", state.scopes.roles, move || {
                        cb(ProviderSettingsAction::PatchFailoverSettings(json!({
                            "providers": { "autoFailoverScopes": { "roles": next } }
                        })))
                    })
                })
                .child({
                    let cb = on_action.clone();
                    let next = !state.scopes.bots;
                    toggle_chip(palette, "scope-bots", "봇", state.scopes.bots, move || {
                        cb(ProviderSettingsAction::PatchFailoverSettings(json!({
                            "providers": { "autoFailoverScopes": { "bots": next } }
                        })))
                    })
                })
                .child({
                    let cb = on_action.clone();
                    let next = !state.scopes.sessions;
                    toggle_chip(
                        palette,
                        "scope-sessions",
                        "일반 작업",
                        state.scopes.sessions,
                        move || {
                            cb(ProviderSettingsAction::PatchFailoverSettings(json!({
                                "providers": { "autoFailoverScopes": { "sessions": next } }
                            })))
                        },
                    )
                })
                .child({
                    let cb = on_action.clone();
                    let next = !state.scopes.af_pre_start;
                    toggle_chip(
                        palette,
                        "scope-prestart",
                        "시작 전 대체",
                        state.scopes.af_pre_start,
                        move || {
                            cb(ProviderSettingsAction::PatchFailoverSettings(json!({
                                "providers": { "autoFailoverScopes": { "afPreStart": next } }
                            })))
                        },
                    )
                }),
        );

    if state.failover_chain.is_empty() {
        failover_card = failover_card.child(
            div()
                .text_size(px(11.5))
                .text_color(rgb(palette.text_tertiary))
                .child("전환 체인이 비어 있어 계정 우선순위를 그대로 따릅니다."),
        );
    } else {
        for (idx, entry) in state.failover_chain.iter().enumerate() {
            let label = entry
                .account_id
                .as_deref()
                .and_then(|aid| {
                    state
                        .accounts
                        .iter()
                        .find(|a| a.account.id == aid)
                        .map(|a| format!("{} ({})", a.account.label, entry.model))
                })
                .unwrap_or_else(|| format!("{} · {}", entry.provider, entry.model));

            let mut row = div()
                .id(("failover-chain-row", idx))
                .w_full()
                .min_w_0()
                .px(px(10.0))
                .py(px(7.0))
                .rounded(px(radius::MD))
                .bg(rgb(palette.s2))
                .border_1()
                .border_color(rgba(palette.line))
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(140.0))
                        .max_w_full()
                        .truncate()
                        .text_size(px(11.5))
                        .text_color(rgb(palette.text_primary))
                        .child(format!("#{}  {}", idx + 1, label)),
                );

            let mut btns = div().flex_shrink_0().flex().items_center().gap(px(4.0));
            if let Some(next_chain) = state.reorder_chain(idx, -1) {
                let cb = on_action.clone();
                btns = btns.child(small_btn(palette, ("chain-up", idx), "↑", move || {
                    cb(ProviderSettingsAction::PatchFailoverSettings(json!({
                        "providers": { "failoverChain": next_chain }
                    })))
                }));
            }
            if let Some(next_chain) = state.reorder_chain(idx, 1) {
                let cb = on_action.clone();
                btns = btns.child(small_btn(palette, ("chain-down", idx), "↓", move || {
                    cb(ProviderSettingsAction::PatchFailoverSettings(json!({
                        "providers": { "failoverChain": next_chain }
                    })))
                }));
            }
            {
                let next_chain = state.remove_chain(idx);
                let cb = on_action.clone();
                btns = btns.child(small_btn(palette, ("chain-del", idx), "제거", move || {
                    cb(ProviderSettingsAction::PatchFailoverSettings(json!({
                        "providers": { "failoverChain": next_chain }
                    })))
                }));
            }
            row = row.child(btns);
            failover_card = failover_card.child(row);
        }
    }

    let eligible = state.eligible_chain_candidates();
    if !eligible.is_empty() && state.failover_chain.len() < 8 {
        let mut add_row = div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(6.0))
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(rgb(palette.text_tertiary))
                    .child("체인에 추가:"),
            );
        for (idx, candidate) in eligible.into_iter().enumerate() {
            if let Some(next_chain) = state.append_chain_candidate(&candidate.account.id) {
                let cb = on_action.clone();
                add_row = add_row.child(small_btn(
                    palette,
                    ("chain-add-cand", idx),
                    &format!("+ {}", candidate.account.label),
                    move || {
                        cb(ProviderSettingsAction::PatchFailoverSettings(json!({
                            "providers": { "failoverChain": next_chain }
                        })))
                    },
                ));
            }
        }
        failover_card = failover_card.child(add_row);
    }

    let mut providers_card = div()
        .relative()
        .w_full()
        .max_w(px(760.0))
        .flex_shrink_0()
        .p(px(16.0))
        .rounded(px(radius::XL))
        .bg(rgb(palette.s1))
        .border_1()
        .border_color(rgba(palette.line))
        .shadow(palette.lift_1())
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(3.0))
                .child(
                    div()
                        .text_size(px(13.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.text_primary))
                        .child("설치된 AI 제공자"),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(rgb(palette.text_tertiary))
                        .child("새 작업과 자동 선택에 사용할 AI 제공자를 켜거나 끕니다. 이미 실행 중인 대화는 계속 유지됩니다."),
                ),
        );

    for (idx, item) in state.provider_toggle_rows().into_iter().enumerate() {
        let mut row = div()
            .id(("provider-toggle-row", idx))
            .w_full()
            .min_w_0()
            .p(px(10.0))
            .rounded(px(radius::LG))
            .bg(rgb(palette.s2))
            .border_1()
            .border_color(rgba(palette.line))
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .child(
                div()
                    .min_w(px(160.0))
                    .max_w_full()
                    .flex_1()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(if item.is_disabled {
                                palette.text_disabled
                            } else {
                                palette.text_primary
                            }))
                            .child(item.display_name.clone()),
                    )
                    .child(
                        div()
                            .px(px(6.0))
                            .py(px(1.5))
                            .rounded(px(radius::SM))
                            .bg(rgb(palette.s3))
                            .text_size(px(10.0))
                            .text_color(rgb(palette.text_secondary))
                            .child(if item.model_count > 0 {
                                format!("{} · 모델 {}개", item.id, item.model_count)
                            } else {
                                item.id.clone()
                            }),
                    )
                    .child(if item.is_disabled {
                        status_pill(palette, "○", "꺼짐", StatusTone::Idle)
                    } else {
                        status_pill(palette, "●", "사용 가능", StatusTone::Done)
                    }),
            );
        if item.can_toggle {
            let cb = on_action.clone();
            let pid = item.id.clone();
            let next_enabled = item.is_disabled;
            let toggle_label = if item.is_disabled { "OFF" } else { "ON" };
            row = row.child(toggle_chip(
                palette,
                ("provider-toggle-btn", idx),
                toggle_label,
                !item.is_disabled,
                move || {
                    cb(ProviderSettingsAction::ToggleProviderEnabled {
                        id: pid.clone(),
                        enabled: next_enabled,
                    });
                },
            ));
        }
        providers_card = providers_card.child(row);
    }

    div()
        .w_full()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap(px(14.0))
        .child(providers_card)
        .child(accounts_card)
        .child(failover_card)
}

fn small_btn(
    palette: &'static ThemePalette,
    id: impl Into<gpui::ElementId>,
    label: &str,
    on_click: impl Fn() + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex_shrink_0()
        .whitespace_nowrap()
        .px(px(8.0))
        .py(px(4.0))
        .rounded(px(radius::SM))
        .bg(rgb(palette.s3))
        .hover(|s| s.bg(rgb(palette.s1)))
        .border_1()
        .border_color(rgba(palette.line2))
        .text_size(px(10.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(palette.text_primary))
        .cursor_pointer()
        .on_click(move |_, _, _| on_click())
        .child(label.to_string())
}

fn toggle_chip(
    palette: &'static ThemePalette,
    id: impl Into<gpui::ElementId>,
    label: &str,
    active: bool,
    on_click: impl Fn() + 'static,
) -> Stateful<Div> {
    let (bg, border, text) = if active {
        (
            palette.tint_bg(palette.done),
            palette.tint_border(palette.done),
            rgb(palette.done),
        )
    } else {
        (
            rgb(palette.s2),
            rgba(palette.line2),
            rgb(palette.text_tertiary),
        )
    };
    div()
        .id(id)
        .flex_shrink_0()
        .whitespace_nowrap()
        .px(px(9.0))
        .py(px(4.0))
        .rounded(px(radius::PILL))
        .bg(bg)
        .border_1()
        .border_color(border)
        .text_size(px(10.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(text)
        .cursor_pointer()
        .on_click(move |_, _, _| on_click())
        .child(format!(
            "{} {}",
            if active { "●" } else { "○" },
            label
        ))
}

#[cfg(test)]
mod tests {
    use desk_protocol::{
        AccountQuotaSnapshot, HostCompatibility, ProfileIsolation, ProviderAccount,
        ProviderAccountStatus,
    };

    use super::*;

    fn mk_acct(
        id: &str,
        kind: &str,
        label: &str,
        auth_state: AccountAuthState,
        enabled: bool,
    ) -> ProviderAccountWithStatus {
        ProviderAccountWithStatus {
            account: ProviderAccount {
                id: id.to_string(),
                provider_kind: kind.to_string(),
                label: label.to_string(),
                auth_mode: ProviderAccountAuthMode::SubscriptionCli,
                profile_isolation: ProfileIsolation::IsolatedDir,
                profile_dir: Some(format!("/tmp/synthetic/{id}")),
                vault_secret_ref: None,
                endpoint_url: None,
                enabled,
                priority: 0,
                default_model: Some(format!("{kind}-default")),
                default_effort: None,
                created_at: "2026-11-27T00:00:00Z".to_string(),
                updated_at: "2026-11-27T00:00:00Z".to_string(),
                archived_at: None,
            },
            status: ProviderAccountStatus {
                account_id: id.to_string(),
                auth_state,
                account_email: None,
                login_expires_at: None,
                quota_snapshot: AccountQuotaSnapshot {
                    windows: Vec::new(),
                    worst_remaining_percent: Some(50.0),
                    status: "ok".to_string(),
                    resets_at: None,
                },
                cooldown_until: None,
                last_checked_at: None,
                host_compatibility: HostCompatibility::LocalOnly,
                error_message: None,
            },
        }
    }

    #[test]
    fn separates_per_account_status_bar_meters_and_filters_chain_candidates() {
        let mut state = ProviderAccountsViewState {
            accounts: vec![
                mk_acct("a1", "claude", "Claude 개인", AccountAuthState::Ready, true),
                mk_acct(
                    "a2",
                    "claude",
                    "Claude 회사",
                    AccountAuthState::NeedsLogin,
                    true,
                ),
                mk_acct("a3", "codex", "Codex #1", AccountAuthState::Ready, true),
                mk_acct("a4", "agy", "AGY off", AccountAuthState::Ready, false),
            ],
            windows: vec![
                RateLimitWindow {
                    provider: "claude".to_string(),
                    account_id: Some("a1".to_string()),
                    account_label: Some("Claude 개인".to_string()),
                    window_id: "5h".to_string(),
                    status: "limited".to_string(),
                    used_percent: Some(100.0),
                    resets_at: None,
                    observed_at: "2026-11-27T00:00:00Z".to_string(),
                    label: "5h".to_string(),
                    stale: false,
                },
                RateLimitWindow {
                    provider: "claude".to_string(),
                    account_id: Some("a2".to_string()),
                    account_label: Some("Claude 회사".to_string()),
                    window_id: "5h".to_string(),
                    status: "ok".to_string(),
                    used_percent: Some(15.0),
                    resets_at: None,
                    observed_at: "2026-11-27T00:00:00Z".to_string(),
                    label: "5h".to_string(),
                    stale: false,
                },
            ],
            ..Default::default()
        };

        let meters = state.status_bar_meters();
        assert_eq!(meters.len(), 3);
        assert_eq!(meters[0].account_key, "a1");
        assert_eq!(meters[0].provider_kind, "claude");
        assert_eq!(meters[0].label, "Claude · Claude 개인");
        assert_eq!(meters[0].remaining_percent, Some(0));
        assert_eq!(meters[0].status_label_ko, None);
        assert!(meters[0].is_limited);
        assert_eq!(meters[1].account_key, "a2");
        assert_eq!(meters[1].provider_kind, "claude");
        assert_eq!(meters[1].label, "Claude · Claude 회사");
        assert_eq!(meters[1].remaining_percent, Some(85));
        assert_eq!(meters[1].status_label_ko, None);
        assert_eq!(meters[2].account_key, "a3");
        assert_eq!(meters[2].provider_kind, "codex");
        assert_eq!(meters[2].label, "Codex");
        assert_eq!(meters[2].remaining_percent, None);
        assert_eq!(meters[2].status_label_ko.as_deref(), Some("—"));
        assert!(!meters[2].is_warning);
        assert!(!meters[2].is_limited);

        let eligible: Vec<&str> = state
            .eligible_chain_candidates()
            .into_iter()
            .map(|c| c.account.id.as_str())
            .collect();
        assert_eq!(eligible, vec!["a1", "a3"]);

        let next = state.append_chain_candidate("a1").unwrap();
        state.failover_chain = next;
        let next2 = state.append_chain_candidate("a3").unwrap();
        state.failover_chain = next2;
        let swapped = state.reorder_chain(0, 1).unwrap();
        assert_eq!(swapped[0].account_id.as_deref(), Some("a3"));
        assert_eq!(swapped[1].account_id.as_deref(), Some("a1"));
    }

    #[test]
    fn status_bar_meters_emit_auth_statuses_and_orphan_windows() {
        let state = ProviderAccountsViewState {
            accounts: vec![
                mk_acct(
                    "default:claude",
                    "claude",
                    "Claude (기본)",
                    AccountAuthState::NeedsLogin,
                    true,
                ),
                mk_acct(
                    "a-key",
                    "codex",
                    "Codex API",
                    AccountAuthState::MissingKey,
                    true,
                ),
                mk_acct("a-err", "agy", "AGY", AccountAuthState::Error, true),
                mk_acct(
                    "a-off",
                    "cursor",
                    "Cursor off",
                    AccountAuthState::Ready,
                    false,
                ),
            ],
            windows: vec![
                RateLimitWindow {
                    provider: "cursor".to_string(),
                    account_id: Some("a-off".to_string()),
                    account_label: Some("Cursor off".to_string()),
                    window_id: "5h".to_string(),
                    status: "ok".to_string(),
                    used_percent: Some(10.0),
                    resets_at: None,
                    observed_at: "2026-11-27T00:00:00Z".to_string(),
                    label: "5h".to_string(),
                    stale: false,
                },
                RateLimitWindow {
                    provider: "grok".to_string(),
                    account_id: Some("orphan-grok".to_string()),
                    account_label: Some("Grok (기본)".to_string()),
                    window_id: "5h".to_string(),
                    status: "warning".to_string(),
                    used_percent: Some(82.0),
                    resets_at: None,
                    observed_at: "2026-11-27T00:00:00Z".to_string(),
                    label: "5h".to_string(),
                    stale: false,
                },
            ],
            ..Default::default()
        };

        let meters = state.status_bar_meters();
        assert_eq!(meters.len(), 3);
        assert_eq!(meters[0].label, "Codex");
        assert_eq!(meters[0].status_label_ko.as_deref(), Some("키 없음"));
        assert!(meters[0].is_warning);
        assert_eq!(meters[1].label, "Antigravity");
        assert_eq!(meters[1].status_label_ko.as_deref(), Some("오류"));
        assert!(meters[1].is_warning);
        assert_eq!(meters[2].label, "Grok");
        assert_eq!(meters[2].remaining_percent, Some(18));
        assert!(meters[2].is_warning);
    }

    #[test]
    fn status_bar_meters_and_chain_exclude_unconnected_default_accounts() {
        let mut custom_api_err = mk_acct(
            "acct-api-err",
            "claude",
            "Claude API Error",
            AccountAuthState::Error,
            true,
        );
        custom_api_err.account.auth_mode = ProviderAccountAuthMode::ApiKey;
        custom_api_err.account.vault_secret_ref =
            Some("vault:provider-account.acct-api-err.apiKey".to_string());

        let state = ProviderAccountsViewState {
            accounts: vec![
                mk_acct(
                    "default:claude",
                    "claude",
                    "Claude (기본)",
                    AccountAuthState::Ready,
                    true,
                ),
                mk_acct(
                    "default:codex",
                    "codex",
                    "Codex (기본)",
                    AccountAuthState::Ready,
                    true,
                ),
                mk_acct(
                    "default:agy",
                    "agy",
                    "Antigravity (기본)",
                    AccountAuthState::NotConnected,
                    true,
                ),
                mk_acct(
                    "default:opencode",
                    "opencode",
                    "OpenCode (기본)",
                    AccountAuthState::NotConnected,
                    true,
                ),
                mk_acct(
                    "default:cursor",
                    "cursor",
                    "Cursor (기본)",
                    AccountAuthState::Error,
                    true,
                ),
                mk_acct(
                    "default:grok",
                    "grok",
                    "Grok (기본)",
                    AccountAuthState::Unknown,
                    true,
                ),
                mk_acct(
                    "acct-custom-nc",
                    "opencode",
                    "OpenCode Custom",
                    AccountAuthState::NotConnected,
                    true,
                ),
                custom_api_err,
            ],
            windows: vec![RateLimitWindow {
                provider: "claude".to_string(),
                account_id: Some("default:claude".to_string()),
                account_label: Some("Claude (기본)".to_string()),
                window_id: "5h".to_string(),
                status: "ok".to_string(),
                used_percent: Some(72.0),
                resets_at: None,
                observed_at: "2026-11-28T00:00:00Z".to_string(),
                label: "5h".to_string(),
                stale: false,
            }],
            ..Default::default()
        };

        let meters = state.status_bar_meters();
        assert_eq!(meters.len(), 3);
        assert_eq!(meters[0].account_key, "default:claude");
        assert_eq!(meters[0].label, "Claude · Claude (기본)");
        assert_eq!(meters[0].remaining_percent, Some(28));
        assert_eq!(meters[1].account_key, "default:codex");
        assert_eq!(meters[1].label, "Codex");
        assert_eq!(meters[1].status_label_ko.as_deref(), Some("—"));
        assert_eq!(meters[2].account_key, "acct-api-err");

        let single_claude_state = ProviderAccountsViewState {
            accounts: vec![
                mk_acct(
                    "default:claude",
                    "claude",
                    "Claude (기본)",
                    AccountAuthState::Ready,
                    true,
                ),
                mk_acct(
                    "acct-claude-nc",
                    "claude",
                    "Claude Unused",
                    AccountAuthState::NotConnected,
                    true,
                ),
            ],
            ..Default::default()
        };
        let single_meters = single_claude_state.status_bar_meters();
        assert_eq!(single_meters.len(), 1);
        assert_eq!(single_meters[0].label, "Claude");

        let eligible: Vec<&str> = state
            .eligible_chain_candidates()
            .into_iter()
            .map(|c| c.account.id.as_str())
            .collect();
        assert_eq!(
            eligible,
            vec!["default:claude", "default:codex", "default:grok"]
        );

        assert_eq!(
            auth_state_badge(AccountAuthState::NotConnected),
            ("연결 안 함", StatusTone::Idle)
        );
        assert_eq!(
            status_bar_auth_copy(AccountAuthState::NotConnected),
            ("연결 안 함", false)
        );
    }

    #[test]
    fn provider_toggle_rows_and_chain_candidates_respect_disabled_settings() {
        let mut state = ProviderAccountsViewState {
            installed_providers: vec![
                ProviderInfo {
                    id: "claude".to_string(),
                    display_name: "Claude".to_string(),
                    capabilities: Value::Null,
                    models: vec![json!({ "id": "opus" })],
                },
                ProviderInfo {
                    id: "codex".to_string(),
                    display_name: "Codex".to_string(),
                    capabilities: Value::Null,
                    models: Vec::new(),
                },
            ],
            accounts: vec![
                mk_acct(
                    "a-claude",
                    "claude",
                    "Claude",
                    AccountAuthState::Ready,
                    true,
                ),
                mk_acct("a-codex", "codex", "Codex", AccountAuthState::Ready, true),
            ],
            ..Default::default()
        };

        state.sync_from_settings(&json!({
            "providers": {
                "disabled": ["claude", "gemini"]
            }
        }));

        assert!(state.is_provider_disabled("claude"));
        assert!(state.is_provider_disabled("claude-code"));
        assert!(!state.is_provider_disabled("codex"));
        assert!(state.is_provider_disabled("gemini"));

        let rows = state.provider_toggle_rows();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].id, "claude");
        assert!(rows[0].is_disabled);
        assert_eq!(rows[0].model_count, 1);
        assert_eq!(rows[1].id, "codex");
        assert!(!rows[1].is_disabled);
        assert_eq!(rows[2].id, "gemini");
        assert!(rows[2].is_disabled);

        let eligible: Vec<&str> = state
            .eligible_chain_candidates()
            .into_iter()
            .map(|c| c.account.id.as_str())
            .collect();
        assert_eq!(eligible, vec!["a-codex"]);
    }

    #[test]
    fn search_filtering_matches_label_provider_email_id_and_auth_status() {
        let mut a1 = mk_acct("acct-work", "claude", "Claude 업무", AccountAuthState::Ready, true);
        a1.status.account_email = Some("dev@acme.test".to_string());
        let mut a2 = mk_acct(
            "acct-agy",
            "agy",
            "AGY 보조",
            AccountAuthState::NeedsLogin,
            true,
        );
        a2.status.account_email = Some("alt@acme.test".to_string());
        let a3 = mk_acct("acct-codex", "codex", "Codex CLI", AccountAuthState::Error, false);

        let state = ProviderAccountsViewState {
            accounts: vec![a1, a2, a3],
            ..Default::default()
        };

        let mut search = ProviderAccountSearchState::default();
        assert!(!search.is_active());
        assert_eq!(search.filter_accounts(&state).len(), 3);

        search.set_query("업무");
        assert!(search.is_active());
        let by_label: Vec<&str> = search
            .filter_accounts(&state)
            .into_iter()
            .map(|(_, item)| item.account.id.as_str())
            .collect();
        assert_eq!(by_label, vec!["acct-work"]);

        let by_provider_display: Vec<&str> = state
            .filter_accounts("antigravity")
            .into_iter()
            .map(|(_, item)| item.account.id.as_str())
            .collect();
        assert_eq!(by_provider_display, vec!["acct-agy"]);

        let by_email: Vec<&str> = state
            .filter_accounts("dev@acme.test")
            .into_iter()
            .map(|(_, item)| item.account.id.as_str())
            .collect();
        assert_eq!(by_email, vec!["acct-work"]);

        let by_id: Vec<&str> = state
            .filter_accounts("acct-codex")
            .into_iter()
            .map(|(_, item)| item.account.id.as_str())
            .collect();
        assert_eq!(by_id, vec!["acct-codex"]);

        let by_auth_ko: Vec<&str> = state
            .filter_accounts("로그인 필요")
            .into_iter()
            .map(|(_, item)| item.account.id.as_str())
            .collect();
        assert_eq!(by_auth_ko, vec!["acct-agy"]);

        let by_multi_token: Vec<&str> = state
            .filter_accounts("claude-code ready")
            .into_iter()
            .map(|(_, item)| item.account.id.as_str())
            .collect();
        assert_eq!(by_multi_token, vec!["acct-work"]);

        assert!(state.filter_accounts("nonexistent-token").is_empty());

        search.clear();
        assert!(!search.is_active());
        assert_eq!(search.filter_accounts(&state).len(), 3);
    }

    #[test]
    fn active_account_detection_highlights_first_enabled_ready_per_provider() {
        let mut archived = mk_acct(
            "claude-archived",
            "claude",
            "Claude Archived",
            AccountAuthState::Ready,
            true,
        );
        archived.account.archived_at = Some("2026-11-28T00:00:00Z".to_string());

        let state = ProviderAccountsViewState {
            disabled_providers: vec!["gemini".to_string()],
            accounts: vec![
                archived,
                mk_acct(
                    "claude-disabled",
                    "claude",
                    "Claude Disabled",
                    AccountAuthState::Ready,
                    false,
                ),
                mk_acct(
                    "claude-login",
                    "claude",
                    "Claude Needs Login",
                    AccountAuthState::NeedsLogin,
                    true,
                ),
                mk_acct(
                    "claude-first-ready",
                    "claude-code",
                    "Claude First",
                    AccountAuthState::Ready,
                    true,
                ),
                mk_acct(
                    "claude-second-ready",
                    "claude",
                    "Claude Second",
                    AccountAuthState::Ready,
                    true,
                ),
                mk_acct(
                    "codex-expiring",
                    "codex",
                    "Codex Expiring",
                    AccountAuthState::Expiring,
                    true,
                ),
                mk_acct(
                    "codex-ready",
                    "codex",
                    "Codex Ready",
                    AccountAuthState::Ready,
                    true,
                ),
                mk_acct(
                    "agy-expiring-only",
                    "agy",
                    "AGY Expiring",
                    AccountAuthState::Expiring,
                    true,
                ),
                mk_acct(
                    "gemini-disabled-provider",
                    "gemini",
                    "Gemini Disabled",
                    AccountAuthState::Ready,
                    true,
                ),
            ],
            ..Default::default()
        };

        let active = state.active_account_ids_by_provider();
        assert_eq!(active.get("claude").map(String::as_str), Some("claude-first-ready"));
        assert_eq!(active.get("codex").map(String::as_str), Some("codex-ready"));
        assert_eq!(active.get("agy").map(String::as_str), Some("agy-expiring-only"));
        assert!(!active.contains_key("gemini"));

        assert!(state.is_active_account("claude-first-ready"));
        assert!(state.is_active_account("codex-ready"));
        assert!(state.is_active_account("agy-expiring-only"));
        assert!(!state.is_active_account("claude-second-ready"));
        assert!(!state.is_active_account("claude-login"));
        assert!(!state.is_active_account("codex-expiring"));
        assert!(!state.is_active_account("gemini-disabled-provider"));
    }

    #[test]
    fn local_reset_time_formatting_handles_offsets_rollovers_and_midnight() {
        assert_eq!(
            format_resets_at_short_with_offset("2026-12-01T04:00:00Z", 540).as_deref(),
            Some("12/1 13:00")
        );
        assert_eq!(
            format_resets_at_short_with_offset("2026-12-03T06:52:00.123Z", 540).as_deref(),
            Some("12/3 15:52")
        );
        assert_eq!(
            format_resets_at_short_with_offset("2026-11-30T04:30:00Z", 540).as_deref(),
            Some("11/30 13:30")
        );
        assert_eq!(
            format_resets_at_short_with_offset("2026-12-02T15:00:00Z", 540).as_deref(),
            Some("12/3")
        );
        assert_eq!(
            format_resets_at_short_with_offset("2026-12-03", 540).as_deref(),
            Some("12/3")
        );
        assert_eq!(
            format_resets_at_short_with_offset("2026-11-30T23:30:00Z", 540).as_deref(),
            Some("12/1 08:30")
        );
        assert_eq!(
            format_resets_at_short_with_offset("2026-12-01T01:30:00Z", -300).as_deref(),
            Some("11/30 20:30")
        );
        assert_eq!(
            format_resets_at_short_with_offset("2026-12-31T20:00:00Z", 540).as_deref(),
            Some("1/1 05:00")
        );
        assert_eq!(format_resets_at_short_with_offset("", 540), None);
        assert_eq!(format_resets_at_short_with_offset("not-a-timestamp", 540), None);
        assert_eq!(
            format_resets_at_short_with_offset("2026-02-30T10:00:00Z", 540),
            None
        );
    }

    #[test]
    fn multi_window_status_bar_meters_sort_windows_format_resets_and_skip_expired() {
        let state = ProviderAccountsViewState {
            accounts: vec![
                mk_acct("c1", "claude", "Claude", AccountAuthState::Ready, true),
                mk_acct("x1", "codex", "Codex", AccountAuthState::Ready, true),
                mk_acct("g1", "gemini", "Gemini", AccountAuthState::Ready, true),
            ],
            windows: vec![
                RateLimitWindow {
                    provider: "claude".to_string(),
                    account_id: Some("c1".to_string()),
                    account_label: Some("Claude".to_string()),
                    window_id: "seven_day".to_string(),
                    status: "limited".to_string(),
                    used_percent: Some(100.0),
                    resets_at: Some("2026-12-01T04:00:00Z".to_string()),
                    observed_at: "2026-11-30T00:00:00Z".to_string(),
                    label: "weekly".to_string(),
                    stale: false,
                },
                RateLimitWindow {
                    provider: "claude".to_string(),
                    account_id: Some("c1".to_string()),
                    account_label: Some("Claude".to_string()),
                    window_id: "5h".to_string(),
                    status: "expired".to_string(),
                    used_percent: Some(90.0),
                    resets_at: Some("2026-11-30T01:00:00Z".to_string()),
                    observed_at: "2026-11-29T20:00:00Z".to_string(),
                    label: "5h".to_string(),
                    stale: false,
                },
                RateLimitWindow {
                    provider: "codex".to_string(),
                    account_id: Some("x1".to_string()),
                    account_label: Some("Codex".to_string()),
                    window_id: "weekly".to_string(),
                    status: "ok".to_string(),
                    used_percent: Some(55.0),
                    resets_at: Some("2026-12-03T06:52:00Z".to_string()),
                    observed_at: "2026-11-30T00:00:00Z".to_string(),
                    label: "weekly".to_string(),
                    stale: false,
                },
                RateLimitWindow {
                    provider: "gemini".to_string(),
                    account_id: Some("g1".to_string()),
                    account_label: Some("Gemini".to_string()),
                    window_id: "weekly".to_string(),
                    status: "warning".to_string(),
                    used_percent: Some(79.0),
                    resets_at: Some("2026-12-02T15:00:00Z".to_string()),
                    observed_at: "2026-11-30T00:00:00Z".to_string(),
                    label: "weekly".to_string(),
                    stale: false,
                },
                RateLimitWindow {
                    provider: "gemini".to_string(),
                    account_id: Some("g1".to_string()),
                    account_label: Some("Gemini".to_string()),
                    window_id: "five_hour".to_string(),
                    status: "ok".to_string(),
                    used_percent: Some(26.0),
                    resets_at: Some("2026-11-30T04:30:00Z".to_string()),
                    observed_at: "2026-11-30T00:00:00Z".to_string(),
                    label: "5h".to_string(),
                    stale: false,
                },
                RateLimitWindow {
                    provider: "grok".to_string(),
                    account_id: Some("orphan-expired".to_string()),
                    account_label: Some("Grok".to_string()),
                    window_id: "5h".to_string(),
                    status: "expired".to_string(),
                    used_percent: Some(100.0),
                    resets_at: None,
                    observed_at: "2026-11-29T00:00:00Z".to_string(),
                    label: "5h".to_string(),
                    stale: false,
                },
            ],
            ..Default::default()
        };

        let meters = state.status_bar_meters_with_tz_offset(540);
        assert_eq!(meters.len(), 3);

        assert_eq!(meters[0].label, "Claude");
        assert_eq!(meters[0].windows.len(), 1);
        let claude_p = meters[0].primary_window.as_ref().expect("claude primary");
        assert_eq!(claude_p.window_id, "seven_day");
        assert_eq!(claude_p.window_label_ko, "주간 남음");
        assert_eq!(claude_p.remaining_percent, 0);
        assert_eq!(claude_p.severity_label_ko.as_deref(), Some("없음"));
        assert_eq!(claude_p.resets_at_short.as_deref(), Some("12/1 13:00"));
        assert!(claude_p.is_limited);
        assert!(!claude_p.is_warning);

        assert_eq!(meters[1].label, "Codex");
        let codex_p = meters[1].primary_window.as_ref().expect("codex primary");
        assert_eq!(codex_p.window_label_ko, "주간 남음");
        assert_eq!(codex_p.remaining_percent, 45);
        assert_eq!(codex_p.severity_label_ko, None);
        assert_eq!(codex_p.resets_at_short.as_deref(), Some("12/3 15:52"));

        assert_eq!(meters[2].label, "Gemini");
        assert_eq!(meters[2].windows.len(), 2);
        assert_eq!(meters[2].windows[0].window_label_ko, "5시간 남음");
        assert_eq!(meters[2].windows[0].remaining_percent, 74);
        assert_eq!(
            meters[2].windows[0].resets_at_short.as_deref(),
            Some("11/30 13:30")
        );
        assert_eq!(meters[2].windows[0].severity_label_ko, None);

        assert_eq!(meters[2].windows[1].window_label_ko, "주간 남음");
        assert_eq!(meters[2].windows[1].remaining_percent, 21);
        assert_eq!(meters[2].windows[1].severity_label_ko.as_deref(), Some("적음"));
        assert_eq!(meters[2].windows[1].resets_at_short.as_deref(), Some("12/3"));
        assert!(meters[2].windows[1].is_warning);

        let gemini_p = meters[2].primary_window.as_ref().expect("gemini primary");
        assert_eq!(gemini_p.remaining_percent, 21);
        assert_eq!(meters[2].remaining_percent, Some(21));
        assert!(meters[2].is_warning);

        for mode in [crate::theme::ThemeMode::Dark, crate::theme::ThemeMode::Light] {
            let palette = ThemePalette::for_mode(mode);
            let _ = render_provider_accounts_settings_observed_with_search(
                &state,
                "gemini",
                palette,
                |_| {},
                |_| {},
                None,
            );
            let _ = render_provider_accounts_settings_observed_with_search(
                &state,
                "no-such-account",
                palette,
                |_| {},
                |_| {},
                None,
            );
        }
    }
}
