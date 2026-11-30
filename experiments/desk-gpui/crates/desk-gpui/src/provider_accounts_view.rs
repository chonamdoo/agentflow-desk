use std::collections::{HashMap, HashSet};

use desk_protocol::{
    AccountAuthState, AccountLoginCommandResponse, AutoFailoverScopes, FailoverModelRef,
    HostDeploymentKind, KNOWN_PROVIDER_IDS, ProviderAccountAuthMode, ProviderAccountWithStatus,
    ProviderInfo, RateLimitWindow, Snapshot,
};
use gpui::{
    Div, FontWeight, InteractiveElement, ParentElement, Stateful, Styled, div, prelude::*, px, rgb,
    rgba,
};
use serde_json::{Value, json};

use crate::theme::{
    StatusTone, ThemePalette, danger_pill_colors, primary_action_style, radius, status_pill,
};

#[derive(Debug, Clone, PartialEq)]
pub struct StatusBarQuotaMeter {
    pub account_key: String,
    pub provider_kind: String,
    pub label: String,
    pub remaining_percent: Option<u8>,
    pub status_label_ko: Option<String>,
    pub is_warning: bool,
    pub is_limited: bool,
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

    pub fn status_bar_meters(&self) -> Vec<StatusBarQuotaMeter> {
        let mut worst_by_account: HashMap<String, &RateLimitWindow> = HashMap::new();
        let mut window_order: Vec<String> = Vec::new();
        for w in &self.windows {
            if w.stale {
                continue;
            }
            let key = w
                .account_id
                .clone()
                .unwrap_or_else(|| format!("default:{}", w.provider));
            let next_used = w
                .used_percent
                .unwrap_or(if w.status == "limited" { 100.0 } else { -1.0 });
            match worst_by_account.get(&key) {
                None => {
                    window_order.push(key.clone());
                    worst_by_account.insert(key, w);
                }
                Some(prev) => {
                    let prev_used = prev
                        .used_percent
                        .unwrap_or(if prev.status == "limited" { 100.0 } else { -1.0 });
                    if next_used > prev_used {
                        worst_by_account.insert(key, w);
                    }
                }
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
                let has_active_window = worst_by_account.contains_key(&item.account.id);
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
            if let Some(w) = worst_by_account.get(key) {
                *provider_counts.entry(w.provider.as_str()).or_insert(0) += 1;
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

            if let Some(w) = worst_by_account.get(&item.account.id)
                && let Some(remaining) = window_remaining_percent(w)
            {
                let is_limited = w.status == "limited" || remaining == 0;
                let is_warning = !is_limited && (w.status == "warning" || remaining <= 20);
                meters.push(StatusBarQuotaMeter {
                    account_key: item.account.id.clone(),
                    provider_kind: provider_kind.clone(),
                    label,
                    remaining_percent: Some(remaining),
                    status_label_ko: None,
                    is_warning,
                    is_limited,
                });
                continue;
            }

            let (status_text, auth_warning) = status_bar_auth_copy(item.status.auth_state);
            let window_warning = worst_by_account
                .get(&item.account.id)
                .is_some_and(|w| w.status == "warning");
            meters.push(StatusBarQuotaMeter {
                account_key: item.account.id.clone(),
                provider_kind: provider_kind.clone(),
                label,
                remaining_percent: None,
                status_label_ko: Some(status_text.to_string()),
                is_warning: auth_warning || window_warning,
                is_limited: false,
            });
        }

        for key in orphan_keys {
            let Some(w) = worst_by_account.get(&key) else {
                continue;
            };
            let remaining = window_remaining_percent(w);
            let is_limited = w.status == "limited" || remaining == Some(0);
            let is_warning =
                !is_limited && (w.status == "warning" || remaining.is_some_and(|pct| pct <= 20));
            let multi = provider_counts.get(w.provider.as_str()).copied().unwrap_or(0) > 1;
            let base_name = display_provider_name(&w.provider);
            let label = match w.account_label.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                Some(acct) if multi => format!("{base_name} · {acct}"),
                _ => base_name.to_string(),
            };
            meters.push(StatusBarQuotaMeter {
                account_key: key,
                provider_kind: w.provider.clone(),
                label,
                remaining_percent: remaining,
                status_label_ko: if remaining.is_none() {
                    Some("—".to_string())
                } else {
                    None
                },
                is_warning,
                is_limited,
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

fn window_remaining_percent(w: &RateLimitWindow) -> Option<u8> {
    let used = w.used_percent.map(|u| u.round().clamp(0.0, 100.0) as u8).or(
        if w.status == "limited" {
            Some(100)
        } else {
            None
        },
    );
    used.map(|u| 100u8.saturating_sub(u))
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
    let (action_bg, action_fg) = primary_action_style(palette, true);
    let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);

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

    if state.accounts.is_empty() {
        accounts_card = accounts_card.child(
            div()
                .text_size(px(11.5))
                .text_color(rgb(palette.text_tertiary))
                .child("등록된 AI 제공자 계정이 없습니다."),
        );
    } else {
        for (idx, item) in state.accounts.iter().enumerate() {
            let acct = &item.account;
            let status = &item.status;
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
                .when(idx == 0, |el| {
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
                .border_color(rgba(palette.line))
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
                                .child(status_pill(palette, "●", badge_label, badge_tone)),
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
            if let Some(reordered) = state.reorder_accounts_ids(idx, -1) {
                let cb = on_action.clone();
                actions_row = actions_row.child(small_btn(
                    palette,
                    ("acct-up", idx),
                    "↑",
                    move || cb(ProviderSettingsAction::ReorderAccounts(reordered.clone())),
                ));
            }
            if let Some(reordered) = state.reorder_accounts_ids(idx, 1) {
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
                let toggle_label = if acct.enabled { "사용 중" } else { "비활성" };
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
}
