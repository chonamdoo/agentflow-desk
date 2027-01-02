use crate::theme::dim;
pub use crate::ui_components::nara::is_sensitive_account_name;
use crate::ui_components::nara::{NaraDisplayLang, is_internal_account_identifier};
use crate::ui_components::{
    render_raised_settings_card, render_wrap_row_between, render_wrap_row_between_clamped,
    render_wrap_row_tight,
};
use desk_protocol::provider_accounts::{SubscriptionEntry, SubscriptionSummary};
use desk_ui_kit::lang_format;
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, Instant};

use desk_protocol::{
    AccountAuthState, AccountLoginCommandResponse, AccountVerificationState, CapabilityId,
    HostDeploymentKind, PROACTIVE_SWITCH_PRESET_PCTS, ProviderAccountAuthMode,
    ProviderAccountCapabilities, ProviderAccountFailoverPolicy, ProviderAccountImpactResponse,
    ProviderAccountWithStatus, ProviderCliUpdateState, ProviderCliUpdateStatus, ProviderInfo,
    ProviderRegistry, RateLimitWindow, SettingsDocument, Snapshot,
    build_account_failover_proactive_pct_patch, build_account_failover_settings_patch,
    is_billing_inactive_failure_class, is_capability_available,
};
use gpui::{
    Div, FontWeight, Hsla, InteractiveElement, ParentElement, Stateful, Styled, div, prelude::*,
    px, rgb, rgba,
};
use serde_json::Value;

use crate::icons::{IconName, icon_svg};
use crate::theme::{
    StatusTone, ThemePalette, danger_pill_colors, primary_action_style, radius, space, status_pill,
    type_scale,
};
use crate::ui_components::{
    quota_measured_at_label_at, quota_period_label, quota_period_name, quota_reading,
    quota_reset_countdown, quota_reset_label, quota_reset_passed,
};

type AccountWindows<'a> = BTreeMap<(&'a str, Cow<'a, str>), Vec<&'a RateLimitWindow>>;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StatusBarQuotaWindow {
    pub window_id: String,
    pub window_label: String,
    pub remaining_percent: Option<u8>,
    pub resets_at_short: Option<String>,
    pub resets_countdown: Option<String>,
    pub measured_at: Option<String>,
    pub severity_label: Option<String>,
    pub is_warning: bool,
    pub is_limited: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct StatusBarQuotaMeter {
    pub account_key: String,
    pub provider_kind: String,
    pub label: String,
    pub remaining_percent: Option<u8>,
    pub status_label: Option<String>,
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
    pub is_installed: bool,
    pub is_disabled: bool,
    pub can_toggle: bool,
    pub needs_login: bool,
    pub reauth_account_id: Option<String>,
}

pub fn provider_toggle_availability_label(
    item: &ProviderToggleRow,
    lang: crate::ui_components::nara::NaraDisplayLang,
) -> &'static str {
    if item.is_disabled {
        lang.text("꺼짐", "Off")
    } else if !item.is_installed {
        lang.text("미설치", "Not installed")
    } else if item.needs_login {
        lang.text("재로그인 필요", "Sign-in needed")
    } else {
        lang.text("사용 가능", "Available")
    }
}

pub fn is_provider_in_disabled_list(
    registry: &ProviderRegistry,
    id: &str,
    disabled: &[String],
) -> bool {
    let norm = registry.normalize_or_raw(id);
    !norm.is_empty()
        && disabled
            .iter()
            .any(|entry| registry.normalize_or_raw(entry).eq_ignore_ascii_case(&norm))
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

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ProviderSettingsTab {
    #[default]
    Accounts,
    CliUpdates,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountImpactActionMode {
    Logout,
    Disconnect,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountImpactDialogState {
    pub request: u64,
    pub account_id: String,
    pub mode: AccountImpactActionMode,
    pub loading: bool,
    pub submitting: bool,
    pub impact: Option<ProviderAccountImpactResponse>,
    pub error: Option<String>,
}

pub const OWNER_AUTO_ROTATE_TERMS_NOTICE: &str =
    "구독 약관 허용 범위 내에서 소유자 본인 계정만 자동 전환합니다";
pub const OWNER_AUTO_ROTATE_TERMS_NOTICE_EN: &str =
    "Switches automatically only between accounts you own, within the subscription terms";
pub const BILLING_INACTIVE_BADGE_LABEL: &str = "결제 중단";
pub const BILLING_INACTIVE_BADGE_LABEL_EN: &str = "Billing stopped";
pub const BILLING_INACTIVE_DETAIL_ON: &str = "자동 전환에서 제외됨 · 남은 계정으로 실행";
pub const BILLING_INACTIVE_DETAIL_ON_EN: &str =
    "Left out of automatic switching · running on the remaining accounts";
pub const BILLING_INACTIVE_DETAIL_OFF: &str = "자동 전환 꺼짐 · 다른 계정을 직접 선택하세요";
pub const BILLING_INACTIVE_DETAIL_OFF_EN: &str =
    "Automatic switching is off · choose another account yourself";
pub const BILLING_INACTIVE_DETAIL_ZERO: &str = "자동 전환에서 제외됨 · 사용 가능한 계정 없음";
pub const BILLING_INACTIVE_DETAIL_ZERO_EN: &str =
    "Left out of automatic switching · no usable accounts";
pub const LIMIT_EXHAUSTED_DETAIL_ON: &str = "한도 도달 시 남은 계정으로 자동 전환됩니다";
pub const LIMIT_EXHAUSTED_DETAIL_ON_EN: &str =
    "Switches to a remaining account when the limit is reached";
pub const LIMIT_EXHAUSTED_DETAIL_OFF: &str =
    "다른 계정으로 자동 전환하지 않습니다. 초기화 뒤 같은 계정으로 다시 시도하세요.";
pub const LIMIT_EXHAUSTED_DETAIL_OFF_EN: &str =
    "It doesn't switch to another account. Try again with the same account after the reset.";
pub const OWNER_AUTO_ROTATE_DISABLED_BY_B_OFF: &str =
    "Class B 비활성화 상태로 자동 순환을 사용할 수 없습니다";
pub const OWNER_AUTO_ROTATE_DISABLED_BY_B_OFF_EN: &str =
    "Automatic rotation isn't available because Class B is turned off";
pub const OWNER_AUTO_ROTATE_UNSUPPORTED_PROVIDER: &str =
    "이 제공자는 공식 격리 다중 프로필·신원 확인을 아직 지원하지 않습니다";
pub const OWNER_AUTO_ROTATE_UNSUPPORTED_PROVIDER_EN: &str =
    "This provider doesn't support official isolated profiles and identity checks yet";
pub const NO_USABLE_ACCOUNTS_LABEL: &str = "사용 가능한 계정 없음";
pub const NO_USABLE_ACCOUNTS_LABEL_EN: &str = "No usable accounts";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnerAutoRotateSupport {
    Supported,
    DisabledByKillSwitch,
    Unsupported,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderAccountRecoveryKind {
    Transient,
    PermissionDenied,
    LoginExpired,
    AccountMismatch,
    DeviceRevoked,
    UsageFailed,
    LimitExhausted,
    BillingInactive,
    Unsupported,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderAccountRecoveryGuide {
    pub kind: ProviderAccountRecoveryKind,
    pub dedupe_key: String,
    pub title: String,
    pub detail: String,
    pub allow_cli_relogin: bool,
}

pub const ACCOUNT_ALIAS_MAX_CHARS: usize = 14;

pub fn default_account_number(
    item: &ProviderAccountWithStatus,
    same_provider_items: &[&ProviderAccountWithStatus],
) -> i64 {
    account_rank(item, same_provider_items.iter().copied())
}

fn account_rank<'a>(
    item: &ProviderAccountWithStatus,
    accounts: impl Iterator<Item = &'a ProviderAccountWithStatus> + Clone,
) -> i64 {
    if let Some(n) = item.account.default_display_number
        && n > 0
    {
        return n;
    }
    let Some(target_priority) = accounts
        .clone()
        .filter(|entry| entry.account.id == item.account.id)
        .map(|entry| entry.account.priority)
        .min()
    else {
        return 1;
    };
    let rank = accounts
        .filter(|entry| {
            entry
                .account
                .priority
                .cmp(&target_priority)
                .then_with(|| entry.account.id.cmp(&item.account.id))
                .is_lt()
        })
        .count();
    (rank + 1) as i64
}

pub fn default_account_number_label(
    item: &ProviderAccountWithStatus,
    same_provider_items: &[&ProviderAccountWithStatus],
) -> String {
    format!("계정 {}", default_account_number(item, same_provider_items))
}

fn non_sensitive_account_name(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    (!trimmed.is_empty() && !is_sensitive_account_name(trimmed)).then_some(trimmed)
}

pub(crate) fn safe_display_account_name(raw: &str) -> Option<&str> {
    non_sensitive_account_name(raw).filter(|s| !is_internal_account_identifier(s))
}

fn safe_account_name(item: &ProviderAccountWithStatus) -> Option<&str> {
    item.account
        .display_alias
        .as_deref()
        .and_then(safe_display_account_name)
        .or_else(|| safe_display_account_name(&item.account.label))
}

pub(crate) fn localize_account_name_text(name: &str, lang: NaraDisplayLang) -> String {
    if lang == NaraDisplayLang::En && is_reserved_account_number(name) {
        return name.replacen("계정", "Account", 1);
    }
    name.to_string()
}

pub fn effective_account_display_name(
    item: &ProviderAccountWithStatus,
    same_provider_items: &[&ProviderAccountWithStatus],
) -> String {
    safe_account_name(item)
        .map(str::to_owned)
        .unwrap_or_else(|| default_account_number_label(item, same_provider_items))
}

fn localized_account_name(
    item: &ProviderAccountWithStatus,
    same_provider_items: &[&ProviderAccountWithStatus],
    lang: NaraDisplayLang,
) -> String {
    let name = effective_account_display_name(item, same_provider_items);
    localize_account_name_text(&name, lang)
}

pub(crate) fn localized_account_name_in_accounts(
    registry: &ProviderRegistry,
    item: &ProviderAccountWithStatus,
    all_accounts: &[ProviderAccountWithStatus],
    lang: NaraDisplayLang,
) -> String {
    if let Some(name) = safe_account_name(item) {
        return localize_account_name_text(name, lang);
    }
    let target_provider = registry.normalize_or_raw(&item.account.provider_kind);
    let include_archived = item.account.archived_at.is_some();
    let peers = all_accounts.iter().filter(|entry| {
        (include_archived || entry.account.archived_at.is_none())
            && registry
                .normalize_or_raw(&entry.account.provider_kind)
                .eq_ignore_ascii_case(&target_provider)
    });
    let num = account_rank(item, peers);
    localize_account_name_text(&format!("계정 {num}"), lang)
}

pub(crate) fn resolve_usage_account_display_name<'a>(
    registry: &ProviderRegistry,
    provider_accounts: &[ProviderAccountWithStatus],
    matched_account: Option<&ProviderAccountWithStatus>,
    summary_label: Option<&'a str>,
    fallback_labels: impl IntoIterator<Item = &'a str>,
    account_id: &str,
    lang: NaraDisplayLang,
) -> String {
    let matched_id = matched_account.map(|_| account_id.trim());
    if let Some(alias) = matched_account
        .and_then(|a| a.account.display_alias.as_deref())
        .and_then(safe_display_account_name)
    {
        return localize_account_name_text(alias, lang);
    }
    if let Some(label) = summary_label
        .and_then(safe_display_account_name)
        .filter(|s| matched_id != Some(*s))
    {
        return localize_account_name_text(label, lang);
    }
    if let Some(label) = fallback_labels
        .into_iter()
        .find_map(|raw| safe_display_account_name(raw).filter(|s| matched_id != Some(*s)))
    {
        return localize_account_name_text(label, lang);
    }
    if let Some(item) = matched_account {
        return localized_account_name_in_accounts(registry, item, provider_accounts, lang);
    }
    let masked_input = summary_label
        .map(str::trim)
        .filter(|s| !s.is_empty() && is_internal_account_identifier(s));
    crate::ui_components::nara::mask_usage_account_label(masked_input, account_id, lang)
}

pub fn localized_provider_name(
    registry: &ProviderRegistry,
    kind: &str,
    lang: NaraDisplayLang,
) -> String {
    let name = display_provider_name(registry, kind);
    if lang == NaraDisplayLang::En {
        return name.replacen("호환", "compatible", 1);
    }
    name
}

fn is_valid_alias_char(ch: char) -> bool {
    ch.is_alphanumeric() || matches!(ch, ' ' | '_' | '.' | '-')
}

fn is_reserved_account_number(value: &str) -> bool {
    value
        .strip_prefix("계정 ")
        .is_some_and(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()))
}

pub fn normalize_alias_nfc(input: &str) -> String {
    const S_BASE: u32 = 0xAC00;
    const L_BASE: u32 = 0x1100;
    const V_BASE: u32 = 0x1161;
    const T_BASE: u32 = 0x11A7;
    const L_COUNT: u32 = 19;
    const V_COUNT: u32 = 21;
    const T_COUNT: u32 = 28;
    const N_COUNT: u32 = V_COUNT * T_COUNT;
    const S_COUNT: u32 = L_COUNT * N_COUNT;

    let mut out: Vec<char> = Vec::with_capacity(input.len());
    for ch in input.chars() {
        let code = ch as u32;
        if let Some(&prev) = out.last() {
            let prev_code = prev as u32;
            if (L_BASE..L_BASE + L_COUNT).contains(&prev_code)
                && (V_BASE..V_BASE + V_COUNT).contains(&code)
            {
                let l_idx = prev_code - L_BASE;
                let v_idx = code - V_BASE;
                if let Some(composed) = char::from_u32(S_BASE + (l_idx * V_COUNT + v_idx) * T_COUNT)
                {
                    *out.last_mut().expect("non-empty") = composed;
                    continue;
                }
            } else if (S_BASE..S_BASE + S_COUNT).contains(&prev_code)
                && (prev_code - S_BASE).is_multiple_of(T_COUNT)
                && (T_BASE + 1..T_BASE + T_COUNT).contains(&code)
            {
                let t_idx = code - T_BASE;
                if let Some(composed) = char::from_u32(prev_code + t_idx) {
                    *out.last_mut().expect("non-empty") = composed;
                    continue;
                }
            }
        }
        out.push(ch);
    }
    out.into_iter().collect()
}

pub fn validate_account_alias(
    raw_input: &str,
    target: Option<&ProviderAccountWithStatus>,
    same_provider_items: &[&ProviderAccountWithStatus],
    lang: NaraDisplayLang,
) -> Result<(Option<String>, String), String> {
    let base_num = match target {
        Some(item) => default_account_number(item, same_provider_items),
        None => (same_provider_items.len() + 1) as i64,
    };
    let base_label = format!("계정 {base_num}");
    let nfc_input = normalize_alias_nfc(raw_input);
    let collapsed = nfc_input
        .trim()
        .split(' ')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let collapsed = match collapsed.strip_prefix("Account ") {
        Some(number) if lang == NaraDisplayLang::En => {
            let default_name = format!("계정 {number}");
            if is_reserved_account_number(&default_name) {
                default_name
            } else {
                collapsed
            }
        }
        _ => collapsed,
    };
    if collapsed.is_empty() || collapsed == base_label {
        return Ok((None, base_label));
    }
    if collapsed.chars().count() > ACCOUNT_ALIAS_MAX_CHARS
        || !collapsed.chars().all(is_valid_alias_char)
    {
        return Err(lang
            .text(
                "글자, 숫자, 공백, 점, 밑줄, 붙임표로 14자까지 입력하세요.",
                "Use up to 14 letters, numbers, spaces, periods, underscores, or hyphens.",
            )
            .to_string());
    }
    if is_sensitive_account_name(&collapsed) {
        return Err(lang
            .text(
                "이메일, 경로, API 키처럼 보이는 이름은 쓸 수 없어요.",
                "Names that look like emails, paths, or API keys are not allowed.",
            )
            .to_string());
    }
    if is_reserved_account_number(&collapsed) && collapsed != base_label {
        return Err(lang
            .text(
                "이 서비스에서 다른 계정과 겹치지 않는 별칭을 입력하세요.",
                "Enter an alias that no other account in this service uses.",
            )
            .to_string());
    }
    let has_conflict = same_provider_items.iter().any(|other| {
        if let Some(t) = target
            && other.account.id == t.account.id
        {
            return false;
        }
        let other_display =
            normalize_alias_nfc(&effective_account_display_name(other, same_provider_items));
        let other_base =
            normalize_alias_nfc(&default_account_number_label(other, same_provider_items));
        other_display == collapsed || other_base == collapsed
    });
    if has_conflict {
        return Err(lang
            .text(
                "이 서비스에서 다른 계정과 겹치지 않는 별칭을 입력하세요.",
                "Enter an alias that no other account in this service uses.",
            )
            .to_string());
    }
    Ok((Some(collapsed.clone()), collapsed))
}

pub fn normalize_account_name(raw: &str) -> String {
    let nfc = normalize_alias_nfc(raw);
    nfc.trim()
        .split(' ')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn is_reserved_account_name(value: &str) -> bool {
    let lower = value.to_lowercase();
    let rest = lower
        .strip_prefix("계정")
        .or_else(|| lower.strip_prefix("account"));
    let Some(rest) = rest else {
        return false;
    };
    let digits = rest.trim_start_matches(' ');
    !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit())
}

pub(crate) fn account_name_conflict(lang: NaraDisplayLang) -> String {
    lang.text(
        "이 서비스에서 이미 쓰는 이름이에요. 다른 이름을 입력해 주세요.",
        "This name is already used for this service. Enter a different name.",
    )
    .to_string()
}

pub fn validate_new_account_name(
    raw_input: &str,
    same_provider_items: &[&ProviderAccountWithStatus],
    lang: NaraDisplayLang,
) -> Result<String, String> {
    let name = normalize_account_name(raw_input);
    if name.is_empty() {
        return Err(lang
            .text("계정 이름을 입력해 주세요.", "Enter an account name.")
            .to_string());
    }
    if name.chars().count() > ACCOUNT_ALIAS_MAX_CHARS
        || !name.chars().any(char::is_alphanumeric)
        || !name.chars().all(is_valid_alias_char)
    {
        return Err(lang
            .text(
                "글자, 숫자, 공백, 점, 밑줄, 붙임표로 14자까지 입력해 주세요.",
                "Use up to 14 letters, numbers, spaces, periods, underscores, or hyphens.",
            )
            .to_string());
    }
    if is_sensitive_account_name(&name) {
        return Err(lang
            .text(
                "이메일, 경로, API 키처럼 보이는 이름은 쓸 수 없어요.",
                "Names that look like emails, paths, or API keys are not allowed.",
            )
            .to_string());
    }
    if is_reserved_account_name(&name) {
        return Err(lang
            .text(
                "자동으로 붙는 번호 대신 직접 정한 이름을 입력해 주세요.",
                "Enter a name you choose instead of an automatic number.",
            )
            .to_string());
    }
    let target_key = name.to_lowercase();
    let has_conflict = same_provider_items.iter().any(|other| {
        let other_name = effective_account_display_name(other, same_provider_items);
        normalize_account_name(&other_name).to_lowercase() == target_key
    });
    if has_conflict {
        return Err(account_name_conflict(lang));
    }
    Ok(name)
}

pub fn account_badge_mark(raw: &str) -> String {
    let name = normalize_account_name(raw);
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    if first.is_ascii_alphabetic()
        && let Some(second) = chars.next()
        && second.is_ascii_alphabetic()
    {
        let mut two = String::with_capacity(2);
        two.push(first.to_ascii_uppercase());
        two.push(second.to_ascii_uppercase());
        return two;
    }
    first.to_string()
}

pub fn raw_account_name_for_badge(item: &ProviderAccountWithStatus) -> &str {
    if let Some(alias) = item
        .account
        .display_alias
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !is_sensitive_account_name(s))
    {
        return alias;
    }
    let label = item.account.label.trim();
    if !label.is_empty() && !is_sensitive_account_name(label) && !is_reserved_account_number(label)
    {
        return label;
    }
    ""
}

pub fn account_badges_for_provider(
    accounts: &[&ProviderAccountWithStatus],
) -> std::collections::BTreeMap<String, String> {
    let mut out = std::collections::BTreeMap::new();
    if accounts.len() < 2 {
        for item in accounts {
            out.insert(item.account.id.clone(), String::new());
        }
        return out;
    }
    let mut groups: std::collections::BTreeMap<String, Vec<&str>> =
        std::collections::BTreeMap::new();
    for item in accounts {
        let key = account_badge_mark(raw_account_name_for_badge(item));
        groups
            .entry(key)
            .or_default()
            .push(item.account.id.as_str());
    }
    for ids in groups.values_mut() {
        ids.sort_unstable();
    }
    for item in accounts {
        let key = account_badge_mark(raw_account_name_for_badge(item));
        let ids = &groups[&key];
        let pos = ids
            .iter()
            .position(|id| *id == item.account.id.as_str())
            .unwrap_or(0);
        let badge = if key.is_empty() {
            format!("#{}", pos + 1)
        } else if ids.len() == 1 {
            key
        } else {
            format!("{key}{}", pos + 1)
        };
        out.insert(item.account.id.clone(), badge);
    }
    out
}

pub fn preview_new_account_badge(
    raw_name: &str,
    same_provider_items: &[&ProviderAccountWithStatus],
) -> String {
    if same_provider_items.is_empty() {
        return String::new();
    }
    let key = account_badge_mark(raw_name);
    let same_count = same_provider_items
        .iter()
        .filter(|item| account_badge_mark(raw_account_name_for_badge(item)) == key)
        .count();
    if key.is_empty() {
        format!("#{}", same_count + 1)
    } else if same_count == 0 {
        key
    } else {
        format!("{key}{}", same_count + 1)
    }
}

pub fn classify_account_recovery(
    item: &ProviderAccountWithStatus,
    provider_display_name: &str,
    same_provider_items: &[&ProviderAccountWithStatus],
    account_marked_expired: bool,
    owner_auto_rotate: bool,
    usable_account_count: usize,
    lang: NaraDisplayLang,
) -> Option<ProviderAccountRecoveryGuide> {
    let display = localized_account_name(item, same_provider_items, lang);
    let full_label = format_account_meter_label(provider_display_name, &display);
    let auth_gen = item
        .status
        .auth_generation
        .or(item.account.auth_generation)
        .unwrap_or(0);
    let dedupe_key = format!("{}:{auth_gen}", item.account.id);
    match item.status.failure_class.as_deref() {
        Some(fc) if is_billing_inactive_failure_class(Some(fc)) => {
            let detail = if usable_account_count == 0 {
                lang.text(
                    BILLING_INACTIVE_DETAIL_ZERO,
                    BILLING_INACTIVE_DETAIL_ZERO_EN,
                )
            } else if owner_auto_rotate {
                lang.text(BILLING_INACTIVE_DETAIL_ON, BILLING_INACTIVE_DETAIL_ON_EN)
            } else {
                lang.text(BILLING_INACTIVE_DETAIL_OFF, BILLING_INACTIVE_DETAIL_OFF_EN)
            };
            return Some(ProviderAccountRecoveryGuide {
                kind: ProviderAccountRecoveryKind::BillingInactive,
                dedupe_key,
                title: lang
                    .text(
                        BILLING_INACTIVE_BADGE_LABEL,
                        BILLING_INACTIVE_BADGE_LABEL_EN,
                    )
                    .to_string(),
                detail: detail.to_string(),
                allow_cli_relogin: false,
            });
        }
        Some("mobile_unpaired") => {
            return Some(ProviderAccountRecoveryGuide {
                kind: ProviderAccountRecoveryKind::DeviceRevoked,
                dedupe_key,
                title: lang
                    .text(
                        "이 기기의 연결이 해제됐어요",
                        "This device was disconnected",
                    )
                    .to_string(),
                detail: lang
                    .text(
                        "기기 연결 설정에서 다시 페어링하세요.",
                        "Pair it again in the device connection settings.",
                    )
                    .to_string(),
                allow_cli_relogin: false,
            });
        }
        Some("account_org_mismatch") => {
            return Some(ProviderAccountRecoveryGuide {
                kind: ProviderAccountRecoveryKind::AccountMismatch,
                dedupe_key,
                title: lang
                    .text(
                        "이 대화와 연결된 계정이 달라요",
                        "The account linked to this chat is different",
                    )
                    .to_string(),
                detail: lang_format!(
                    lang,
                    "{full_label} 계정을 확인할 때까지 전송을 멈춥니다.",
                    "Sending is paused until the {full_label} account is confirmed."
                ),
                allow_cli_relogin: false,
            });
        }
        Some("workspace_permission_denied" | "model_restricted") => {
            return Some(ProviderAccountRecoveryGuide {
                kind: ProviderAccountRecoveryKind::PermissionDenied,
                dedupe_key,
                title: lang
                    .text(
                        "이 계정에는 요청한 작업 권한이 없어요",
                        "This account doesn't have permission for the requested work",
                    )
                    .to_string(),
                detail: lang_format!(
                    lang,
                    "{full_label}의 권한을 확인하세요.",
                    "Check the permissions of {full_label}."
                ),
                allow_cli_relogin: false,
            });
        }
        Some("cli_auth_expired") => {
            return Some(ProviderAccountRecoveryGuide {
                kind: ProviderAccountRecoveryKind::LoginExpired,
                dedupe_key,
                title: lang_format!(
                    lang,
                    "{full_label}에 다시 로그인하세요",
                    "Sign in to {full_label} again"
                ),
                detail: lang
                    .text(
                        "다른 계정과 작성 중인 초안은 유지됩니다.",
                        "Other accounts and your draft are kept.",
                    )
                    .to_string(),
                allow_cli_relogin: true,
            });
        }
        Some("host_disconnect" | "auth_check_delayed" | "network_error" | "os_keychain_locked") => {
            return Some(ProviderAccountRecoveryGuide {
                kind: ProviderAccountRecoveryKind::Transient,
                dedupe_key,
                title: lang
                    .text(
                        "연결을 다시 확인하고 있어요",
                        "Checking the connection again",
                    )
                    .to_string(),
                detail: lang
                    .text(
                        "화면을 유지합니다. 확인이 끝날 때까지 전송하지 않습니다.",
                        "This screen stays as is. Nothing is sent until the check finishes.",
                    )
                    .to_string(),
                allow_cli_relogin: false,
            });
        }
        Some("subscription_limit_exhausted") => {
            let detail = if owner_auto_rotate && usable_account_count > 0 {
                lang.text(LIMIT_EXHAUSTED_DETAIL_ON, LIMIT_EXHAUSTED_DETAIL_ON_EN)
            } else {
                lang.text(LIMIT_EXHAUSTED_DETAIL_OFF, LIMIT_EXHAUSTED_DETAIL_OFF_EN)
            };
            return Some(ProviderAccountRecoveryGuide {
                kind: ProviderAccountRecoveryKind::LimitExhausted,
                dedupe_key,
                title: lang_format!(
                    lang,
                    "{full_label} 구독 한도에 도달했어요",
                    "{full_label} reached its subscription limit"
                ),
                detail: detail.to_string(),
                allow_cli_relogin: false,
            });
        }
        Some("usage_api_failed") => {
            return Some(ProviderAccountRecoveryGuide {
                kind: ProviderAccountRecoveryKind::UsageFailed,
                dedupe_key,
                title: lang
                    .text(
                        "지금은 사용량을 확인할 수 없어요",
                        "Usage can't be checked right now",
                    )
                    .to_string(),
                detail: item
                    .status
                    .usage
                    .as_ref()
                    .and_then(|u| u.fetched_at.as_deref())
                    .or(item.status.last_checked_at.as_deref())
                    .map(|ts| lang_format!(lang, "마지막 확인 시각: {ts}", "Last checked: {ts}"))
                    .unwrap_or_else(|| {
                        lang.text("마지막 확인 시각 미제공", "No last check time provided")
                            .to_string()
                    }),
                allow_cli_relogin: false,
            });
        }
        _ => {}
    }
    if account_marked_expired
        || item.status.verification_state == Some(AccountVerificationState::NeedsLogin)
        || item.status.auth_state == AccountAuthState::NeedsLogin
    {
        return Some(ProviderAccountRecoveryGuide {
            kind: ProviderAccountRecoveryKind::LoginExpired,
            dedupe_key,
            title: lang_format!(
                lang,
                "{full_label}에 다시 로그인하세요",
                "Sign in to {full_label} again"
            ),
            detail: lang
                .text(
                    "다른 계정과 작성 중인 초안은 유지됩니다.",
                    "Other accounts and your draft are kept.",
                )
                .to_string(),
            allow_cli_relogin: true,
        });
    }
    if item.status.verification_state == Some(AccountVerificationState::Unsupported) {
        return Some(ProviderAccountRecoveryGuide {
            kind: ProviderAccountRecoveryKind::Unsupported,
            dedupe_key,
            title: lang
                .text(
                    "다중 프로필 격리를 확인할 수 없어요",
                    "Profile isolation couldn't be confirmed",
                )
                .to_string(),
            detail: lang
                .text(
                    "이 환경에서는 공식 단일 호스트 로그인만 지원합니다.",
                    "This environment only supports the official single host sign-in.",
                )
                .to_string(),
            allow_cli_relogin: false,
        });
    }
    None
}

pub fn impact_snapshot_changed(
    before: &ProviderAccountImpactResponse,
    after: &ProviderAccountImpactResponse,
) -> bool {
    let proj_a: Vec<&str> = before
        .affected_projects
        .iter()
        .map(|p| p.project_id.as_str())
        .collect();
    let proj_b: Vec<&str> = after
        .affected_projects
        .iter()
        .map(|p| p.project_id.as_str())
        .collect();
    let jobs_a: Vec<&str> = before
        .affected_scheduled_jobs
        .iter()
        .map(|j| j.id.as_str())
        .collect();
    let jobs_b: Vec<&str> = after
        .affected_scheduled_jobs
        .iter()
        .map(|j| j.id.as_str())
        .collect();
    let auto_a: Vec<&str> = before
        .affected_automations
        .iter()
        .map(|a| a.id.as_str())
        .collect();
    let auto_b: Vec<&str> = after
        .affected_automations
        .iter()
        .map(|a| a.id.as_str())
        .collect();
    proj_a != proj_b
        || jobs_a != jobs_b
        || auto_a != auto_b
        || before.blocking_work.running_turns != after.blocking_work.running_turns
        || before.blocking_work.pending_approvals != after.blocking_work.pending_approvals
        || before.preserved_records.session_count != after.preserved_records.session_count
        || before.preserved_records.usage_record_count != after.preserved_records.usage_record_count
        || before.preserved_records.usage_records_preserved
            != after.preserved_records.usage_records_preserved
        || before.capabilities.individual_logout_supported
            != after.capabilities.individual_logout_supported
        || before.capabilities.disconnect_supported != after.capabilities.disconnect_supported
}

#[derive(Debug, Clone)]
pub enum ProviderSettingsAction {
    OpenSetup,
    OpenAddAccount,
    OpenRenameAlias {
        account_id: String,
    },
    SelectTab(ProviderSettingsTab),
    SelectProvider(Option<String>),
    ToggleProviderEnabled {
        id: String,
        enabled: bool,
    },
    ToggleAccountEnabled {
        id: String,
        enabled: bool,
    },
    ReorderAccounts(Vec<String>),
    ProbeAccount(String),
    ShowLoginCommand(String),
    CopyLoginCommand(String),
    OpenLoginCommandInTerminal(AccountLoginCommandResponse),
    DeleteAccount(String),
    RequestAccountImpact {
        account_id: String,
        mode: AccountImpactActionMode,
    },
    ConfirmLogoutAccount {
        account_id: String,
        expected_impact: ProviderAccountImpactResponse,
    },
    ConfirmDisconnectAccount {
        account_id: String,
        expected_impact: ProviderAccountImpactResponse,
    },
    DismissImpactDialog,
    RenameAccountAlias {
        account_id: String,
        alias: Option<String>,
    },
    SetProjectDefaultAccount {
        project_id: String,
        provider_kind: String,
        account_id: Option<String>,
    },
    DismissLoginCommand,
    TriggerProviderCliUpdate(String),
    ReinstallAfRoot {
        provider_id: String,
        root: String,
    },
    ReloadProviderCliUpdate(String),
    RequestProviderCliUpdateConfirm(String),
    CancelProviderCliUpdateConfirm,
    RequestProviderCliAutoUpdateConsent(String),
    CancelProviderCliAutoUpdateConsent,
    SetProviderCliAutoUpdate {
        provider_id: String,
        enabled: bool,
    },
    SetOwnerAutoRotate {
        provider_id: String,
        enabled: bool,
    },
    SetProactiveSwitchRemainingPct {
        provider_id: String,
        pct: Option<u8>,
    },
}

#[derive(Debug, Clone)]
pub struct ProviderAccountsViewState {
    pub display_lang: NaraDisplayLang,
    pub accounts_collapsed: bool,
    pub registry: ProviderRegistry,
    pub installed_providers: Vec<ProviderInfo>,
    pub disabled_providers: Vec<String>,
    pub accounts: Vec<ProviderAccountWithStatus>,
    pub host_kind: HostDeploymentKind,
    pub is_b_off: bool,
    pub windows: Vec<RateLimitWindow>,
    pub subscription_summary: Option<SubscriptionSummary>,
    pub usage_refresh_at: Option<Instant>,
    pub usage_failed: bool,
    pub account_list_loaded: Option<bool>,
    pub busy: bool,
    pub error_message: Option<String>,
    pub probing_account_id: Option<String>,
    pub login_command: Option<AccountLoginCommandResponse>,
    pub login_command_notice: Option<String>,
    pub auth_expired_providers: std::collections::HashSet<String>,
    pub auth_expired_accounts: std::collections::HashSet<String>,
    pub active_tab: ProviderSettingsTab,
    pub selected_provider_id: Option<String>,
    pub pending_impact: Option<AccountImpactDialogState>,
    pub active_project_id: Option<String>,
    pub active_project_name: Option<String>,
    pub active_project_default_accounts: BTreeMap<String, String>,
    pub multi_account_login_available: bool,
    pub cli_update_available: bool,
    pub cli_auto_update_available: bool,
    pub cli_auto_update_settings: BTreeMap<String, bool>,
    pub cli_update_pending_confirm: Option<String>,
    pub cli_auto_update_pending_consent: Option<String>,
    pub cli_auto_update_saving: HashSet<String>,
    pub cli_update_triggering: HashSet<String>,
    pub cli_updates: BTreeMap<String, ProviderCliUpdateStatus>,
    pub cli_update_fetched_generation: Option<u64>,
    pub cli_update_fetched_providers: HashSet<String>,
    pub cli_update_errors: BTreeMap<String, String>,
    pub cli_auto_update_errors: BTreeMap<String, String>,
    pub cli_reinstall_errors: BTreeMap<String, String>,
    pub cli_reinstalling_root: Option<String>,
    pub server_connected: bool,
    pub account_failover: BTreeMap<String, ProviderAccountFailoverPolicy>,
    pub account_capabilities_by_provider: BTreeMap<String, ProviderAccountCapabilities>,
    pub raw_providers_settings: Option<Value>,
}

impl Default for ProviderAccountsViewState {
    fn default() -> Self {
        Self {
            display_lang: NaraDisplayLang::Ko,
            accounts_collapsed: false,
            registry: ProviderRegistry::default(),
            installed_providers: Vec::new(),
            disabled_providers: Vec::new(),
            accounts: Vec::new(),
            host_kind: HostDeploymentKind::LocalOther,
            is_b_off: false,
            windows: Vec::new(),
            subscription_summary: None,
            usage_refresh_at: None,
            usage_failed: false,
            account_list_loaded: None,
            busy: false,
            error_message: None,
            probing_account_id: None,
            login_command: None,
            login_command_notice: None,
            auth_expired_providers: std::collections::HashSet::new(),
            auth_expired_accounts: std::collections::HashSet::new(),
            active_tab: ProviderSettingsTab::Accounts,
            selected_provider_id: None,
            pending_impact: None,
            active_project_id: None,
            active_project_name: None,
            active_project_default_accounts: BTreeMap::new(),
            multi_account_login_available: false,
            cli_update_available: false,
            cli_auto_update_available: false,
            cli_auto_update_settings: BTreeMap::new(),
            cli_update_pending_confirm: None,
            cli_auto_update_pending_consent: None,
            cli_auto_update_saving: HashSet::new(),
            cli_update_triggering: HashSet::new(),
            cli_updates: BTreeMap::new(),
            cli_update_errors: BTreeMap::new(),
            cli_auto_update_errors: BTreeMap::new(),
            cli_reinstall_errors: BTreeMap::new(),
            cli_reinstalling_root: None,
            server_connected: true,
            cli_update_fetched_generation: None,
            cli_update_fetched_providers: HashSet::new(),
            account_failover: BTreeMap::new(),
            account_capabilities_by_provider: BTreeMap::new(),
            raw_providers_settings: None,
        }
    }
}

pub fn isolated_login_env_entries(
    cmd: &AccountLoginCommandResponse,
) -> Vec<(String, Option<String>)> {
    let mut merged: BTreeMap<String, Option<String>> = BTreeMap::new();
    for key in &cmd.env_keys {
        let trimmed = key.trim();
        if !trimmed.is_empty() {
            merged.entry(trimmed.to_string()).or_insert(None);
        }
    }
    for (key, value) in &cmd.env {
        let trimmed = key.trim();
        if !trimmed.is_empty() {
            merged.insert(trimmed.to_string(), Some(value.clone()));
        }
    }
    merged.into_iter().collect()
}

pub fn format_isolated_login_command(cmd: &AccountLoginCommandResponse) -> String {
    let trimmed = cmd.command.trim();
    let entries = isolated_login_env_entries(cmd);
    let mut prefixes: Vec<String> = Vec::new();
    for (key, value) in entries {
        let Some(val) = value else {
            continue;
        };
        let assignment_prefix = format!("{key}=");
        if trimmed.contains(&assignment_prefix) {
            continue;
        }
        let quoted = if val.contains('\'') {
            format!("'{}'", val.replace('\'', "'\\''"))
        } else if val.chars().any(char::is_whitespace) {
            format!("'{val}'")
        } else {
            val
        };
        prefixes.push(format!("{key}={quoted}"));
    }
    if prefixes.is_empty() {
        trimmed.to_string()
    } else {
        format!("{} {trimmed}", prefixes.join(" "))
    }
}

impl ProviderAccountsViewState {
    pub(crate) fn finish_impact(&mut self, request: u64, result: &Result<(), String>) -> bool {
        let Some(dialog) = &mut self.pending_impact else {
            return false;
        };
        if dialog.request != request || !dialog.submitting {
            return false;
        }
        match result {
            Ok(()) => self.pending_impact = None,
            Err(message) => {
                dialog.submitting = false;
                dialog.error = Some(message.clone());
            }
        }
        true
    }

    pub fn show_accounts(&self) -> bool {
        !self.accounts_collapsed || self.account_feedback_visible()
    }

    pub fn account_feedback_visible(&self) -> bool {
        self.error_message.is_some()
            || self.login_command.is_some()
            || self.probing_account_id.is_some()
            || self.pending_impact.is_some()
    }

    pub fn set_server_connected(&mut self, connected: bool) {
        self.server_connected = connected;
        if !connected {
            self.cli_update_pending_confirm = None;
            self.cli_auto_update_pending_consent = None;
        }
    }

    pub fn sync_from_snapshot(&mut self, snap: &Snapshot) {
        self.registry = snap.provider_registry();
        self.installed_providers = snap.runner.providers.clone();
        self.sync_from_settings(&snap.settings);
        let preferred_project_id = self.active_project_id.clone();
        self.sync_active_project(preferred_project_id.as_deref(), &snap.projects);
        self.multi_account_login_available = is_capability_available(
            snap.capabilities.as_ref(),
            CapabilityId::ProvidersMultiAccountLogin,
        );
        self.cli_update_available =
            is_capability_available(snap.capabilities.as_ref(), CapabilityId::ProvidersCliUpdate);
        self.cli_auto_update_available = is_capability_available(
            snap.capabilities.as_ref(),
            CapabilityId::ProvidersCliAutoUpdate,
        );
        if !self.cli_update_available {
            self.cli_update_fetched_generation = None;
            self.cli_update_fetched_providers.clear();
        }
    }

    pub fn sync_active_project(
        &mut self,
        preferred_project_id: Option<&str>,
        projects: &[desk_protocol::Project],
    ) {
        let selected = preferred_project_id
            .and_then(|pid| {
                projects
                    .iter()
                    .find(|p| p.id == pid && p.archived_at.is_none())
            })
            .or_else(|| projects.iter().find(|p| p.archived_at.is_none()));
        if let Some(proj) = selected {
            self.active_project_id = Some(proj.id.clone());
            self.active_project_name = Some(proj.name.clone());
            self.active_project_default_accounts = proj.default_accounts.clone();
        } else {
            self.active_project_id = None;
            self.active_project_name = None;
            self.active_project_default_accounts.clear();
        }
    }

    pub fn take_unfetched_cli_update_providers(&mut self, generation: u64) -> Vec<String> {
        if !self.cli_update_available {
            self.cli_update_fetched_generation = None;
            self.cli_update_fetched_providers.clear();
            return Vec::new();
        }
        if self.cli_update_fetched_generation != Some(generation) {
            self.cli_update_fetched_generation = Some(generation);
            self.cli_update_fetched_providers.clear();
            self.cli_update_errors.clear();
            self.cli_auto_update_saving.clear();
            self.cli_auto_update_errors.clear();
            self.cli_reinstall_errors.clear();
            self.cli_update_pending_confirm = None;
            self.cli_auto_update_pending_consent = None;
            self.cli_update_triggering.clear();
        }
        let mut pending = Vec::new();
        for provider in &self.installed_providers {
            let norm = self.registry.normalize_or_raw(&provider.id);
            if !norm.is_empty()
                && (self.registry.is_empty() || self.registry.resolve(&norm).is_some())
                && self.provider_supports_cli_lookup(&norm)
                && self.cli_update_fetched_providers.insert(norm.clone())
            {
                pending.push(norm);
            }
        }
        pending
    }

    pub fn provider_supports_cli_lookup(&self, provider_id: &str) -> bool {
        let canonical = self.registry.normalize_or_raw(provider_id);
        self.registry
            .resolve(&canonical)
            .and_then(|desc| desc.capabilities.latest_version_check)
            .or_else(|| {
                self.account_capabilities_by_provider
                    .get(&canonical)
                    .map(|caps| caps.latest_version_check)
            })
            .unwrap_or(true)
    }

    pub fn provider_supports_cli_auto_update(&self, provider_id: &str) -> bool {
        let canonical = self.registry.normalize_or_raw(provider_id);
        self.provider_opt_in_auto_update(&canonical)
            .or_else(|| {
                self.account_capabilities_by_provider
                    .get(&canonical)
                    .map(|caps| caps.opt_in_auto_update)
            })
            .unwrap_or(false)
    }

    pub fn provider_per_account_usage_source(&self, provider_id: &str) -> Option<bool> {
        let canonical = self.registry.normalize_or_raw(provider_id);
        self.registry
            .resolve(&canonical)
            .and_then(|desc| desc.capabilities.per_account_usage_source)
    }

    pub fn provider_min_usage_interval_secs(&self, provider_id: &str) -> Option<u64> {
        let canonical = self.registry.normalize_or_raw(provider_id);
        self.registry
            .resolve(&canonical)
            .and_then(|desc| desc.min_usage_interval_secs)
            .filter(|&secs| secs > 0)
    }

    pub fn provider_opt_in_auto_update(&self, provider_id: &str) -> Option<bool> {
        let canonical = self.registry.normalize_or_raw(provider_id);
        self.registry
            .resolve(&canonical)
            .and_then(|desc| desc.capabilities.opt_in_auto_update)
    }

    pub fn provider_catalog_meta_parts(&self, provider_id: &str) -> Vec<String> {
        let lang = self.display_lang;
        let mut parts = Vec::new();
        if let Some(per_account) = self.provider_per_account_usage_source(provider_id) {
            parts.push(
                if per_account {
                    lang.text("계정별 사용량", "Per-account usage")
                } else {
                    lang.text("계정별 사용량 미지원", "No per-account usage")
                }
                .to_owned(),
            );
        }
        if let Some(secs) = self.provider_min_usage_interval_secs(provider_id) {
            parts.push(lang_format!(
                lang,
                "확인 간격 최소 {secs}초",
                "Min check interval {secs}s"
            ));
        }
        if self.provider_opt_in_auto_update(provider_id) == Some(false) {
            parts.push(lang.text("수동 업데이트", "Manual updates only").to_owned());
        }
        parts
    }

    pub fn apply_cli_update_loaded(
        &mut self,
        provider_id: String,
        result: Result<ProviderCliUpdateStatus, String>,
        clear_error: bool,
    ) {
        if self.cli_update_pending_confirm.as_deref() == Some(provider_id.as_str()) {
            self.cli_update_pending_confirm = None;
        }
        self.cli_update_triggering.remove(&provider_id);
        match result {
            Ok(status) => {
                if clear_error {
                    self.cli_update_errors.remove(&provider_id);
                }
                self.cli_updates.insert(provider_id, status);
            }
            Err(err) => {
                self.cli_update_errors.insert(provider_id, err);
            }
        }
    }

    pub fn sync_from_settings(&mut self, settings: &Value) {
        self.disabled_providers = extract_disabled_providers_from_settings(settings);
        self.raw_providers_settings = settings.get("providers").cloned();
        let doc = SettingsDocument::from_snapshot_value(settings);
        self.account_failover = doc.providers.account_failover;
        self.cli_auto_update_settings = settings
            .get("providers")
            .and_then(|p| p.get("cliAutoUpdate"))
            .and_then(Value::as_object)
            .map(|map| {
                map.iter()
                    .filter_map(|(key, val)| {
                        let enabled = val.get("enabled").and_then(Value::as_bool)?;
                        Some((key.trim().to_ascii_lowercase(), enabled))
                    })
                    .collect()
            })
            .unwrap_or_default();
    }

    pub fn sync_account_failover_from_settings_doc(&mut self, doc: &SettingsDocument) {
        self.account_failover = doc.providers.account_failover.clone();
        self.raw_providers_settings = serde_json::to_value(&doc.providers).ok();
    }

    pub fn owner_auto_rotate_support(&self, provider_id: &str) -> OwnerAutoRotateSupport {
        if self.is_b_off {
            return OwnerAutoRotateSupport::DisabledByKillSwitch;
        }
        let canonical = self.registry.normalize_or_raw(provider_id);
        let Some(caps) = self.account_capabilities_by_provider.get(&canonical) else {
            return OwnerAutoRotateSupport::Unsupported;
        };
        if caps.official_login && caps.identity_verification && caps.isolated_multi_profile {
            OwnerAutoRotateSupport::Supported
        } else {
            OwnerAutoRotateSupport::Unsupported
        }
    }

    pub fn effective_owner_auto_rotate_for(&self, provider_id: &str) -> bool {
        self.owner_auto_rotate_support(provider_id) == OwnerAutoRotateSupport::Supported
            && self.owner_auto_rotate_for(provider_id)
    }

    pub fn owner_auto_rotate_for(&self, provider_id: &str) -> bool {
        let canonical = self.registry.normalize_or_raw(provider_id);
        self.account_failover
            .get(&canonical)
            .is_some_and(|policy| policy.owner_auto_rotate)
    }

    pub fn proactive_switch_remaining_pct_for(&self, provider_id: &str) -> Option<u8> {
        let canonical = self.registry.normalize_or_raw(provider_id);
        self.account_failover
            .get(&canonical)
            .and_then(|policy| policy.proactive_switch_remaining_pct)
    }

    pub fn provider_account_failover_patch(
        &self,
        provider_id: &str,
        owner_auto_rotate: bool,
        proactive_switch_remaining_pct: Option<u8>,
    ) -> Result<Value, String> {
        let canonical = self.registry.normalize_or_raw(provider_id);
        build_account_failover_settings_patch(
            self.raw_providers_settings.as_ref(),
            &canonical,
            owner_auto_rotate,
            proactive_switch_remaining_pct,
        )
    }

    pub fn provider_account_failover_proactive_pct_patch(
        &self,
        provider_id: &str,
        proactive_switch_remaining_pct: Option<u8>,
    ) -> Result<Value, String> {
        let canonical = self.registry.normalize_or_raw(provider_id);
        build_account_failover_proactive_pct_patch(&canonical, proactive_switch_remaining_pct)
    }

    pub fn is_account_usable(item: &ProviderAccountWithStatus) -> bool {
        if !item.account.enabled || item.account.archived_at.is_some() {
            return false;
        }
        if is_billing_inactive_failure_class(item.status.failure_class.as_deref()) {
            return false;
        }
        matches!(
            item.status.auth_state,
            AccountAuthState::Ready | AccountAuthState::Expiring
        ) || (item.status.auth_state == AccountAuthState::Unknown
            && item.account.auth_mode == ProviderAccountAuthMode::LocalNone)
    }

    pub fn usable_account_count_for_provider(&self, provider_id: &str) -> usize {
        let canonical = self.registry.normalize_or_raw(provider_id);
        self.accounts
            .iter()
            .filter(|item| {
                self.registry.normalize_or_raw(&item.account.provider_kind) == canonical
                    && Self::is_account_usable(item)
            })
            .count()
    }

    pub fn has_billing_inactive_account_for_provider(&self, provider_id: &str) -> bool {
        let canonical = self.registry.normalize_or_raw(provider_id);
        self.accounts.iter().any(|item| {
            item.account.enabled
                && item.account.archived_at.is_none()
                && self.registry.normalize_or_raw(&item.account.provider_kind) == canonical
                && is_billing_inactive_failure_class(item.status.failure_class.as_deref())
        })
    }

    pub fn should_show_no_usable_accounts_danger(&self, provider_id: &str) -> bool {
        self.has_billing_inactive_account_for_provider(provider_id)
            && self.usable_account_count_for_provider(provider_id) == 0
    }

    pub fn is_provider_disabled(&self, provider_id: &str) -> bool {
        is_provider_in_disabled_list(&self.registry, provider_id, &self.disabled_providers)
    }

    pub fn mark_provider_auth_expired(&mut self, provider_id: &str) {
        let norm = self.registry.normalize_or_raw(provider_id);
        if !norm.is_empty() {
            self.auth_expired_providers.insert(norm);
        }
    }

    pub fn clear_provider_auth_expired(&mut self, provider_id: &str) {
        let norm = self.registry.normalize_or_raw(provider_id);
        if !norm.is_empty() {
            self.auth_expired_providers.remove(&norm);
        }
    }

    pub fn mark_account_auth_expired(&mut self, account_id: &str) {
        let trimmed = account_id.trim();
        if !trimmed.is_empty() {
            self.auth_expired_accounts.insert(trimmed.to_string());
        }
    }

    pub fn clear_account_auth_expired(&mut self, account_id: &str) {
        let trimmed = account_id.trim();
        if !trimmed.is_empty() {
            self.auth_expired_accounts.remove(trimmed);
        }
    }

    pub fn is_account_auth_expired(&self, account_id: &str) -> bool {
        self.auth_expired_accounts.contains(account_id.trim())
    }

    fn provider_reauth_state(&self, provider_id: &str) -> (bool, Option<String>) {
        let norm = self.registry.normalize_or_raw(provider_id);
        let matching: Vec<&ProviderAccountWithStatus> = self
            .accounts
            .iter()
            .filter(|a| {
                a.account.enabled
                    && a.account.archived_at.is_none()
                    && self.registry.normalize_or_raw(&a.account.provider_kind) == norm
            })
            .collect();
        let runtime_expired = self.auth_expired_providers.contains(&norm);
        if matching.is_empty() {
            return (runtime_expired, None);
        }
        let has_ready = !runtime_expired
            && matching.iter().any(|a| {
                let is_ready = a.status.verification_state
                    == Some(AccountVerificationState::Verified)
                    || a.status.auth_state == AccountAuthState::Ready;
                is_ready && !self.auth_expired_accounts.contains(&a.account.id)
            });
        if has_ready {
            return (false, None);
        }
        let reauth_target = matching
            .iter()
            .find(|a| {
                self.auth_expired_accounts.contains(&a.account.id)
                    || a.status.verification_state == Some(AccountVerificationState::NeedsLogin)
                    || a.status.auth_state == AccountAuthState::NeedsLogin
            })
            .or_else(|| matching.first())
            .map(|a| a.account.id.clone());
        let needs = runtime_expired
            || matching.iter().any(|a| {
                self.auth_expired_accounts.contains(&a.account.id)
                    || a.status.verification_state == Some(AccountVerificationState::NeedsLogin)
                    || a.status.auth_state == AccountAuthState::NeedsLogin
            });
        (needs, reauth_target)
    }

    pub fn provider_toggle_rows(&self) -> Vec<ProviderToggleRow> {
        let mut rows: Vec<ProviderToggleRow> = Vec::new();
        for desc in self.registry.descriptors() {
            let installed_entry = self
                .installed_providers
                .iter()
                .find(|p| self.registry.normalize_or_raw(&p.id) == desc.id);
            let is_installed = installed_entry.is_some();
            let model_count = installed_entry.map(|p| p.models.len()).unwrap_or(0);
            let display_name = if desc.display_name.trim().is_empty() {
                display_provider_name(&self.registry, &desc.id)
            } else {
                desc.display_name.clone()
            };
            let (needs_login, reauth_account_id) = self.provider_reauth_state(&desc.id);
            rows.push(ProviderToggleRow {
                id: desc.id.clone(),
                display_name,
                model_count,
                is_installed,
                is_disabled: self.is_provider_disabled(&desc.id),
                can_toggle: true,
                needs_login,
                reauth_account_id,
            });
        }
        for p in &self.installed_providers {
            let norm = self.registry.normalize_or_raw(&p.id);
            if !norm.is_empty() && !rows.iter().any(|r| r.id == norm) {
                let display_name = if p.display_name.trim().is_empty() {
                    display_provider_name(&self.registry, &norm)
                } else {
                    p.display_name.clone()
                };
                let (needs_login, reauth_account_id) = self.provider_reauth_state(&norm);
                rows.push(ProviderToggleRow {
                    id: norm.clone(),
                    display_name,
                    model_count: p.models.len(),
                    is_installed: true,
                    is_disabled: self.is_provider_disabled(&norm),
                    can_toggle: self.registry.resolve(&norm).is_some(),
                    needs_login,
                    reauth_account_id,
                });
            }
        }
        for disabled_id in &self.disabled_providers {
            let norm = self.registry.normalize_or_raw(disabled_id);
            if !norm.is_empty() && !rows.iter().any(|r| r.id == norm) {
                rows.push(ProviderToggleRow {
                    id: norm.clone(),
                    display_name: display_provider_name(&self.registry, &norm),
                    model_count: 0,
                    is_installed: false,
                    is_disabled: true,
                    can_toggle: self.registry.resolve(&norm).is_some(),
                    needs_login: false,
                    reauth_account_id: None,
                });
            }
        }
        rows
    }

    pub fn active_account_ids_by_provider(&self) -> HashMap<String, String> {
        let mut selected: HashMap<String, (u8, u32, &str, &str)> = HashMap::new();
        for item in &self.accounts {
            if !item.account.enabled
                || item.account.archived_at.is_some()
                || self.is_provider_disabled(&item.account.provider_kind)
                || is_billing_inactive_failure_class(item.status.failure_class.as_deref())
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
            let provider_key = self.registry.normalize_or_raw(&item.account.provider_kind);
            let candidate_rank = (
                tier,
                item.account.priority,
                item.account.created_at.as_str(),
                item.account.id.as_str(),
            );
            let replace = match selected.get(&provider_key) {
                None => true,
                Some(best_rank) => candidate_rank < *best_rank,
            };
            if replace {
                selected.insert(provider_key, candidate_rank);
            }
        }
        selected
            .into_iter()
            .map(|(provider, (_, _, _, id))| (provider, id.to_string()))
            .collect()
    }

    #[allow(dead_code)]
    pub fn is_active_account(&self, account_id: &str) -> bool {
        self.active_account_ids_by_provider()
            .values()
            .any(|id| id == account_id)
    }

    pub fn account_matches_query(&self, item: &ProviderAccountWithStatus, query: &str) -> bool {
        let lang = self.display_lang;
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return true;
        }
        let acct = &item.account;
        let status = &item.status;
        let provider_norm = self.registry.normalize_or_raw(&acct.provider_kind);
        let provider_display = display_provider_name(&self.registry, &acct.provider_kind);
        let provider_norm_display = display_provider_name(&self.registry, &provider_norm);
        let (auth_ko, _) = auth_state_badge(status.auth_state, lang);
        let auth_wire = auth_state_search_key(status.auth_state);
        let auth_mode_ko = auth_mode_text(acct.auth_mode, lang);
        let enabled_text = if acct.enabled {
            lang.text("활성 사용중", "enabled in use")
        } else {
            lang.text("비활성", "disabled")
        };

        let haystack = [
            acct.label.as_str(),
            acct.provider_kind.as_str(),
            provider_norm.as_str(),
            provider_display.as_str(),
            provider_norm_display.as_str(),
            acct.id.as_str(),
            status.account_email.as_deref().unwrap_or(""),
            auth_ko,
            auth_wire,
            auth_mode_ko,
            enabled_text,
        ];

        trimmed.split_whitespace().all(|token| {
            let needle = token.to_lowercase();
            let norm_needle = self.registry.normalize_or_raw(&needle);
            haystack.iter().any(|field| {
                if field.is_empty() {
                    return false;
                }
                let lower = field.to_lowercase();
                lower.contains(&needle)
                    || (norm_needle != needle && lower.contains(norm_needle.as_str()))
            })
        })
    }

    pub fn filter_accounts(&self, query: &str) -> Vec<(usize, &ProviderAccountWithStatus)> {
        self.accounts
            .iter()
            .enumerate()
            .filter(|(_, item)| self.account_matches_query(item, query))
            .collect()
    }

    fn account_windows(&self, now: i64) -> AccountWindows<'_> {
        let mut by_account = AccountWindows::new();
        for item in &self.accounts {
            for w in &item.status.quota_snapshot.windows {
                if w.provider == item.account.provider_kind
                    && w.account_id
                        .as_deref()
                        .is_none_or(|id| id == item.account.id)
                {
                    insert_quota_window(
                        by_account
                            .entry((&w.provider, Cow::Borrowed(item.account.id.as_str())))
                            .or_default(),
                        w,
                        now,
                    );
                }
            }
        }
        for w in &self.windows {
            let id = w
                .account_id
                .as_deref()
                .map(Cow::Borrowed)
                .unwrap_or_else(|| Cow::Owned(format!("default:{}", w.provider)));
            insert_quota_window(by_account.entry((&w.provider, id)).or_default(), w, now);
        }
        by_account
    }

    pub(crate) fn apply_limits(
        &mut self,
        result: Result<desk_protocol::RateLimitsResponse, String>,
        now: Instant,
    ) {
        self.usage_failed = result.is_err();
        match result {
            Ok(limits) => {
                self.subscription_summary = limits.summary;
                self.windows = limits.windows;
            }
            Err(_) => self.windows.clear(),
        }
        let ttl = self
            .subscription_summary
            .as_ref()
            .map(|s| s.refresh_after_seconds)
            .filter(|seconds| *seconds > 0)
            .unwrap_or(60);
        self.usage_refresh_at = now
            .checked_add(Duration::from_secs(ttl))
            .or_else(|| now.checked_add(Duration::from_secs(60)));
    }

    pub(crate) fn take_due_refresh(&mut self, now: Instant) -> bool {
        self.usage_refresh_at.take_if(|at| *at <= now).is_some()
    }

    fn matches_subscription(&self, entry: &SubscriptionEntry, provider: &str, id: &str) -> bool {
        entry.account_id == id
            && self.registry.normalize_or_raw(&entry.provider)
                == self.registry.normalize_or_raw(provider)
    }

    pub(crate) fn summary_entry(&self, meter: &StatusBarQuotaMeter) -> Option<&SubscriptionEntry> {
        self.subscription_summary
            .as_ref()?
            .entries
            .iter()
            .find(|entry| {
                self.matches_subscription(entry, &meter.provider_kind, &meter.account_key)
            })
    }

    pub(crate) fn append_subscription_windows(&self, meter: &mut StatusBarQuotaMeter) {
        let lang = self.display_lang;
        if meter.primary_window.is_none() {
            return;
        }
        let now = chrono::Utc::now().timestamp();
        for window in &self.windows {
            if window.account_id.as_deref() == Some(&meter.account_key)
                && window.provider == meter.provider_kind
                && !window_expired(window, now)
                && !meter.windows.iter().any(|w| {
                    quota_period_name(&w.window_id) == quota_period_name(&window.window_id)
                })
            {
                meter
                    .windows
                    .push(build_status_bar_window(window, now, None, lang));
            }
        }
    }

    pub(crate) fn empty_subscription_label(&self) -> &'static str {
        let lang = self.display_lang;
        if self.usage_failed || self.account_list_loaded == Some(false) {
            return lang.text("조회 실패", "Lookup failed");
        }
        if self.account_list_loaded.is_none()
            || self.usage_refresh_at.is_none() && self.subscription_summary.is_none()
        {
            return lang.text("구독 미확인", "Subscription unknown");
        }
        let mut accounts = self
            .accounts
            .iter()
            .filter(|item| {
                let a = &item.account;
                a.auth_mode == ProviderAccountAuthMode::SubscriptionCli
                    && a.enabled
                    && a.archived_at.is_none()
                    && !self.is_provider_disabled(&a.provider_kind)
            })
            .peekable();
        if accounts.peek().is_none() {
            return lang.text("등록 구독 없음", "No subscriptions registered");
        }
        if accounts
            .clone()
            .any(|item| item.status.auth_state == AccountAuthState::Error)
        {
            return lang.text("조회 실패", "Lookup failed");
        }
        if accounts.all(|item| {
            matches!(
                item.status.auth_state,
                AccountAuthState::NotConnected | AccountAuthState::NeedsLogin
            )
        }) {
            lang.text("구독 미연결", "Subscription not connected")
        } else {
            lang.text("구독 미확인", "Subscription unknown")
        }
    }

    pub fn status_bar_meters(&self) -> Vec<StatusBarQuotaMeter> {
        self.status_bar_meters_at(chrono::Utc::now().timestamp(), None)
    }

    fn status_bar_meters_at(
        &self,
        now: i64,
        offset: Option<chrono::FixedOffset>,
    ) -> Vec<StatusBarQuotaMeter> {
        let lang = self.display_lang;
        let mut by_account = self.account_windows(now);
        let mut meters = Vec::new();
        for item in &self.accounts {
            let a = &item.account;
            let raw = by_account
                .remove(&(a.provider_kind.as_str(), Cow::Borrowed(a.id.as_str())))
                .unwrap_or_default();
            if !a.enabled || a.archived_at.is_some() || self.is_provider_disabled(&a.provider_kind)
            {
                continue;
            }
            let connected = matches!(
                item.status.auth_state,
                AccountAuthState::Ready | AccountAuthState::Expiring
            );
            let subscribed = a.auth_mode == ProviderAccountAuthMode::SubscriptionCli;
            let raw = if let Some(summary) = &self.subscription_summary
                && a.auth_mode != ProviderAccountAuthMode::ApiKey
            {
                if !subscribed
                    || !connected
                    || self.account_list_loaded == Some(false)
                    || a.id.trim().is_empty()
                    || a.provider_kind.trim().is_empty()
                    || summary
                        .entries
                        .iter()
                        .any(|entry| self.matches_subscription(entry, &a.provider_kind, &a.id))
                {
                    continue;
                }
                Vec::new()
            } else {
                raw
            };
            let custom = !a.id.starts_with("default:")
                && !matches!(
                    item.status.auth_state,
                    AccountAuthState::NotConnected | AccountAuthState::Unknown
                );
            if !connected && !custom && !raw.iter().any(|w| !window_expired(w, now)) {
                continue;
            }
            let (status, warning) = status_bar_auth_copy(item.status.auth_state, lang);
            let fallback = if self.usage_failed && connected && subscribed {
                lang.text("한도 조회 실패", "Limit lookup failed")
            } else if self.subscription_summary.is_some() && subscribed {
                lang.text("한도 미확인", "Limit unknown")
            } else if is_manual_refresh_only_provider(&self.registry, &a.provider_kind) && connected
            {
                lang.text("수동 새로고침", "Manual refresh")
            } else if connected && subscribed {
                lang.text("주간 한도 미확인", "Weekly limit unknown")
            } else {
                status
            };
            let display_label =
                localized_account_name_in_accounts(&self.registry, item, &self.accounts, lang);
            meters.push(build_account_meter(
                &self.registry,
                MeterAccount {
                    id: &a.id,
                    provider: &a.provider_kind,
                    label: &display_label,
                    auth_warning: warning,
                },
                &raw,
                now,
                offset,
                fallback,
                lang,
            ));
        }
        if let Some(summary) = &self.subscription_summary {
            for entry in &summary.entries {
                if entry.account_id.trim().is_empty()
                    || entry.provider.trim().is_empty()
                    || self.is_provider_disabled(&entry.provider)
                {
                    continue;
                }
                let account = self.accounts.iter().find(|item| {
                    self.matches_subscription(entry, &item.account.provider_kind, &item.account.id)
                });
                if let Some(item) = account {
                    let a = &item.account;
                    if !a.enabled
                        || a.archived_at.is_some()
                        || a.auth_mode == ProviderAccountAuthMode::ApiKey
                        || self.is_provider_disabled(&a.provider_kind)
                    {
                        continue;
                    }
                }
                let mut meter = subscription_meter(entry, self.usage_failed, now, offset, lang);
                if let Some(item) = account {
                    let has_custom_alias = item
                        .account
                        .display_alias
                        .as_deref()
                        .and_then(safe_display_account_name)
                        .is_some();
                    let entry_id = entry.account_id.trim();
                    let item_id = item.account.id.trim();
                    let safe_entry_label = entry
                        .account_label
                        .as_deref()
                        .and_then(safe_display_account_name)
                        .filter(|s| *s != entry_id && *s != item_id);
                    let name = entry.display_name.trim();
                    let name = if name.is_empty() {
                        entry.provider.as_str()
                    } else {
                        name
                    };
                    if has_custom_alias || safe_entry_label.is_none() {
                        let display_label = localized_account_name_in_accounts(
                            &self.registry,
                            item,
                            &self.accounts,
                            lang,
                        );
                        meter.label = format_account_meter_label(name, &display_label);
                    } else if let Some(entry_label) = safe_entry_label {
                        let localized = localize_account_name_text(entry_label, lang);
                        meter.label = format_account_meter_label(name, &localized);
                    }
                }
                if let Some(item) = account
                    && matches!(
                        item.status.auth_state,
                        AccountAuthState::NotConnected
                            | AccountAuthState::NeedsLogin
                            | AccountAuthState::Error
                    )
                {
                    meter.primary_window = None;
                    meter.windows.clear();
                    meter.remaining_percent = None;
                    meter.is_limited = false;
                    meter.status_label = Some(
                        if item.status.auth_state == AccountAuthState::Error {
                            lang.text("연결 확인 실패", "Connection check failed")
                        } else {
                            lang.text("구독 미연결", "Subscription not connected")
                        }
                        .into(),
                    );
                }
                meters.push(meter);
            }
            return meters;
        }
        for ((provider, account), raw) in by_account {
            if !self.is_provider_disabled(provider) && raw.iter().any(|w| !window_expired(w, now)) {
                let label = raw
                    .iter()
                    .find_map(|w| {
                        w.account_label
                            .as_deref()
                            .and_then(safe_display_account_name)
                    })
                    .or_else(|| safe_display_account_name(account.as_ref()))
                    .unwrap_or("");
                meters.push(build_account_meter(
                    &self.registry,
                    MeterAccount {
                        id: &account,
                        provider,
                        label,
                        auth_warning: false,
                    },
                    &raw,
                    now,
                    offset,
                    lang.text("한도 미확인", "Limit unknown"),
                    lang,
                ));
            }
        }
        meters
    }

    pub fn reorder_accounts_ids(&self, index: usize, delta: isize) -> Option<Vec<String>> {
        let target = index as isize + delta;
        if target < 0 || (target as usize) >= self.accounts.len() {
            return None;
        }
        let mut ids: Vec<String> = self.accounts.iter().map(|a| a.account.id.clone()).collect();
        ids.swap(index, target as usize);
        Some(ids)
    }
}

pub const ACCOUNT_ENDPOINT_PROVIDER_KINDS: [&str; 3] = ["ollama", "lmstudio", "openai_compat"];

pub fn is_manual_refresh_only_provider(registry: &ProviderRegistry, kind: &str) -> bool {
    desk_protocol::provider_accounts::is_manual_refresh_only_provider(registry, kind, "")
}

pub fn display_account_only_provider_name(kind: &str) -> Option<&'static str> {
    match kind.trim().to_ascii_lowercase().as_str() {
        "ollama" => Some("Ollama"),
        "lmstudio" => Some("LM Studio"),
        "openai_compat" => Some("OpenAI 호환"),
        _ => None,
    }
}

pub fn display_provider_name(registry: &ProviderRegistry, kind: &str) -> String {
    if registry.resolve(kind).is_some() {
        return registry.display_name(kind);
    }
    if let Some(account_only) = display_account_only_provider_name(kind) {
        return account_only.to_string();
    }
    kind.trim().to_string()
}

fn strip_ascii_case_insensitive_prefix<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    if prefix.is_empty() {
        return None;
    }
    let mut chars = text.char_indices();
    let mut end = 0;
    for expected in prefix.chars() {
        let (idx, actual) = chars.next()?;
        if !actual.eq_ignore_ascii_case(&expected) {
            return None;
        }
        end = idx + actual.len_utf8();
    }
    Some(&text[end..])
}

fn format_account_meter_label(provider_name: &str, account_label: &str) -> String {
    let provider_name = provider_name.trim();
    let label = account_label.trim();
    if provider_name.is_empty() {
        return label.to_string();
    }
    if label.is_empty() || label.eq_ignore_ascii_case(provider_name) {
        return provider_name.to_string();
    }
    if let Some(rest) = strip_ascii_case_insensitive_prefix(label, provider_name)
        && !rest.chars().next().is_some_and(char::is_alphanumeric)
    {
        return label.to_string();
    }
    format!("{provider_name} · {label}")
}

fn subscription_meter(
    entry: &SubscriptionEntry,
    failed: bool,
    now: i64,
    offset: Option<chrono::FixedOffset>,
    lang: NaraDisplayLang,
) -> StatusBarQuotaMeter {
    let name = entry.display_name.trim();
    let name = if name.is_empty() {
        entry.provider.as_str()
    } else {
        name
    };
    let safe_label = entry
        .account_label
        .as_deref()
        .and_then(safe_display_account_name)
        .map(|s| localize_account_name_text(s, lang))
        .unwrap_or_default();
    let label = format_account_meter_label(name, &safe_label);
    let state = if failed {
        "failed"
    } else if quota_reset_passed(entry.resets_at.as_deref(), now) {
        "expired"
    } else {
        entry.state.as_str()
    };
    let remaining_percent = entry
        .remaining_percent
        .filter(|p| state == "available" && *p <= 100);
    let is_limited = remaining_percent == Some(0);
    let primary_window = remaining_percent.map(|p| {
        let window_id = entry.window_id.clone().unwrap_or_else(|| "account".into());
        StatusBarQuotaWindow {
            window_label: lang_format!(
                lang,
                "{} 남음",
                "{} left",
                quota_period_label(&window_id, lang)
            ),
            window_id,
            remaining_percent: Some(p),
            resets_at_short: entry
                .resets_at
                .as_deref()
                .and_then(|raw| quota_reset_label(raw, offset)),
            resets_countdown: entry
                .resets_at
                .as_deref()
                .and_then(|raw| quota_reset_countdown(raw, now, lang)),
            measured_at: None,
            is_limited,
            ..Default::default()
        }
    });
    StatusBarQuotaMeter {
        account_key: entry.account_id.clone(),
        provider_kind: entry.provider.clone(),
        label,
        remaining_percent,
        status_label: remaining_percent.is_none().then(|| {
            match state {
                "unmetered" => lang.text("한도 미적용", "No limit applies"),
                "expired" => lang.text("초기화 후 미확인", "Unknown after reset"),
                "stale" => lang.text("이전 관측값", "Earlier reading"),
                "failed" => lang.text("한도 조회 실패", "Limit lookup failed"),
                _ => lang.text("한도 미확인", "Limit unknown"),
            }
            .to_owned()
        }),
        is_limited,
        windows: primary_window.iter().cloned().collect(),
        primary_window,
        ..Default::default()
    }
}

fn window_reset(w: &RateLimitWindow, now: i64) -> bool {
    w.status.eq_ignore_ascii_case("expired") || quota_reset_passed(w.resets_at.as_deref(), now)
}

fn window_measured_at(
    w: &RateLimitWindow,
    now: i64,
    offset: Option<chrono::FixedOffset>,
    lang: NaraDisplayLang,
) -> Option<String> {
    w.used_percent?;
    quota_measured_at_label_at(w.used_percent_at.as_deref()?, now, offset, lang)
}

fn window_expired(w: &RateLimitWindow, now: i64) -> bool {
    w.stale || w.status.eq_ignore_ascii_case("stale") || window_reset(w, now)
}

fn insert_quota_window<'a>(
    windows: &mut Vec<&'a RateLimitWindow>,
    new: &'a RateLimitWindow,
    now: i64,
) {
    let period = quota_period_name(&new.window_id);
    if let Some(prev) = windows
        .iter_mut()
        .find(|w| quota_period_name(&w.window_id) == period)
    {
        let observed =
            |w: &RateLimitWindow| chrono::DateTime::parse_from_rfc3339(&w.observed_at).ok();
        let preference = observed(new)
            .cmp(&observed(prev))
            .then_with(|| window_expired(prev, now).cmp(&window_expired(new, now)))
            .then_with(|| prev.window_id.cmp(&new.window_id));
        if preference.is_ge() {
            *prev = new;
        }
    } else {
        windows.push(new);
    }
}

fn build_status_bar_window(
    w: &RateLimitWindow,
    now: i64,
    offset: Option<chrono::FixedOffset>,
    lang: NaraDisplayLang,
) -> StatusBarQuotaWindow {
    let (remaining_percent, state, tone) = quota_reading(
        if w.stale { "stale" } else { &w.status },
        w.used_percent,
        window_reset(w, now),
        80.0,
        lang,
    );
    let period = quota_period_label(&w.window_id, lang);
    let severity_label = match (remaining_percent, tone) {
        (None, _) => Some(state.to_string()),
        (Some(0), StatusTone::Failed) => Some(lang.text("없음", "None left").to_string()),
        (Some(_), StatusTone::Failed) => Some(state.to_string()),
        (Some(_), StatusTone::Needs) => Some(lang.text("적음", "Low").to_string()),
        _ => None,
    };
    StatusBarQuotaWindow {
        window_id: w.window_id.clone(),
        window_label: if remaining_percent.is_some() {
            lang_format!(lang, "{period} 남음", "{period} left")
        } else {
            period.to_string()
        },
        remaining_percent,
        resets_at_short: w
            .resets_at
            .as_deref()
            .and_then(|t| quota_reset_label(t, offset)),
        resets_countdown: w
            .resets_at
            .as_deref()
            .and_then(|t| quota_reset_countdown(t, now, lang)),
        measured_at: window_measured_at(w, now, offset, lang),
        severity_label,
        is_limited: tone == StatusTone::Failed,
        is_warning: tone == StatusTone::Needs,
    }
}

struct MeterAccount<'a> {
    id: &'a str,
    provider: &'a str,
    label: &'a str,
    auth_warning: bool,
}

fn build_account_meter(
    registry: &ProviderRegistry,
    account: MeterAccount<'_>,
    raw: &[&RateLimitWindow],
    now: i64,
    offset: Option<chrono::FixedOffset>,
    fallback: &str,
    lang: NaraDisplayLang,
) -> StatusBarQuotaMeter {
    let mut windows: Vec<_> = raw
        .iter()
        .filter(|w| !window_expired(w, now) || quota_period_name(&w.window_id).0 == 0)
        .map(|w| build_status_bar_window(w, now, offset, lang))
        .collect();
    windows.sort_by(|a, b| quota_period_name(&a.window_id).cmp(&quota_period_name(&b.window_id)));
    let primary_window = windows
        .iter()
        .max_by_key(|w| {
            (
                w.is_limited,
                w.is_warning,
                w.remaining_percent.map(std::cmp::Reverse),
            )
        })
        .cloned();
    let name = localized_provider_name(registry, account.provider, lang);
    let label = format_account_meter_label(&name, account.label);
    StatusBarQuotaMeter {
        account_key: account.id.to_string(),
        provider_kind: account.provider.to_string(),
        label,
        remaining_percent: primary_window.as_ref().and_then(|w| w.remaining_percent),
        status_label: (primary_window.is_none()
            || (fallback == lang.text("주간 한도 미확인", "Weekly limit unknown")
                && !windows
                    .iter()
                    .any(|w| quota_period_name(&w.window_id).0 == 0)))
        .then(|| fallback.to_string()),
        is_warning: primary_window
            .as_ref()
            .map_or(account.auth_warning, |w| w.is_warning),
        is_limited: primary_window.as_ref().is_some_and(|w| w.is_limited),
        primary_window,
        windows,
    }
}

#[cfg(test)]
fn account_quota_detail(raw: &[&RateLimitWindow], subscribed: bool, now: i64) -> String {
    account_quota_detail_with_mode(
        raw,
        subscribed,
        false,
        now,
        crate::ui_components::nara::NaraDisplayLang::Ko,
    )
}

pub(crate) fn account_quota_detail_with_mode(
    raw: &[&RateLimitWindow],
    subscribed: bool,
    manual_refresh_only: bool,
    now: i64,
    lang: NaraDisplayLang,
) -> String {
    let mut rows: Vec<_> = raw
        .iter()
        .map(|w| (quota_period_name(&w.window_id), *w))
        .collect();
    rows.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    if manual_refresh_only && rows.is_empty() {
        return lang
            .text(
                "자동 조회 안 함 · 새로고침을 눌러 사용량 확인",
                "Not checked automatically · select Refresh to check usage",
            )
            .to_string();
    }
    let mut parts = Vec::new();
    if subscribed && !manual_refresh_only && rows.first().is_none_or(|((rank, _), _)| *rank != 0) {
        parts.push(
            lang.text("주간 한도 미확인", "Weekly limit unknown")
                .to_string(),
        );
    }
    for (_, w) in rows {
        let period = quota_period_label(&w.window_id, lang);
        let (pct, state, tone) = quota_reading(
            if w.stale { "stale" } else { &w.status },
            w.used_percent,
            window_reset(w, now),
            80.0,
            lang,
        );
        let mut text = match pct {
            Some(pct) if tone == StatusTone::Failed && pct > 0 => {
                lang_format!(
                    lang,
                    "{period} {pct}% 남음 · {state}",
                    "{period} {pct}% left · {state}"
                )
            }
            Some(pct) => lang_format!(lang, "{period} {pct}% 남음", "{period} {pct}% left"),
            None => format!("{period} {state}"),
        };
        if let Some(reset) = w.resets_at.as_deref().and_then(|t| {
            quota_reset_countdown(t, now, lang).or_else(|| quota_reset_label(t, None))
        }) {
            let suffix = if reset.starts_with(lang.text("초기화까지 ", "Resets in ")) {
                reset
            } else {
                lang_format!(lang, "{reset} 초기화", "Resets {reset}")
            };
            text.push_str(&format!(" ({suffix})"));
        }
        if let Some(measured) = window_measured_at(w, now, None, lang) {
            text.push_str(&format!(" · {measured}"));
        }
        parts.push(text);
    }
    if parts.is_empty() {
        lang.text("한도 미확인", "Limit unknown").to_string()
    } else if manual_refresh_only {
        lang_format!(
            lang,
            "{} · 수동 새로고침 전용",
            "{} · manual refresh only",
            parts.join(" · ")
        )
    } else {
        parts.join(" · ")
    }
}

fn status_bar_auth_copy(state: AccountAuthState, lang: NaraDisplayLang) -> (&'static str, bool) {
    match state {
        AccountAuthState::NeedsLogin => (lang.text("로그아웃됨", "Signed out"), true),
        AccountAuthState::MissingKey => (lang.text("키 없음", "No key"), true),
        AccountAuthState::Error => (lang.text("오류", "Error"), true),
        AccountAuthState::NotConnected => (lang.text("연결 안 함", "Not connected"), false),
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

fn auth_state_badge(state: AccountAuthState, lang: NaraDisplayLang) -> (&'static str, StatusTone) {
    match state {
        AccountAuthState::Ready => (lang.text("준비됨", "Ready"), StatusTone::Done),
        AccountAuthState::NotConnected => {
            (lang.text("연결 안 함", "Not connected"), StatusTone::Idle)
        }
        AccountAuthState::NeedsLogin => (
            lang.text("로그인 필요", "Sign-in needed"),
            StatusTone::Needs,
        ),
        AccountAuthState::MissingKey => (lang.text("키 없음", "No key"), StatusTone::Needs),
        AccountAuthState::Expiring => (lang.text("만료 임박", "Expiring soon"), StatusTone::Needs),
        AccountAuthState::Error => (lang.text("오류", "Error"), StatusTone::Failed),
        AccountAuthState::Unknown => (lang.text("확인 필요", "Check needed"), StatusTone::Idle),
    }
}

fn auth_mode_text(mode: ProviderAccountAuthMode, lang: NaraDisplayLang) -> &'static str {
    match mode {
        ProviderAccountAuthMode::SubscriptionCli => lang.text("CLI 로그인", "CLI sign-in"),
        ProviderAccountAuthMode::ApiKey => lang.text("API 키", "API key"),
        ProviderAccountAuthMode::LocalNone => lang.text("로컬", "Local"),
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
    let lang = state.display_lang;
    let (action_bg, action_fg) = primary_action_style(palette, true);
    let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
    let is_filtering = !search_query.trim().is_empty();
    let selected_provider_key = (!is_filtering)
        .then(|| state.selected_provider_id.as_deref())
        .flatten()
        .map(|raw| state.registry.normalize_or_raw(raw).to_ascii_lowercase())
        .filter(|s| !s.is_empty());
    let filtered_accounts: Vec<(usize, &ProviderAccountWithStatus)> = state
        .filter_accounts(search_query)
        .into_iter()
        .filter(|(_, item)| {
            selected_provider_key.as_deref().is_none_or(|sel| {
                state
                    .registry
                    .normalize_or_raw(&item.account.provider_kind)
                    .eq_ignore_ascii_case(sel)
            })
        })
        .collect();
    let active_by_provider = state.active_account_ids_by_provider();
    let active_ids: HashSet<&str> = active_by_provider.values().map(String::as_str).collect();

    let mut accounts_card = render_raised_settings_card(palette).child(
        render_wrap_row_between_clamped()
            .gap(px(space::S3U))
            .child(
                div()
                    .min_w(px(dim::legacy::D160))
                    .max_w_full()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(space::legacy::PX3))
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T13_5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.text_primary))
                            .child(lang.text("프로바이더와 계정", "Providers and accounts")),
                    )
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T11_5))
                            .text_color(rgb(palette.text_tertiary))
                            .child(if state.host_kind == HostDeploymentKind::CloudVm {
                                lang.text(
                                    "클라우드 호스트에서는 API 키 계정을 우선 권장합니다.",
                                    "On a cloud host, API key accounts are recommended.",
                                )
                            } else {
                                lang.text(
                                    "계정마다 격리된 프로필 폴더와 별도 한도를 사용합니다.",
                                    "Each account uses its own isolated profile folder and limits.",
                                )
                            }),
                    ),
            )
            .child({
                let cb = on_action.clone();
                let setup_cb = on_action.clone();
                div()
                    .flex_shrink_0()
                    .max_w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(space::S2U))
                    .when(state.busy, |row| {
                        row.child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.text_tertiary))
                                .child(lang.text("동기화 중…", "Syncing…")),
                        )
                    })
                    .child(small_btn(
                        palette,
                        "settings-open-cli-setup",
                        lang.text("CLI 초기 설정", "CLI setup"),
                        move || setup_cb(ProviderSettingsAction::OpenSetup),
                    ))
                    .child(
                        div()
                            .id("settings-add-account-btn")
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .px(px(space::S3U))
                            .py(px(space::S1_5U))
                            .rounded(px(radius::MD))
                            .bg(action_bg)
                            .text_size(px(type_scale::legacy::T11_5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(action_fg)
                            .cursor_pointer()
                            .on_click(move |_, _, _| cb(ProviderSettingsAction::OpenAddAccount))
                            .child(lang.text("+ 계정 추가", "+ Add account")),
                    )
            }),
    );

    if let Some(err) = &state.error_message {
        accounts_card = accounts_card.child(
            div()
                .px(px(space::S2_5U))
                .py(px(space::legacy::PX7))
                .rounded(px(radius::MD))
                .bg(danger_bg)
                .border_1()
                .border_color(danger_border)
                .text_size(px(type_scale::XS2))
                .text_color(danger_fg)
                .child(err.clone()),
        );
    }

    if !state.accounts.is_empty() && (on_search.is_some() || is_filtering) {
        let count_text = if is_filtering {
            lang_format!(
                lang,
                "{}/{}개",
                "{}/{}",
                filtered_accounts.len(),
                state.accounts.len()
            )
        } else {
            lang_format!(lang, "{}개", "{}", state.accounts.len())
        };
        let search_click = on_search.clone();
        let mut search_bar = div()
            .id("provider-accounts-search-bar")
            .w_full()
            .min_w_0()
            .px(px(space::S2_5U))
            .py(px(space::legacy::PX7))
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
            .gap(px(space::S2U))
            .when_some(search_click, |el, cb| {
                el.cursor_text().on_click(move |_, _, _| {
                    cb(ProviderAccountSearchAction::FocusSearch);
                })
            })
            .child(
                div()
                    .min_w(px(dim::legacy::D160))
                    .flex_1()
                    .flex()
                    .items_center()
                    .gap(px(space::S1_5U))
                    .child(icon_svg(
                        IconName::Search,
                        13.0,
                        Hsla::from(rgb(palette.text_tertiary)),
                    ))
                    .child(
                        div()
                            .min_w(px(dim::legacy::D100))
                            .flex_1()
                            .truncate()
                            .text_size(px(type_scale::legacy::T11_5))
                            .text_color(rgb(if is_filtering {
                                palette.text_primary
                            } else {
                                palette.text_tertiary
                            }))
                            .child(if is_filtering {
                                search_query.to_string()
                            } else {
                                lang.text(
                                    "계정 이름, 프로바이더, 이메일 또는 상태 검색…",
                                    "Search by account name, provider, email, or status…",
                                )
                                .to_string()
                            }),
                    ),
            );

        let mut search_meta = div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(space::S1_5U))
            .child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .px(px(space::S1_5U))
                    .py(px(space::S0_5U))
                    .rounded(px(radius::PILL))
                    .bg(rgb(palette.s3))
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(palette.text_secondary))
                    .child(count_text),
            );

        if is_filtering && let Some(clear_cb) = on_search.clone() {
            search_meta = search_meta.child(small_btn(
                palette,
                "provider-accounts-search-clear",
                lang.text("초기화", "Reset"),
                move || clear_cb(ProviderAccountSearchAction::ClearQuery),
            ));
        }

        search_bar = search_bar.child(search_meta);
        accounts_card = accounts_card.child(search_bar);
    }

    if state.accounts.is_empty() {
        accounts_card = accounts_card.child(
            div()
                .text_size(px(type_scale::legacy::T11_5))
                .text_color(rgb(palette.text_tertiary))
                .child(lang.text(
                    "등록된 프로바이더 계정이 없습니다.",
                    "No provider accounts registered.",
                )),
        );
    } else if filtered_accounts.is_empty() {
        let mut empty_row = div()
            .w_full()
            .min_w_0()
            .p(px(space::S3U))
            .rounded(px(radius::LG))
            .bg(rgb(palette.s2))
            .border_1()
            .border_color(rgba(palette.line))
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(space::S2U))
            .child(
                div()
                    .min_w(px(dim::legacy::D160))
                    .flex_1()
                    .text_size(px(type_scale::legacy::T11_5))
                    .text_color(rgb(palette.text_tertiary))
                    .child(lang.text(
                        "검색 조건에 맞는 계정이 없습니다.",
                        "No accounts match your search.",
                    )),
            );
        if let Some(clear_cb) = on_search.clone() {
            empty_row = empty_row.child(small_btn(
                palette,
                "provider-accounts-search-empty-clear",
                lang.text("검색 초기화", "Clear search"),
                move || clear_cb(ProviderAccountSearchAction::ClearQuery),
            ));
        }
        accounts_card = accounts_card.child(empty_row);
    } else {
        let now = chrono::Utc::now().timestamp();
        let quota_windows = state.account_windows(now);
        for (visible_pos, (idx, item)) in filtered_accounts.into_iter().enumerate() {
            let acct = &item.account;
            let status = &item.status;
            let is_active_account = active_ids.contains(acct.id.as_str());
            let is_manual_only =
                is_manual_refresh_only_provider(&state.registry, &acct.provider_kind);
            let is_billing_inactive =
                is_billing_inactive_failure_class(status.failure_class.as_deref());
            let (badge_label, badge_tone) = if is_billing_inactive {
                (
                    lang.text(
                        BILLING_INACTIVE_BADGE_LABEL,
                        BILLING_INACTIVE_BADGE_LABEL_EN,
                    ),
                    StatusTone::Idle,
                )
            } else {
                auth_state_badge(status.auth_state, lang)
            };
            let windows =
                quota_windows.get(&(acct.provider_kind.as_str(), Cow::Borrowed(acct.id.as_str())));
            let quota_copy = account_quota_detail_with_mode(
                windows.map(Vec::as_slice).unwrap_or_default(),
                acct.auth_mode == ProviderAccountAuthMode::SubscriptionCli,
                is_manual_only,
                now,
                lang,
            );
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
                .p(px(space::S2_5U))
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
                .gap(px(space::S2_5U))
                .child(
                    div()
                        .min_w(px(dim::legacy::D180))
                        .max_w_full()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .gap(px(space::S1U))
                        .child(
                            div()
                                .w_full()
                                .min_w(px(crate::theme::nara_layout::ZERO_PX))
                                .flex()
                                .items_center()
                                .flex_wrap()
                                .gap(px(space::S1_5U))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(dim::legacy::D180))
                                        .max_w_full()
                                        .whitespace_normal()
                                        .text_size(px(type_scale::UI))
                                        .line_height(px(type_scale::legacy::LH_17_5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.text_primary))
                                        .child(localized_account_name_in_accounts(
                                            &state.registry,
                                            item,
                                            &state.accounts,
                                            lang,
                                        )),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .whitespace_nowrap()
                                        .px(px(space::S1_5U))
                                        .py(px(space::legacy::PX1_5))
                                        .rounded(px(radius::SM))
                                        .bg(rgb(palette.s3))
                                        .text_size(px(type_scale::XS3))
                                        .text_color(rgb(palette.text_secondary))
                                        .child(format!(
                                            "{} · {}",
                                            localized_provider_name(
                                                &state.registry,
                                                &acct.provider_kind,
                                                lang
                                            ),
                                            auth_mode_text(acct.auth_mode, lang)
                                        )),
                                )
                                .child(status_pill(palette, "●", badge_label, badge_tone))
                                .when(is_manual_only, |badges| {
                                    badges.child(status_pill(
                                        palette,
                                        "↻",
                                        lang.text("수동 새로고침", "Manual refresh"),
                                        StatusTone::Idle,
                                    ))
                                })
                                .when(is_active_account, |badges| {
                                    badges.child(status_pill(
                                        palette,
                                        "★",
                                        lang.text("사용 중", "In use"),
                                        StatusTone::Running,
                                    ))
                                }),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w(px(crate::theme::nara_layout::ZERO_PX))
                                .overflow_hidden()
                                .truncate()
                                .text_size(px(type_scale::legacy::T10_5))
                                .text_color(rgb(palette.text_tertiary))
                                .child(
                                    match acct
                                        .endpoint_url
                                        .as_deref()
                                        .map(str::trim)
                                        .filter(|s| {
                                            s.split_once("://").is_some_and(|(scheme, _)| {
                                                scheme.eq_ignore_ascii_case("http")
                                                    || scheme.eq_ignore_ascii_case("https")
                                            })
                                        })
                                        .map(desk_protocol::mcp::redact_mcp_url)
                                        .filter(|s| !s.is_empty() && !s.contains('@'))
                                    {
                                        Some(endpoint) => format!("{endpoint} · {quota_copy}"),
                                        None => quota_copy,
                                    },
                                ),
                        )
                        .when_some(
                            classify_account_recovery(
                                item,
                                &localized_provider_name(
                                    &state.registry,
                                    &acct.provider_kind,
                                    lang,
                                ),
                                &state
                                    .accounts
                                    .iter()
                                    .filter(|entry| {
                                        entry.account.provider_kind == acct.provider_kind
                                    })
                                    .collect::<Vec<_>>(),
                                state.is_account_auth_expired(&acct.id),
                                state.effective_owner_auto_rotate_for(&acct.provider_kind),
                                state.usable_account_count_for_provider(&acct.provider_kind),
                                lang,
                            ),
                            |col, guide| {
                                let tone_color = match guide.kind {
                                    ProviderAccountRecoveryKind::LoginExpired
                                    | ProviderAccountRecoveryKind::AccountMismatch
                                    | ProviderAccountRecoveryKind::DeviceRevoked
                                    | ProviderAccountRecoveryKind::PermissionDenied => {
                                        palette.failed
                                    }
                                    ProviderAccountRecoveryKind::LimitExhausted
                                    | ProviderAccountRecoveryKind::Transient
                                    | ProviderAccountRecoveryKind::UsageFailed => palette.needs,
                                    ProviderAccountRecoveryKind::BillingInactive
                                    | ProviderAccountRecoveryKind::Unsupported => palette.fg3,
                                };
                                col.child(
                                    div()
                                        .w_full()
                                        .min_w(px(space::S9U))
                                        .text_size(px(type_scale::XS2))
                                        .text_color(rgb(tone_color))
                                        .child(format!("{} · {}", guide.title, guide.detail)),
                                )
                            },
                        )
                        .when_some(
                            status
                                .error_message
                                .as_deref()
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(ToString::to_string),
                            |col, err_msg| {
                                let err_color = if is_billing_inactive {
                                    palette.fg3
                                } else {
                                    match status.auth_state {
                                        AccountAuthState::Error | AccountAuthState::MissingKey => {
                                            palette.failed
                                        }
                                        AccountAuthState::NeedsLogin
                                        | AccountAuthState::Expiring => palette.needs,
                                        AccountAuthState::Ready
                                        | AccountAuthState::NotConnected
                                        | AccountAuthState::Unknown => palette.text_tertiary,
                                    }
                                };
                                col.child(
                                    div()
                                        .w_full()
                                        .min_w(px(space::S9U))
                                        .text_size(px(type_scale::XS2))
                                        .text_color(rgb(err_color))
                                        .child(err_msg),
                                )
                            },
                        ),
                );

            let mut actions_row = div()
                .flex_shrink_0()
                .max_w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::S1_5U));
            if !is_filtering && let Some(reordered) = state.reorder_accounts_ids(idx, -1) {
                let cb = on_action.clone();
                actions_row =
                    actions_row.child(small_btn(palette, ("acct-up", idx), "↑", move || {
                        cb(ProviderSettingsAction::ReorderAccounts(reordered.clone()))
                    }));
            }
            if !is_filtering && let Some(reordered) = state.reorder_accounts_ids(idx, 1) {
                let cb = on_action.clone();
                actions_row =
                    actions_row.child(small_btn(palette, ("acct-down", idx), "↓", move || {
                        cb(ProviderSettingsAction::ReorderAccounts(reordered.clone()))
                    }));
            }
            if acct.auth_mode == ProviderAccountAuthMode::SubscriptionCli {
                let cb = on_action.clone();
                let id = acct.id.clone();
                let expired = state.is_account_auth_expired(&acct.id)
                    || status.verification_state == Some(AccountVerificationState::NeedsLogin)
                    || status.auth_state == AccountAuthState::NeedsLogin;
                let login_txt = if expired {
                    lang.text("다시 로그인", "Sign in again")
                } else {
                    lang.text("로그인", "Sign in")
                };
                actions_row = actions_row.child(small_btn(
                    palette,
                    ("acct-login", idx),
                    login_txt,
                    move || cb(ProviderSettingsAction::ShowLoginCommand(id.clone())),
                ));
                let logout_cb = on_action.clone();
                let logout_id = acct.id.clone();
                actions_row = actions_row.child(small_btn(
                    palette,
                    ("acct-logout", idx),
                    lang.text("로그아웃", "Sign out"),
                    move || {
                        logout_cb(ProviderSettingsAction::RequestAccountImpact {
                            account_id: logout_id.clone(),
                            mode: AccountImpactActionMode::Logout,
                        })
                    },
                ));
            }
            {
                let cb = on_action.clone();
                let id = acct.id.clone();
                let probing = state.probing_account_id.as_deref() == Some(acct.id.as_str());
                let probe_txt = match (is_manual_only, probing) {
                    (true, true) => lang.text("새로고침 중", "Refreshing"),
                    (true, false) => lang.text("새로고침", "Refresh"),
                    (false, true) => lang.text("확인 중", "Checking"),
                    (false, false) => lang.text("점검", "Check"),
                };
                actions_row = actions_row.child(small_btn(
                    palette,
                    ("acct-probe", idx),
                    probe_txt,
                    move || {
                        if !probing {
                            cb(ProviderSettingsAction::ProbeAccount(id.clone()));
                        }
                    },
                ));
            }
            {
                let cb = on_action.clone();
                let id = acct.id.clone();
                let next_enabled = !acct.enabled;
                let toggle_label = if acct.enabled {
                    lang.text("활성", "On")
                } else {
                    lang.text("비활성", "Off")
                };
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
            {
                let rename_cb = on_action.clone();
                let rename_id = acct.id.clone();
                actions_row = actions_row.child(small_btn(
                    palette,
                    ("acct-alias-rename", idx),
                    lang.text("별칭 바꾸기", "Change alias"),
                    move || {
                        rename_cb(ProviderSettingsAction::OpenRenameAlias {
                            account_id: rename_id.clone(),
                        })
                    },
                ));
            }
            if acct
                .display_alias
                .as_deref()
                .map(str::trim)
                .is_some_and(|alias| !alias.is_empty())
            {
                let reset_cb = on_action.clone();
                let reset_id = acct.id.clone();
                actions_row = actions_row.child(small_btn(
                    palette,
                    ("acct-alias-reset", idx),
                    lang.text("기본 이름으로", "Use default name"),
                    move || {
                        reset_cb(ProviderSettingsAction::RenameAccountAlias {
                            account_id: reset_id.clone(),
                            alias: None,
                        })
                    },
                ));
            }
            if state.multi_account_login_available
                && let Some(project_id) = state.active_project_id.clone()
                && acct.enabled
            {
                let norm_provider = state.registry.normalize_or_raw(&acct.provider_kind);
                let is_proj_default = state
                    .active_project_default_accounts
                    .get(&acct.provider_kind)
                    .or_else(|| state.active_project_default_accounts.get(&norm_provider))
                    .map(String::as_str)
                    == Some(acct.id.as_str());
                let def_cb = on_action.clone();
                let def_provider = acct.provider_kind.clone();
                let def_account = (!is_proj_default).then(|| acct.id.clone());
                let def_label = if is_proj_default {
                    lang.text("프로젝트 기본값 해제", "Clear project default")
                } else {
                    lang.text("프로젝트 기본값", "Project default")
                };
                actions_row = actions_row.child(small_btn(
                    palette,
                    ("acct-proj-default", idx),
                    def_label,
                    move || {
                        def_cb(ProviderSettingsAction::SetProjectDefaultAccount {
                            project_id: project_id.clone(),
                            provider_kind: def_provider.clone(),
                            account_id: def_account.clone(),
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
                    lang.text("연결 해제", "Disconnect"),
                    move || {
                        cb(ProviderSettingsAction::RequestAccountImpact {
                            account_id: id.clone(),
                            mode: AccountImpactActionMode::Disconnect,
                        })
                    },
                ));
            }

            row = row.child(actions_row);
            accounts_card = accounts_card.child(row);
        }
    }

    if let Some(impact_state) = &state.pending_impact {
        let cancel_cb = on_action.clone();
        let confirm_cb = on_action.clone();
        let mode = impact_state.mode;
        let target_id = impact_state.account_id.clone();
        let heading = match mode {
            AccountImpactActionMode::Logout => lang.text(
                "이 계정만 공식 로그아웃할까요?",
                "Sign out of only this account officially?",
            ),
            AccountImpactActionMode::Disconnect => lang.text(
                "이 앱에서 계정 연결을 해제할까요?",
                "Disconnect this account from the app?",
            ),
        };
        let mut impact_box = div()
            .id("account-impact-preview-box")
            .w_full()
            .p(px(space::S3U))
            .rounded(px(radius::LG))
            .bg(rgb(palette.s2))
            .border_1()
            .border_color(rgba(palette.line))
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .child(
                div()
                    .text_size(px(type_scale::UI))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.text_primary))
                    .child(heading),
            );
        if impact_state.loading {
            impact_box = impact_box
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.text_tertiary))
                        .child(lang.text(
                            "영향 범위를 확인하는 중입니다…",
                            "Checking what this affects…",
                        )),
                )
                .child(render_wrap_row_tight().child(small_btn(
                    palette,
                    "account-impact-cancel-loading",
                    lang.text("취소", "Cancel"),
                    move || cancel_cb(ProviderSettingsAction::DismissImpactDialog),
                )));
        } else if let Some(err) = &impact_state.error {
            impact_box = impact_box
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.failed))
                        .child(err.clone()),
                )
                .child(render_wrap_row_tight().child(small_btn(
                    palette,
                    "account-impact-cancel-error",
                    lang.text("취소", "Cancel"),
                    move || cancel_cb(ProviderSettingsAction::DismissImpactDialog),
                )));
        } else if let Some(impact) = &impact_state.impact {
            let projects_text = if impact.affected_projects.is_empty() {
                lang.text("없음 (0개)", "None (0)").to_string()
            } else {
                impact
                    .affected_projects
                    .iter()
                    .map(|p| p.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let jobs_text = if impact.affected_scheduled_jobs.is_empty() {
                lang.text("없음 (0개)", "None (0)").to_string()
            } else {
                impact
                    .affected_scheduled_jobs
                    .iter()
                    .map(|j| j.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let automations_text = if impact.affected_automations.is_empty() {
                lang.text("없음 (0개)", "None (0)").to_string()
            } else {
                impact
                    .affected_automations
                    .iter()
                    .map(|a| a.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let usage_text = match impact.preserved_records.usage_record_count {
                Some(count) => lang_format!(lang, "{count}건 보존", "{count} kept"),
                None if impact.preserved_records.usage_records_preserved => {
                    lang.text("보존됨", "Kept").to_string()
                }
                None => lang.text("기록 없음", "No records").to_string(),
            };
            let rows = [
                (
                    lang.text("영향받는 프로젝트", "Affected projects"),
                    projects_text,
                ),
                (lang.text("예약 작업", "Scheduled tasks"), jobs_text),
                (
                    lang.text("자동화 · 워크플로", "Automations and workflows"),
                    automations_text,
                ),
                (
                    lang.text("실행 중인 작업", "Running work"),
                    lang_format!(lang, "{}건", "{}", impact.blocking_work.running_turns),
                ),
                (
                    lang.text("승인 대기", "Waiting for approval"),
                    lang_format!(lang, "{}건", "{}", impact.blocking_work.pending_approvals),
                ),
                (
                    lang.text("보존되는 대화", "Chats kept"),
                    lang_format!(
                        lang,
                        "{}건 유지",
                        "{} kept",
                        impact.preserved_records.session_count
                    ),
                ),
                (
                    lang.text("보존되는 사용량 기록", "Usage records kept"),
                    usage_text,
                ),
            ];
            for (label, value) in rows {
                impact_box = impact_box.child(
                    render_wrap_row_between()
                        .child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.text_tertiary))
                                .child(label),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(palette.text_primary))
                                .child(value),
                        ),
                );
            }
            let busy = impact.blocking_work.running_turns > 0
                || impact.blocking_work.pending_approvals > 0;
            let unsupported = (mode == AccountImpactActionMode::Logout
                && !impact.capabilities.individual_logout_supported)
                || (mode == AccountImpactActionMode::Disconnect
                    && !impact.capabilities.disconnect_supported);
            if unsupported {
                let unsupported_msg = match mode {
                    AccountImpactActionMode::Logout => {
                        lang.text("이 서비스는 공식 개별 로그아웃을 지원하지 않습니다. 전체 로그아웃을 대신 실행하지 않습니다.", "This service doesn't support signing out of one account. It won't sign out of everything instead.")
                    }
                    AccountImpactActionMode::Disconnect => {
                        lang.text("이 계정은 앱 연결 해제를 지원하지 않습니다.", "This account doesn't support disconnecting from the app.")
                    }
                };
                impact_box = impact_box.child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.failed))
                        .child(unsupported_msg),
                );
            } else if busy {
                impact_box = impact_box.child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.needs))
                        .child(lang.text(
                            "실행 중인 작업이나 승인 대기가 끝난 뒤 다시 시도하세요.",
                            "Try again after running work and pending approvals finish.",
                        )),
                );
            }
            let submitting = impact_state.submitting;
            let mut btn_row = render_wrap_row_tight().child(small_btn(
                palette,
                "account-impact-cancel",
                lang.text("취소", "Cancel"),
                move || {
                    if !submitting {
                        cancel_cb(ProviderSettingsAction::DismissImpactDialog);
                    }
                },
            ));
            if !busy && !unsupported {
                let confirm_label = match (mode, submitting) {
                    (_, true) => lang.text("처리 중…", "Working…"),
                    (AccountImpactActionMode::Logout, false) => {
                        lang.text("이 계정 로그아웃", "Sign out of this account")
                    }
                    (AccountImpactActionMode::Disconnect, false) => {
                        lang.text("앱 연결 해제", "Disconnect from app")
                    }
                };
                let expected_impact = impact.clone();
                btn_row = btn_row.child(small_btn(
                    palette,
                    "account-impact-confirm",
                    confirm_label,
                    move || {
                        if submitting {
                            return;
                        }
                        match mode {
                            AccountImpactActionMode::Logout => {
                                confirm_cb(ProviderSettingsAction::ConfirmLogoutAccount {
                                    account_id: target_id.clone(),
                                    expected_impact: expected_impact.clone(),
                                })
                            }
                            AccountImpactActionMode::Disconnect => {
                                confirm_cb(ProviderSettingsAction::ConfirmDisconnectAccount {
                                    account_id: target_id.clone(),
                                    expected_impact: expected_impact.clone(),
                                })
                            }
                        }
                    },
                ));
            }
            impact_box = impact_box.child(btn_row);
        } else {
            impact_box = impact_box.child(small_btn(
                palette,
                "account-impact-close",
                lang.text("닫기", "Close"),
                move || cancel_cb(ProviderSettingsAction::DismissImpactDialog),
            ));
        }
        accounts_card = accounts_card.child(impact_box);
    }

    if let Some(cmd) = &state.login_command {
        let copy_cb = on_action.clone();
        let term_cb = on_action.clone();
        let probe_cb = on_action.clone();
        let close_cb = on_action.clone();
        let full_command = format_isolated_login_command(cmd);
        let copy_payload = full_command.clone();
        let term_cmd = cmd.clone();
        let recheck_account_id = cmd.account_id.clone();
        let env_entries = isolated_login_env_entries(cmd);
        let is_probing = state.probing_account_id.as_deref() == Some(cmd.account_id.as_str());

        let has_env = !env_entries.is_empty();
        let has_notice = state.login_command_notice.is_some();
        let mut login_box = div()
            .w_full()
            .p(px(space::S3U))
            .rounded(px(radius::MD))
            .bg(rgb(palette.sunk))
            .border_1()
            .border_color(rgba(palette.line2))
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .when_some(probe.clone(), |el, p| {
                el.on_children_prepainted(move |children, _, _| {
                    if let Ok(mut map) = p.lock() {
                        if let Some(first) = children.first().copied() {
                            map.insert("acct-login-box-first", first);
                        }
                        if let Some(cmd_b) = children.get(1).copied() {
                            map.insert("acct-login-box-cmd", cmd_b);
                        }
                        if has_env && let Some(env_b) = children.get(2).copied() {
                            map.insert("acct-login-env-row", env_b);
                        }
                        if has_notice
                            && let Some(notice_b) = children.get(2 + usize::from(has_env)).copied()
                        {
                            map.insert("acct-login-notice", notice_b);
                        }
                        if let Some(last) = children.last().copied() {
                            map.insert("acct-login-box-last", last);
                        }
                    }
                })
            })
            .child(
                render_wrap_row_between()
                    .when_some(probe.clone(), |el, p| {
                        el.on_children_prepainted(move |children, _, _| {
                            if let Ok(mut map) = p.lock() {
                                if let Some(b) = children.first().copied() {
                                    map.insert("acct-login-header-title", b);
                                }
                                if let Some(b) = children.get(1).copied() {
                                    map.insert("acct-login-header-actions", b);
                                }
                            }
                        })
                    })
                    .child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_size(px(type_scale::legacy::T11_5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.text_primary))
                            .child(lang.text(
                                "격리 프로필 로그인 명령",
                                "Isolated profile sign-in command",
                            )),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .max_w_full()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(space::S1_5U))
                            .child(small_btn(
                                palette,
                                "acct-login-copy",
                                lang.text("명령 복사", "Copy command"),
                                move || {
                                    copy_cb(ProviderSettingsAction::CopyLoginCommand(
                                        copy_payload.clone(),
                                    ))
                                },
                            ))
                            .child(small_btn(
                                palette,
                                "acct-login-terminal",
                                lang.text("터미널에서 열기", "Open in terminal"),
                                move || {
                                    term_cb(ProviderSettingsAction::OpenLoginCommandInTerminal(
                                        term_cmd.clone(),
                                    ))
                                },
                            ))
                            .child(small_btn(
                                palette,
                                "acct-login-recheck",
                                if is_probing {
                                    lang.text("확인 중…", "Checking…")
                                } else {
                                    lang.text("다시 확인", "Check again")
                                },
                                move || {
                                    if !is_probing {
                                        probe_cb(ProviderSettingsAction::ProbeAccount(
                                            recheck_account_id.clone(),
                                        ));
                                    }
                                },
                            ))
                            .child(small_btn(
                                palette,
                                "acct-login-close",
                                lang.text("닫기", "Close"),
                                move || close_cb(ProviderSettingsAction::DismissLoginCommand),
                            )),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .min_w(px(dim::legacy::D160))
                    .px(px(space::S2U))
                    .py(px(space::S1_5U))
                    .rounded(px(radius::SM))
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .font_family(crate::theme::MONO_FONT_FAMILY)
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg))
                    .child(full_command),
            );

        if !env_entries.is_empty() {
            let mut env_row = render_wrap_row_tight()
                .when_some(probe.clone(), |el, p| {
                    el.on_children_prepainted(move |children, _, _| {
                        const ENV_CHIP_KEYS: [&str; 4] = [
                            "acct-login-env-chip-0",
                            "acct-login-env-chip-1",
                            "acct-login-env-chip-2",
                            "acct-login-env-chip-3",
                        ];
                        if let Ok(mut map) = p.lock() {
                            if let Some(lbl) = children.first().copied() {
                                map.insert("acct-login-env-label", lbl);
                            }
                            for (i, chip) in children
                                .iter()
                                .skip(1)
                                .take(ENV_CHIP_KEYS.len())
                                .enumerate()
                            {
                                map.insert(ENV_CHIP_KEYS[i], *chip);
                            }
                        }
                    })
                })
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_size(px(type_scale::legacy::T10_5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.text_tertiary))
                        .child(lang.text("격리 환경 변수", "Isolated environment variables")),
                );
            for (key, value) in env_entries {
                let text = match value {
                    Some(v) => format!("{key}={v}"),
                    None => key,
                };
                env_row = env_row.child(
                    div()
                        .flex_shrink_0()
                        .max_w_full()
                        .px(px(space::S1_5U))
                        .py(px(space::S0_5U))
                        .rounded(px(radius::SM))
                        .bg(rgb(palette.s2))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .font_family(crate::theme::MONO_FONT_FAMILY)
                        .text_size(px(type_scale::XS3))
                        .text_color(rgb(palette.text_secondary))
                        .child(text),
                );
            }
            login_box = login_box.child(env_row);
        }

        if let Some(notice) = &state.login_command_notice {
            let (fg, bg, border) = palette.badge_colors(StatusTone::Running);
            login_box = login_box.child(
                div()
                    .w_full()
                    .px(px(space::S2U))
                    .py(px(space::legacy::PX5))
                    .rounded(px(radius::SM))
                    .bg(bg)
                    .border_1()
                    .border_color(border)
                    .text_size(px(type_scale::legacy::T10_5))
                    .text_color(fg)
                    .child(notice.clone()),
            );
        }

        accounts_card = accounts_card.child(
            div()
                .w_full()
                .when_some(probe.clone(), |el, p| {
                    el.on_children_prepainted(move |children, _, _| {
                        if let Ok(mut map) = p.lock()
                            && let Some(b) = children.first().copied()
                        {
                            map.insert("acct-login-box-outer", b);
                        }
                    })
                })
                .child(login_box),
        );
    }

    let accounts_card = accounts_card.when_some(probe.clone(), |card, probe| {
        card.on_children_prepainted(move |children, _, _| {
            if let Ok(mut map) = probe.lock() {
                if let Some(first) = children.first().copied() {
                    map.insert("accounts-card-first", first);
                }
                if let Some(last) = children.last().copied() {
                    map.insert("accounts-card-last", last);
                }
            }
        })
    });

    let mut providers_card = div()
        .w_full()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .pt(px(crate::theme::SHELL_METRICS.settings.section_inset()))
        .child(crate::ui_components::render_settings_section(
            lang.text("설치된 프로바이더", "Installed providers"),
            palette,
        ));

    let provider_rows_all = state.provider_toggle_rows();
    let provider_rows_visible: Vec<ProviderToggleRow> = provider_rows_all
        .iter()
        .filter(|item| {
            selected_provider_key.as_deref().is_none_or(|sel| {
                state
                    .registry
                    .normalize_or_raw(&item.id)
                    .eq_ignore_ascii_case(sel)
            })
        })
        .cloned()
        .collect();

    for (idx, item) in provider_rows_visible.into_iter().enumerate() {
        let availability = provider_toggle_availability_label(&item, lang);
        let cli_status = visible_provider_cli_update(state, &item.id);
        let base_hint = if item.model_count > 0 {
            lang_format!(
                lang,
                "모델 {}개 · {availability}",
                "{} models · {availability}",
                item.model_count
            )
        } else if cli_status.is_some() {
            format!("CLI · {availability}")
        } else {
            availability.to_owned()
        };
        let meta_parts = state.provider_catalog_meta_parts(&item.id);
        let hint = if meta_parts.is_empty() {
            base_hint
        } else {
            format!("{base_hint} · {}", meta_parts.join(" · "))
        };
        let title = div()
            .flex()
            .items_center()
            .gap(px(space::S1_5U))
            .child(crate::icons::provider_mark(
                &item.id,
                crate::theme::component_size::ICON_MD,
            ))
            .child(item.display_name.clone());
        let mut row = crate::ui_components::render_settings_detail_with_title(title, hint, palette)
            .id(("provider-toggle-row", idx))
            .min_w_0();
        if !item.is_disabled && item.needs_login {
            let cb = on_action.clone();
            let account_id = item.reauth_account_id.clone();
            row = row.child(small_btn(
                palette,
                ("provider-relogin-btn", idx),
                lang.text("다시 로그인", "Sign in again"),
                move || {
                    if let Some(ref acct_id) = account_id {
                        cb(ProviderSettingsAction::ShowLoginCommand(acct_id.clone()));
                    } else {
                        cb(ProviderSettingsAction::OpenSetup);
                    }
                },
            ));
        }
        let inline_update = cli_status.filter(|status| {
            state.server_connected
                && !state.show_accounts()
                && state.provider_supports_cli_lookup(&item.id)
                && status.state == ProviderCliUpdateState::Idle
                && status.last_update.is_none()
                && !status.af_reinstall_needed
                && !state.cli_update_errors.contains_key(&item.id)
                && !state.cli_auto_update_errors.contains_key(&item.id)
                && !state.cli_reinstall_errors.contains_key(&item.id)
                && status.current_version.is_some()
                && status.latest_version.is_some()
        });
        if let Some(status) = inline_update {
            let cb = on_action.clone();
            let pid = item.id.clone();
            let confirm_pending = state.cli_update_pending_confirm.as_deref() == Some(&item.id);
            if confirm_pending {
                let cb_cancel = on_action.clone();
                let cb_confirm = on_action.clone();
                let pid_confirm = item.id.clone();
                let exec_note = status
                    .executable_path
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .map(|p| format!(" · {p}"))
                    .unwrap_or_default();
                row = row
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .text_size(px(type_scale::XS3))
                            .text_color(rgb(palette.text_secondary))
                            .child(lang_format!(
                                lang,
                                "{} → {} · 같은 CLI의 모든 계정에 영향{}",
                                "{} → {} · affects all accounts using this CLI{}",
                                status.current_version.as_deref().unwrap_or("?"),
                                status.latest_version.as_deref().unwrap_or("?"),
                                exec_note
                            )),
                    )
                    .child(
                        crate::ui_components::render_secondary_button(
                            ("provider-cli-inline-cancel", idx),
                            lang.text("취소", "Cancel"),
                            palette,
                        )
                        .on_click(move |_, _, _| {
                            cb_cancel(ProviderSettingsAction::CancelProviderCliUpdateConfirm);
                        }),
                    )
                    .child(
                        crate::ui_components::render_secondary_button(
                            ("provider-cli-inline-confirm", idx),
                            lang.text("업데이트 실행", "Run update"),
                            palette,
                        )
                        .on_click(move |_, _, _| {
                            cb_confirm(ProviderSettingsAction::TriggerProviderCliUpdate(
                                pid_confirm.clone(),
                            ));
                        }),
                    );
            } else {
                row = row.child(
                    crate::ui_components::render_secondary_button(
                        ("provider-cli-update-btn", idx),
                        lang.text("CLI 업데이트", "CLI update"),
                        palette,
                    )
                    .tab_index(0)
                    .focus(|style| style.border_color(palette.active_border()))
                    .tooltip(crate::ui_components::build_room_hint_tooltip(
                        lang_format!(
                            lang,
                            "현재 {} · 최신 {} · 클릭 시 영향 확인",
                            "Current {} · Latest {} · confirm impact next",
                            status.current_version.as_deref().unwrap_or_default(),
                            status.latest_version.as_deref().unwrap_or_default()
                        ),
                        palette,
                    ))
                    .on_click(move |_, _, _| {
                        cb(ProviderSettingsAction::RequestProviderCliUpdateConfirm(
                            pid.clone(),
                        ))
                    }),
                );
            }
        }
        if item.can_toggle {
            let cb = on_action.clone();
            let pid = item.id.clone();
            let next_enabled = item.is_disabled;
            row = row.child(
                crate::ui_components::render_settings_switch(
                    ("provider-toggle-btn", idx),
                    &lang_format!(
                        lang,
                        "{} · 새 작업과 자동 선택에 사용",
                        "{} · use for new work and automatic choice",
                        item.display_name
                    ),
                    !item.is_disabled,
                    palette,
                    lang,
                )
                .on_click(move |_, _, _| {
                    cb(ProviderSettingsAction::ToggleProviderEnabled {
                        id: pid.clone(),
                        enabled: next_enabled,
                    });
                }),
            );
        }
        providers_card = providers_card.child(row);
        if state.should_show_no_usable_accounts_danger(&item.id) {
            providers_card = providers_card.child(
                div()
                    .id(("provider-no-usable-accounts", idx))
                    .w_full()
                    .px(px(space::S2_5U))
                    .py(px(space::legacy::PX5))
                    .rounded(px(radius::MD))
                    .bg(danger_bg)
                    .border_1()
                    .border_color(danger_border)
                    .text_size(px(type_scale::XS2))
                    .text_color(danger_fg)
                    .child(lang.text(NO_USABLE_ACCOUNTS_LABEL, NO_USABLE_ACCOUNTS_LABEL_EN)),
            );
        }
        let rotate_support = state.owner_auto_rotate_support(&item.id);
        let owner_rotate_enabled = state.effective_owner_auto_rotate_for(&item.id);
        let proactive_pct = state.proactive_switch_remaining_pct_for(&item.id);
        let rotate_cb = on_action.clone();
        let rotate_pid = item.id.clone();
        let mut rotation_box = div()
            .id(("provider-owner-rotate-panel", idx))
            .w_full()
            .px(px(space::S2_5U))
            .py(px(space::S2U))
            .rounded(px(radius::MD))
            .bg(rgb(palette.s2))
            .border_1()
            .border_color(rgba(palette.line))
            .flex()
            .flex_col()
            .gap(px(space::S1_5U))
            .child(
                render_wrap_row_between()
                    .child(
                        div()
                            .min_w(px(dim::legacy::D160))
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(space::S0_5U))
                            .child(
                                div()
                                    .text_size(px(type_scale::XS2))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.fg))
                                    .child(lang.text(
                                        "한도에 따라 자동 전환",
                                        "Switch automatically on limit",
                                    )),
                            )
                            .child(
                                div()
                                    .id(("provider-owner-rotate-terms", idx))
                                    .text_size(px(type_scale::XS3))
                                    .text_color(rgb(palette.fg3))
                                    .child(match rotate_support {
                                        OwnerAutoRotateSupport::Supported => lang.text(
                                            OWNER_AUTO_ROTATE_TERMS_NOTICE,
                                            OWNER_AUTO_ROTATE_TERMS_NOTICE_EN,
                                        ),
                                        OwnerAutoRotateSupport::DisabledByKillSwitch => lang.text(
                                            OWNER_AUTO_ROTATE_DISABLED_BY_B_OFF,
                                            OWNER_AUTO_ROTATE_DISABLED_BY_B_OFF_EN,
                                        ),
                                        OwnerAutoRotateSupport::Unsupported => lang.text(
                                            OWNER_AUTO_ROTATE_UNSUPPORTED_PROVIDER,
                                            OWNER_AUTO_ROTATE_UNSUPPORTED_PROVIDER_EN,
                                        ),
                                    }),
                            ),
                    )
                    .when(rotate_support == OwnerAutoRotateSupport::Supported, |row| {
                        row.child(
                            crate::ui_components::render_settings_switch(
                                ("provider-owner-rotate-toggle", idx),
                                &lang_format!(
                                    lang,
                                    "{} · 한도에 따라 자동 전환",
                                    "{} · switch automatically on limit",
                                    item.display_name
                                ),
                                owner_rotate_enabled,
                                palette,
                                lang,
                            )
                            .on_click(move |_, _, _| {
                                rotate_cb(ProviderSettingsAction::SetOwnerAutoRotate {
                                    provider_id: rotate_pid.clone(),
                                    enabled: !owner_rotate_enabled,
                                });
                            }),
                        )
                    }),
            );
        if rotate_support == OwnerAutoRotateSupport::Supported && owner_rotate_enabled {
            let mut preset_row = render_wrap_row_tight().child(
                div()
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(palette.fg3))
                    .child(lang.text("전환 시점", "When to switch")),
            );
            for &preset in PROACTIVE_SWITCH_PRESET_PCTS {
                let selected = proactive_pct == preset;
                let preset_id = match preset {
                    None => "provider-owner-rotate-pct-0",
                    Some(10) => "provider-owner-rotate-pct-10",
                    Some(15) => "provider-owner-rotate-pct-15",
                    Some(20) => "provider-owner-rotate-pct-20",
                    Some(_) => "provider-owner-rotate-pct-other",
                };
                let label = match preset {
                    None => lang.text("0% 도달 시", "When 0% is reached").to_string(),
                    Some(v) => lang_format!(lang, "{v}% 남음", "{v}% left"),
                };
                let pct_cb = on_action.clone();
                let pct_pid = item.id.clone();
                preset_row = preset_row.child(
                    div()
                        .id((preset_id, idx))
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px(px(space::S2U))
                        .py(px(space::S0_5U))
                        .rounded(px(radius::PILL))
                        .bg(if selected {
                            palette.tint_bg(palette.running)
                        } else {
                            rgb(palette.s3).into()
                        })
                        .border_1()
                        .border_color(if selected {
                            palette.tint_border(palette.running)
                        } else {
                            rgba(palette.line)
                        })
                        .text_size(px(type_scale::XS3))
                        .font_weight(if selected {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(rgb(if selected { palette.fg } else { palette.fg2 }))
                        .cursor_pointer()
                        .on_click(move |_, _, _| {
                            pct_cb(ProviderSettingsAction::SetProactiveSwitchRemainingPct {
                                provider_id: pct_pid.clone(),
                                pct: preset,
                            });
                        })
                        .child(label),
                );
            }
            rotation_box = rotation_box.child(preset_row);
        }
        providers_card = providers_card.child(rotation_box);
        if let Some(cli_status) = cli_status.filter(|_| inline_update.is_none()) {
            providers_card = providers_card.child(
                crate::provider_cli_update_view::render_provider_cli_update_row(
                    idx,
                    &item.id,
                    None,
                    cli_status,
                    state,
                    palette,
                    on_action.clone(),
                ),
            );
        } else if cli_status.is_none()
            && state.cli_update_available
            && let Some(err) = state.cli_update_errors.get(&item.id)
        {
            providers_card = providers_card.child(
                crate::provider_cli_update_view::render_provider_cli_update_error_row(
                    idx,
                    &item.id,
                    None,
                    err,
                    state,
                    palette,
                    on_action.clone(),
                ),
            );
        }
    }

    let tab_accounts_cb = on_action.clone();
    let tab_updates_cb = on_action.clone();
    let tab_bar = render_wrap_row_tight()
        .child(small_btn(
            palette,
            "provider-tab-accounts",
            if state.active_tab == ProviderSettingsTab::Accounts {
                lang.text("✓ 연결 계정", "✓ Connected accounts")
            } else {
                lang.text("연결 계정", "Connected accounts")
            },
            move || {
                tab_accounts_cb(ProviderSettingsAction::SelectTab(
                    ProviderSettingsTab::Accounts,
                ))
            },
        ))
        .child(small_btn(
            palette,
            "provider-tab-cli-updates",
            if state.active_tab == ProviderSettingsTab::CliUpdates {
                lang.text("✓ CLI 업데이트", "✓ CLI updates")
            } else {
                lang.text("CLI 업데이트", "CLI updates")
            },
            move || {
                tab_updates_cb(ProviderSettingsAction::SelectTab(
                    ProviderSettingsTab::CliUpdates,
                ))
            },
        ));

    let cli_updates_tab = crate::provider_cli_update_view::render_cli_updates_panel(
        state,
        palette,
        on_action.clone(),
    );

    let mut provider_rail = div()
        .id("provider-accounts-rail")
        .w(px(dim::legacy::D200))
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap(px(space::S1U));
    {
        let all_selected = selected_provider_key.is_none();
        let all_cb = on_action.clone();
        provider_rail = provider_rail.child(
            div()
                .id("provider-rail-all")
                .w_full()
                .px(px(space::S2_5U))
                .py(px(space::S2U))
                .rounded(px(radius::MD))
                .cursor_pointer()
                .bg(if all_selected {
                    rgba(palette.sel)
                } else {
                    crate::theme::transparent()
                })
                .hover(|s| s.bg(rgba(palette.hov)))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .on_click(move |_, _, _| all_cb(ProviderSettingsAction::SelectProvider(None)))
                .child(
                    div()
                        .text_size(px(type_scale::UI))
                        .font_weight(if all_selected {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(rgb(palette.fg))
                        .child(lang.text("전체 프로바이더", "All providers")),
                )
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .child(lang_format!(lang, "{}개", "{}", state.accounts.len())),
                ),
        );
    }
    for (idx, item) in provider_rows_all.iter().enumerate() {
        let norm_id = state
            .registry
            .normalize_or_raw(&item.id)
            .to_ascii_lowercase();
        let is_selected = selected_provider_key.as_deref() == Some(norm_id.as_str());
        let acct_count = state
            .accounts
            .iter()
            .filter(|entry| {
                state
                    .registry
                    .normalize_or_raw(&entry.account.provider_kind)
                    .eq_ignore_ascii_case(&norm_id)
            })
            .count();
        let version_label = state
            .cli_updates
            .get(&item.id)
            .and_then(|s| s.current_version.as_deref())
            .map(|v| {
                if v.starts_with('v') {
                    v.to_string()
                } else {
                    format!("v{v}")
                }
            });
        let select_cb = on_action.clone();
        let select_id = item.id.clone();
        provider_rail = provider_rail.child(
            div()
                .id(("provider-rail-item", idx))
                .w_full()
                .px(px(space::S2_5U))
                .py(px(space::S2U))
                .rounded(px(radius::MD))
                .cursor_pointer()
                .bg(if is_selected {
                    rgba(palette.sel)
                } else {
                    crate::theme::transparent()
                })
                .hover(|s| s.bg(rgba(palette.hov)))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .on_click(move |_, _, _| {
                    select_cb(ProviderSettingsAction::SelectProvider(Some(
                        select_id.clone(),
                    )))
                })
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .flex()
                        .items_center()
                        .gap(px(space::S2U))
                        .child(crate::icons::provider_mark(
                            &item.id,
                            crate::theme::component_size::ICON_MD,
                        ))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(type_scale::UI))
                                        .font_weight(if is_selected {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::MEDIUM
                                        })
                                        .text_color(rgb(palette.fg))
                                        .child(item.display_name.clone()),
                                )
                                .when_some(version_label, |col, ver| {
                                    col.child(
                                        div()
                                            .truncate()
                                            .text_size(px(type_scale::XS3))
                                            .text_color(rgb(palette.fg4))
                                            .child(ver),
                                    )
                                }),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(space::S1U))
                        .child(div().size(px(space::S1_5U)).rounded_full().bg(rgb(
                            if item.is_disabled {
                                palette.fg4
                            } else if item.needs_login {
                                palette.needs
                            } else {
                                palette.done
                            },
                        )))
                        .child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg3))
                                .child(lang_format!(lang, "{acct_count}개", "{acct_count}")),
                        ),
                ),
        );
    }
    let add_provider_cb = on_action;
    provider_rail = provider_rail.child(
        div()
            .id("provider-rail-add")
            .mt(px(space::S2U))
            .w_full()
            .px(px(space::S2_5U))
            .py(px(space::S1_5U))
            .rounded(px(radius::MD))
            .cursor_pointer()
            .hover(|s| s.bg(rgba(palette.hov)))
            .flex()
            .items_center()
            .gap(px(space::S1_5U))
            .text_size(px(type_scale::UI))
            .text_color(rgb(palette.fg2))
            .on_click(move |_, _, _| add_provider_cb(ProviderSettingsAction::OpenSetup))
            .child("+")
            .child(lang.text("프로바이더 추가", "Add provider")),
    );

    let accounts_detail_col = div()
        .min_w(px(dim::legacy::D260))
        .flex_1()
        .flex()
        .flex_col()
        .gap(px(space::S3_5U))
        .when(state.show_accounts(), |d| d.child(accounts_card))
        .child(providers_card);

    let accounts_split = if provider_rows_all.len() > 1 {
        div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_start()
            .gap(px(space::S4U))
            .child(provider_rail)
            .child(accounts_detail_col)
    } else {
        accounts_detail_col
    };

    div()
        .w_full()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap(px(space::S3_5U))
        .child(tab_bar)
        .when(state.active_tab == ProviderSettingsTab::CliUpdates, |d| {
            d.child(cli_updates_tab)
        })
        .when(state.active_tab == ProviderSettingsTab::Accounts, |d| {
            d.child(accounts_split)
        })
}

pub fn visible_provider_cli_update<'a>(
    state: &'a ProviderAccountsViewState,
    provider_id: &str,
) -> Option<&'a ProviderCliUpdateStatus> {
    if !state.cli_update_available {
        return None;
    }
    let status = state.cli_updates.get(provider_id)?;
    if !status.installed {
        return None;
    }
    Some(status)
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
        .px(px(space::S2U))
        .py(px(space::S1U))
        .rounded(px(radius::SM))
        .bg(rgb(palette.s3))
        .hover(|s| s.bg(rgb(palette.s1)))
        .border_1()
        .border_color(rgba(palette.line2))
        .text_size(px(type_scale::legacy::T10_5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(palette.text_primary))
        .cursor_pointer()
        .on_click(move |_, _, _| on_click())
        .child(label.to_string())
}

#[cfg(test)]
mod tests {
    use desk_protocol::{
        AccountQuotaSnapshot, HostCompatibility, ProfileIsolation, ProviderAccount,
        ProviderAccountStatus,
    };
    use serde_json::json;

    use super::*;
    use crate::ui_components::nara::has_hangul;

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
                default_display_number: None,
                display_alias: None,
                auth_generation: None,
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
                verification_state: None,
                isolation_status: None,
                identity_source: None,
                identity_subject: None,
                identity_org: None,
                auth_generation: None,
                failure_class: None,
                usage: None,
            },
        }
    }

    fn sample_accounts_test_registry() -> ProviderRegistry {
        let make =
            |id: &str, display_name: &str, aliases: &[&str]| desk_protocol::ProviderDescriptorDto {
                id: id.to_string(),
                display_name: display_name.to_string(),
                aliases: aliases.iter().map(|s| (*s).to_string()).collect(),
                enabled: true,
                setup_label: display_name.to_string(),
                setup_subtitle: String::new(),
                login_command: None,
                login_deferred_to_session: false,
                manual_refresh_only: false,
                model_refresh: desk_protocol::ModelRefreshDto::Background,
                capabilities: desk_protocol::ProviderCapabilitiesDto::default(),
                cli_sync_supported: false,
                cli_sync_path: None,
                config_root: None,
                ..Default::default()
            };
        ProviderRegistry::new(vec![
            make("claude", "Claude", &["claude-code"]),
            make("codex", "Codex", &[]),
            make("agy", "Antigravity", &["antigravity"]),
            make("gemini", "Gemini", &[]),
        ])
    }

    #[test]
    fn subscription_rail_retains_connected_accounts_missing_from_summary_without_guessing_usage() {
        let mut state = ProviderAccountsViewState {
            registry: sample_accounts_test_registry(),
            accounts: vec![
                mk_acct("work", "claude", "업무", AccountAuthState::Ready, true),
                mk_acct(
                    "other",
                    "claude",
                    "다른 계정",
                    AccountAuthState::Ready,
                    true,
                ),
                mk_acct("default:agy", "agy", "", AccountAuthState::Expiring, true),
                mk_acct("disabled", "codex", "", AccountAuthState::Ready, false),
                mk_acct("unverified", "codex", "", AccountAuthState::Unknown, true),
            ],
            ..Default::default()
        };
        let limits = serde_json::from_value(json!({
            "windows":[{"provider":"claude","accountId":"work","windowId":"weekly","observedAt":"2026-12-17T00:00:00Z","status":"ok","usedPercent":74}],
            "summary":{"refreshAfterSeconds":60,"entries":[
                {"provider":"claude","accountId":"other","displayName":"Claude","source":"account","state":"available","remainingPercent":42,"windowId":"weekly"}
            ]}
        })).unwrap();
        state.apply_limits(Ok(limits), Instant::now());
        let mut meters = state.status_bar_meters();
        let groups =
            crate::subscription_rail::groups(&state, &mut meters, Some(("claude", "work")));
        assert!(meters.is_empty());
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].accounts.len(), 2);
        let work = &groups[0].accounts[0];
        assert_eq!(work.account_key, "work");
        assert_eq!(work.status_label.as_deref(), Some("한도 미확인"));
        assert!(work.windows.is_empty());
        assert!(groups[0].display_window(&state).is_none());
        assert_eq!(groups[0].accounts[1].remaining_percent, Some(42));
        assert_eq!(groups[1].accounts[0].account_key, "default:agy");
        state.apply_limits(Err("offline".into()), Instant::now());
        let failed_meters = state.status_bar_meters();
        assert_eq!(failed_meters.len(), 3);
        assert!(
            failed_meters
                .iter()
                .all(|m| m.status_label.as_deref() == Some("한도 조회 실패")
                    && m.remaining_percent.is_none())
        );
        state.accounts.clear();
        state.apply_limits(
            Ok(
                serde_json::from_value(json!({"summary":{"refreshAfterSeconds":60,"entries":[]}}))
                    .unwrap(),
            ),
            Instant::now(),
        );
        assert!(state.status_bar_meters().is_empty());
    }

    #[test]
    fn subscription_rail_separates_same_id_across_providers() {
        let mut state = ProviderAccountsViewState {
            registry: sample_accounts_test_registry(),
            accounts: vec![
                mk_acct("work", "claude", "업무", AccountAuthState::Ready, true),
                mk_acct("work", "codex", "개발", AccountAuthState::Ready, true),
            ],
            ..Default::default()
        };
        let limits = serde_json::from_value(json!({
            "summary":{"refreshAfterSeconds":60,"entries":[
                {"provider":"codex","accountId":"work","displayName":"Codex","source":"account","state":"available","remainingPercent":42,"windowId":"weekly"}
            ]}
        })).unwrap();
        state.apply_limits(Ok(limits), Instant::now());
        let mut meters = state.status_bar_meters();
        let groups =
            crate::subscription_rail::groups(&state, &mut meters, Some(("claude", "work")));
        assert!(meters.is_empty());
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].accounts[0].provider_kind, "claude");
        assert_eq!(groups[0].accounts[0].remaining_percent, None);
        assert_eq!(groups[1].accounts[0].provider_kind, "codex");
        assert_eq!(groups[1].accounts[0].remaining_percent, Some(42));
    }

    #[test]
    fn subscription_rail_distinguishes_empty_unverified_disconnected_and_failed() {
        let mut state = ProviderAccountsViewState::default();
        assert_eq!(state.empty_subscription_label(), "구독 미확인");
        let response = |entries: Value| {
            serde_json::from_value(json!({"summary":{"refreshAfterSeconds":60,"entries":entries}}))
                .unwrap()
        };
        state.apply_limits(Ok(response(json!([]))), Instant::now());
        assert_eq!(state.empty_subscription_label(), "구독 미확인");
        state.account_list_loaded = Some(true);
        assert_eq!(state.empty_subscription_label(), "등록 구독 없음");
        state.accounts.push(mk_acct(
            "test",
            "agy",
            "업무",
            AccountAuthState::Unknown,
            true,
        ));
        assert_eq!(state.empty_subscription_label(), "구독 미확인");
        state.accounts[0].status.auth_state = AccountAuthState::Error;
        assert_eq!(state.empty_subscription_label(), "조회 실패");
        state.accounts[0].status.auth_state = AccountAuthState::NotConnected;
        assert_eq!(state.empty_subscription_label(), "구독 미연결");
        state.apply_limits(Ok(response(json!([{"provider":"agy","accountId":"test","displayName":"Antigravity","source":"account","state":"available","remainingPercent":52}]))), Instant::now());
        let meters = state.status_bar_meters();
        assert_eq!(meters.len(), 1);
        assert_eq!(meters[0].status_label.as_deref(), Some("구독 미연결"));
        assert!(meters[0].windows.is_empty());
        assert_eq!(meters[0].remaining_percent, None);
        state.accounts[0].account.enabled = false;
        assert!(state.status_bar_meters().is_empty());
        state.account_list_loaded = Some(false);
        assert_eq!(state.empty_subscription_label(), "조회 실패");
        state.account_list_loaded = Some(true);
        state.apply_limits(Err("offline".into()), Instant::now());
        assert_eq!(state.empty_subscription_label(), "조회 실패");
    }

    #[test]
    fn english_status_bar_meters_carry_no_korean_labels() {
        let mut state = ProviderAccountsViewState {
            display_lang: NaraDisplayLang::En,
            ..Default::default()
        };
        let limits = serde_json::from_value(json!({
            "windows": [
                {"provider":"future","accountId":"metered","windowId":"5h","observedAt":"2026-12-17T00:00:00Z","status":"ok","usedPercent":95,"resetsAt":"2026-12-17T03:00:00Z"}
            ],
            "summary":{"refreshAfterSeconds": 90, "entries":[
                {"provider":"future","accountId":"metered","displayName":"Future Tool","source":"account","state":"available","remainingPercent":5,"windowId":"5h"},
                {"provider":"future","accountId":"unknown","displayName":"Future Tool","source":"account","state":"unknown"},
                {"provider":"future","accountId":"failed","displayName":"Future Tool","source":"account","state":"failed"}
            ]}
        }))
        .unwrap();
        state.apply_limits(Ok(limits), Instant::now());
        let meters = state.status_bar_meters();
        assert_eq!(meters.len(), 3);
        assert!(meters.iter().any(|meter| !meter.windows.is_empty()));
        let rendered = format!("{meters:?} {}", state.empty_subscription_label());
        assert!(!has_hangul(&rendered), "{rendered}");
    }

    #[test]
    fn subscription_rail_reads_host_without_registration_and_keeps_account_boundaries() {
        let mut state = ProviderAccountsViewState::default();
        let limits = serde_json::from_value(json!({
            "windows": [
                {"provider":"future","accountId":"host:future","windowId":"5h","observedAt":"2026-12-17T00:00:00Z","status":"ok","usedPercent":11},
                {"provider":"future","accountId":"other","windowId":"5h","observedAt":"2026-12-17T00:00:00Z","status":"ok","usedPercent":23}
            ],
            "summary":{"refreshAfterSeconds": 90, "entries":[
                {"provider":"future","accountId":"host:future","displayName":"Future Tool","source":"host","state":"available","remainingPercent":0,"windowId":"weekly"},
                {"provider":"future","accountId":"other","displayName":"Future Tool","source":"account","state":"unknown","accountLabel":"업무"}
            ]}
        })).unwrap();
        let now = Instant::now();
        state.apply_limits(Ok(limits), now);
        assert!(!state.take_due_refresh(now + Duration::from_secs(89)));
        assert!(state.take_due_refresh(now + Duration::from_secs(90)));
        assert!(!state.take_due_refresh(now + Duration::from_secs(91)));
        let mut meters = state.status_bar_meters();
        let groups = crate::subscription_rail::groups(&state, &mut meters, None);
        assert!(meters.is_empty());
        assert_eq!(groups.len(), 1);
        let accounts = &groups[0].accounts;
        assert_eq!(accounts.len(), 2);
        assert_eq!(accounts[0].label, "Future Tool");
        assert_eq!(accounts[0].remaining_percent, Some(0));
        assert_eq!(accounts[0].windows[1].remaining_percent, Some(89));
        assert_eq!(
            groups[0]
                .display_window(&state)
                .and_then(|w| w.remaining_percent),
            Some(0)
        );
        assert_eq!(accounts[1].label, "Future Tool · 업무");
        assert!(accounts[1].windows.is_empty());
        assert_eq!(accounts[1].status_label.as_deref(), Some("한도 미확인"));
        state.apply_limits(Err("offline".into()), now);
        let failed = state.status_bar_meters();
        assert_eq!(failed[0].remaining_percent, None);
        assert_eq!(failed[0].status_label.as_deref(), Some("한도 조회 실패"));
        let legacy = serde_json::from_value(json!({"windows":[]})).unwrap();
        state.apply_limits(Ok(legacy), now);
        assert!(state.status_bar_meters().is_empty());
    }

    #[test]
    fn subscription_rail_ignores_obsolete_percentages_and_nonmetered_accounts() {
        let mut entry: SubscriptionEntry = serde_json::from_value(json!({
            "provider":"future","accountId":"a","displayName":"Future","source":"account","state":"available",
            "remainingPercent":34, "resetsAt":"2026-12-17T00:00:00Z"
        })).unwrap();
        let reset = chrono::DateTime::parse_from_rfc3339(entry.resets_at.as_deref().unwrap())
            .unwrap()
            .timestamp();
        assert_eq!(
            subscription_meter(
                &entry,
                false,
                reset - 1,
                None,
                crate::ui_components::nara::NaraDisplayLang::Ko
            )
            .remaining_percent,
            Some(34)
        );
        assert_eq!(
            subscription_meter(
                &entry,
                false,
                reset,
                None,
                crate::ui_components::nara::NaraDisplayLang::Ko
            )
            .remaining_percent,
            None
        );
        for (state, caption) in [
            ("unmetered", "한도 미적용"),
            ("stale", "이전 관측값"),
            ("expired", "초기화 후 미확인"),
        ] {
            entry.state = state.to_string();
            let meter = subscription_meter(
                &entry,
                false,
                reset - 1,
                None,
                crate::ui_components::nara::NaraDisplayLang::Ko,
            );
            assert_eq!(meter.status_label.as_deref(), Some(caption));
            assert_eq!(meter.remaining_percent, None);
        }
    }

    #[test]
    fn subscription_rail_compact_management_keeps_errors_and_live_checks_visible() {
        let mut state = ProviderAccountsViewState {
            accounts_collapsed: true,
            ..Default::default()
        };
        assert!(!state.show_accounts());
        state.error_message = Some("failed".into());
        assert!(state.show_accounts());
        state.error_message = None;
        state.probing_account_id = Some("probe".into());
        assert!(state.show_accounts());
        state.pending_impact = Some(AccountImpactDialogState {
            request: 2,
            account_id: "selected".into(),
            mode: AccountImpactActionMode::Disconnect,
            loading: true,
            submitting: false,
            impact: None,
            error: None,
        });
        state.probing_account_id = None;
        assert!(state.show_accounts());
        state.pending_impact.as_mut().unwrap().loading = false;
        assert!(state.show_accounts());
        state.pending_impact.as_mut().unwrap().submitting = true;
        assert!(state.show_accounts());
        assert!(state.finish_impact(2, &Err("connection lost".into())));
        assert!(state.show_accounts());
        state.pending_impact = None;
        assert!(!state.show_accounts());
        state.accounts_collapsed = false;
        assert!(state.show_accounts());
    }

    #[test]
    fn subscription_rail_groups_only_visible_subscriptions_prioritizing_active_account() {
        let mut api = mk_acct("api", "codex", "API", AccountAuthState::Ready, true);
        api.account.auth_mode = ProviderAccountAuthMode::ApiKey;
        let state = ProviderAccountsViewState {
            registry: sample_accounts_test_registry(),
            accounts: vec![
                mk_acct("one", "claude", "개인", AccountAuthState::Ready, true),
                mk_acct("two", "claude", "업무", AccountAuthState::Ready, true),
                api,
                mk_acct("off", "agy", "해제", AccountAuthState::Ready, false),
                mk_acct("three", "codex", "팀", AccountAuthState::Ready, true),
            ],
            ..Default::default()
        };
        let mut meters = state.status_bar_meters();
        let groups = crate::subscription_rail::groups(&state, &mut meters, Some(("claude", "two")));
        assert_eq!(groups.len(), 2);
        assert_eq!(
            groups[0]
                .accounts
                .iter()
                .map(|m| m.account_key.as_str())
                .collect::<Vec<_>>(),
            ["two", "one"]
        );
        assert_eq!(groups[1].accounts[0].account_key, "three");
        let reordered = crate::subscription_rail::groups(
            &state,
            &mut state.status_bar_meters(),
            Some(("codex", "three")),
        );
        assert_eq!(reordered[0].accounts[0].account_key, "three");
        assert_eq!(meters.len(), 1);
        assert_eq!(meters[0].account_key, "api");
    }

    #[test]
    fn separates_per_account_status_bar_meters_and_tracks_active_accounts_and_reorder() {
        let state = ProviderAccountsViewState {
            registry: sample_accounts_test_registry(),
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
                    used_percent_at: None,
                    resets_at: None,
                    window_minutes: None,
                    observed_at: "2026-11-27T00:00:00Z".to_string(),
                    label: "5h".to_string(),
                    stale: false,
                    ..Default::default()
                },
                RateLimitWindow {
                    provider: "claude".to_string(),
                    account_id: Some("a2".to_string()),
                    account_label: Some("Claude 회사".to_string()),
                    window_id: "5h".to_string(),
                    status: "ok".to_string(),
                    used_percent: Some(15.0),
                    used_percent_at: None,
                    resets_at: None,
                    window_minutes: None,
                    observed_at: "2026-11-27T00:00:00Z".to_string(),
                    label: "5h".to_string(),
                    stale: false,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };

        let meters = state.status_bar_meters();
        assert_eq!(meters.len(), 3);
        assert_eq!(meters[0].account_key, "a1");
        assert_eq!(meters[0].provider_kind, "claude");
        assert_eq!(meters[0].label, "Claude 개인");
        assert_eq!(meters[0].remaining_percent, Some(0));
        assert_eq!(meters[0].status_label.as_deref(), Some("주간 한도 미확인"));
        assert!(meters[0].is_limited);
        assert_eq!(meters[1].account_key, "a2");
        assert_eq!(meters[1].provider_kind, "claude");
        assert_eq!(meters[1].label, "Claude 회사");
        assert_eq!(meters[1].remaining_percent, Some(85));
        assert_eq!(meters[1].status_label, None);
        assert_eq!(meters[2].account_key, "a3");
        assert_eq!(meters[2].provider_kind, "codex");
        assert_eq!(meters[2].label, "Codex #1");
        assert_eq!(meters[2].remaining_percent, None);
        assert_eq!(meters[2].status_label.as_deref(), Some("주간 한도 미확인"));
        assert!(!meters[2].is_warning);
        assert!(!meters[2].is_limited);

        let active = state.active_account_ids_by_provider();
        assert_eq!(active.get("claude").map(String::as_str), Some("a1"));
        assert_eq!(active.get("codex").map(String::as_str), Some("a3"));
        assert!(!active.contains_key("agy"));
        assert!(state.is_active_account("a1"));
        assert!(!state.is_active_account("a2"));
        assert!(!state.is_active_account("a4"));

        let reordered = state.reorder_accounts_ids(0, 1).unwrap();
        assert_eq!(reordered, vec!["a2", "a1", "a3", "a4"]);
        assert!(state.reorder_accounts_ids(0, -1).is_none());
        assert!(state.reorder_accounts_ids(3, 1).is_none());
    }

    #[test]
    fn status_bar_meters_emit_auth_statuses_and_orphan_windows() {
        let state = ProviderAccountsViewState {
            registry: sample_accounts_test_registry(),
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
                    used_percent_at: None,
                    resets_at: None,
                    window_minutes: None,
                    observed_at: "2026-11-27T00:00:00Z".to_string(),
                    label: "5h".to_string(),
                    stale: false,
                    ..Default::default()
                },
                RateLimitWindow {
                    provider: "grok".to_string(),
                    account_id: Some("orphan-grok".to_string()),
                    account_label: Some("Grok (기본)".to_string()),
                    window_id: "5h".to_string(),
                    status: "warning".to_string(),
                    used_percent: Some(82.0),
                    used_percent_at: None,
                    resets_at: None,
                    window_minutes: None,
                    observed_at: "2026-11-27T00:00:00Z".to_string(),
                    label: "5h".to_string(),
                    stale: false,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };

        let meters = state.status_bar_meters();
        assert_eq!(meters.len(), 3);
        assert_eq!(meters[0].label, "Codex API");
        assert_eq!(meters[0].status_label.as_deref(), Some("키 없음"));
        assert!(meters[0].is_warning);
        assert_eq!(meters[1].label, "Antigravity · AGY");
        assert_eq!(meters[1].status_label.as_deref(), Some("오류"));
        assert!(meters[1].is_warning);
        assert_eq!(meters[2].label, "Grok (기본)");
        assert_eq!(meters[2].remaining_percent, Some(18));
        assert!(meters[2].is_warning);
    }

    #[test]
    fn format_account_meter_label_deduplicates_prefixes_and_preserves_provider_boundaries() {
        assert_eq!(
            format_account_meter_label("acme", "Acme (기본)"),
            "Acme (기본)"
        );
        assert_eq!(
            format_account_meter_label("Future Tool", "Future Tool (기본)"),
            "Future Tool (기본)"
        );
        assert_eq!(
            format_account_meter_label("Future Tool", "Future Tool · 업무"),
            "Future Tool · 업무"
        );
        assert_eq!(
            format_account_meter_label("Future Tool", "future tool"),
            "Future Tool"
        );
        assert_eq!(format_account_meter_label("Future Tool", ""), "Future Tool");
        assert_eq!(format_account_meter_label("", "업무"), "업무");
        assert_eq!(format_account_meter_label("Alpha", "업무"), "Alpha · 업무");
        assert_eq!(format_account_meter_label("Beta", "업무"), "Beta · 업무");
        assert_eq!(
            format_account_meter_label("Alpha", "Alpha 개인"),
            "Alpha 개인"
        );
        assert_eq!(
            format_account_meter_label("Alpha", "Alpha 회사"),
            "Alpha 회사"
        );
        assert_eq!(format_account_meter_label("Go", "Google"), "Go · Google");
        assert_eq!(
            format_account_meter_label("Alpha", "Alpha2"),
            "Alpha · Alpha2"
        );
        assert_eq!(
            format_account_meter_label("오픈", "오픈소스"),
            "오픈 · 오픈소스"
        );
        assert_eq!(
            format_account_meter_label("오픈", "오픈 (기본)"),
            "오픈 (기본)"
        );
        assert_eq!(
            format_account_meter_label("Provider One", "P1"),
            "Provider One · P1"
        );

        let sub_entry: SubscriptionEntry = serde_json::from_value(json!({
            "provider": "acme",
            "accountId": "default:acme",
            "displayName": "Acme",
            "accountLabel": "Acme (기본)",
            "source": "account",
            "state": "unknown"
        }))
        .unwrap();
        assert_eq!(
            subscription_meter(&sub_entry, false, 0, None, NaraDisplayLang::Ko).label,
            "Acme (기본)"
        );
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
            registry: sample_accounts_test_registry(),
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
                    "default:gemini",
                    "gemini",
                    "Gemini (기본)",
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
                    "cursor",
                    "Cursor Custom",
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
                used_percent_at: None,
                resets_at: None,
                window_minutes: None,
                observed_at: "2026-11-28T00:00:00Z".to_string(),
                label: "5h".to_string(),
                stale: false,
                ..Default::default()
            }],
            ..Default::default()
        };

        let meters = state.status_bar_meters();
        assert_eq!(meters.len(), 3);
        assert_eq!(meters[0].account_key, "default:claude");
        assert_eq!(meters[0].label, "Claude (기본)");
        assert_eq!(meters[0].remaining_percent, Some(28));
        assert_eq!(meters[1].account_key, "default:codex");
        assert_eq!(meters[1].label, "Codex (기본)");
        assert_eq!(meters[1].status_label.as_deref(), Some("주간 한도 미확인"));
        assert_eq!(meters[2].account_key, "acct-api-err");

        let single_claude_state = ProviderAccountsViewState {
            registry: sample_accounts_test_registry(),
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
        assert_eq!(single_meters[0].label, "Claude (기본)");

        let active = state.active_account_ids_by_provider();
        assert_eq!(
            active.get("claude").map(String::as_str),
            Some("default:claude")
        );
        assert_eq!(
            active.get("codex").map(String::as_str),
            Some("default:codex")
        );
        assert!(!active.contains_key("agy"));
        assert!(!active.contains_key("gemini"));
        assert!(!active.contains_key("cursor"));
        assert!(!active.contains_key("grok"));

        assert_eq!(
            auth_state_badge(
                AccountAuthState::NotConnected,
                crate::ui_components::nara::NaraDisplayLang::Ko
            ),
            ("연결 안 함", StatusTone::Idle)
        );
        assert_eq!(
            status_bar_auth_copy(
                AccountAuthState::NotConnected,
                crate::ui_components::nara::NaraDisplayLang::Ko
            ),
            ("연결 안 함", false)
        );
    }

    fn test_registry() -> ProviderRegistry {
        ProviderRegistry::new(vec![
            desk_protocol::ProviderDescriptorDto {
                id: "claude".to_string(),
                display_name: "Claude".to_string(),
                aliases: vec!["claude-code".to_string()],
                enabled: true,
                setup_label: "Claude Code".to_string(),
                ..Default::default()
            },
            desk_protocol::ProviderDescriptorDto {
                id: "codex".to_string(),
                display_name: "Codex".to_string(),
                enabled: true,
                setup_label: "Codex".to_string(),
                ..Default::default()
            },
            desk_protocol::ProviderDescriptorDto {
                id: "agy".to_string(),
                display_name: "Antigravity".to_string(),
                aliases: vec!["antigravity".to_string()],
                enabled: true,
                setup_label: "Antigravity (agy)".to_string(),
                login_deferred_to_session: true,
                manual_refresh_only: true,
                ..Default::default()
            },
        ])
    }

    #[test]
    fn provider_toggle_rows_and_chain_candidates_respect_disabled_settings() {
        let mut state = ProviderAccountsViewState {
            registry: test_registry(),
            installed_providers: vec![
                ProviderInfo {
                    id: "claude".to_string(),
                    display_name: "Claude".to_string(),
                    capabilities: Value::Null,
                    models: vec![json!({ "id": "opus" })],
                    dropped_models: None,
                },
                ProviderInfo {
                    id: "codex".to_string(),
                    display_name: "Codex".to_string(),
                    capabilities: Value::Null,
                    models: Vec::new(),
                    dropped_models: None,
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
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0].id, "claude");
        assert!(rows[0].is_disabled);
        assert!(rows[0].is_installed);
        assert_eq!(rows[0].model_count, 1);
        assert_eq!(rows[1].id, "codex");
        assert!(!rows[1].is_disabled);
        assert!(rows[1].is_installed);
        assert_eq!(
            provider_toggle_availability_label(
                &rows[1],
                crate::ui_components::nara::NaraDisplayLang::Ko
            ),
            "사용 가능"
        );
        assert_eq!(rows[2].id, "agy");
        assert!(!rows[2].is_disabled);
        assert!(!rows[2].is_installed);
        assert_eq!(
            provider_toggle_availability_label(
                &rows[2],
                crate::ui_components::nara::NaraDisplayLang::Ko
            ),
            "미설치"
        );
        assert_eq!(rows[3].id, "gemini");
        assert!(rows[3].is_disabled);
        assert!(!rows[3].is_installed);
        assert!(!rows[3].can_toggle);

        let active = state.active_account_ids_by_provider();
        assert_eq!(active.get("codex").map(String::as_str), Some("a-codex"));
        assert!(!active.contains_key("claude"));
        let meter_ids: Vec<String> = state
            .status_bar_meters()
            .into_iter()
            .map(|m| m.account_key)
            .collect();
        assert_eq!(meter_ids, vec!["a-codex"]);
    }

    #[test]
    fn settings_sync_ignores_legacy_failover_keys_and_preserves_per_account_quota_rendering() {
        let mut state = ProviderAccountsViewState {
            registry: test_registry(),
            accounts: vec![
                mk_acct("c1", "claude", "Claude #1", AccountAuthState::Ready, true),
                mk_acct("c2", "claude", "Claude #2", AccountAuthState::Ready, true),
                mk_acct("c3", "claude", "Claude #3", AccountAuthState::Ready, true),
                mk_acct("x1", "codex", "Codex #1", AccountAuthState::Ready, true),
            ],
            windows: vec![
                RateLimitWindow {
                    provider: "claude".to_string(),
                    account_id: Some("c1".to_string()),
                    account_label: Some("Claude #1".to_string()),
                    window_id: "5h".to_string(),
                    status: "limited".to_string(),
                    used_percent: Some(100.0),
                    used_percent_at: None,
                    resets_at: None,
                    window_minutes: None,
                    observed_at: "2026-12-07T00:00:00Z".to_string(),
                    label: "5h".to_string(),
                    stale: false,
                    ..Default::default()
                },
                RateLimitWindow {
                    provider: "claude".to_string(),
                    account_id: Some("c2".to_string()),
                    account_label: Some("Claude #2".to_string()),
                    window_id: "5h".to_string(),
                    status: "ok".to_string(),
                    used_percent: Some(70.0),
                    used_percent_at: None,
                    resets_at: None,
                    window_minutes: None,
                    observed_at: "2026-12-07T00:00:00Z".to_string(),
                    label: "5h".to_string(),
                    stale: false,
                    ..Default::default()
                },
                RateLimitWindow {
                    provider: "claude".to_string(),
                    account_id: Some("c3".to_string()),
                    account_label: Some("Claude #3".to_string()),
                    window_id: "5h".to_string(),
                    status: "ok".to_string(),
                    used_percent: Some(15.0),
                    used_percent_at: None,
                    resets_at: None,
                    window_minutes: None,
                    observed_at: "2026-12-07T00:00:00Z".to_string(),
                    label: "5h".to_string(),
                    stale: false,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };

        state.sync_from_settings(&json!({
            "providers": {
                "disabled": ["agy"],
                "autoSwitchOnLimit": true,
                "returnOnReset": true,
                "autoFailoverScopes": { "roles": true, "bots": true, "sessions": true, "afPreStart": true },
                "failoverChain": [{ "provider": "claude", "model": "sonnet", "accountId": "c1" }],
                "accountFailover": {
                    "claude": {
                        "autoSwitchOnLimit": true,
                        "backupAccountIds": [" c2 ", "c3", "c2", ""]
                    },
                    "codex": {
                        "autoSwitchOnLimit": true,
                        "backupAccountIds": ["x1"]
                    }
                },
                "cliAutoUpdate": {
                    "claude": { "enabled": true }
                }
            }
        }));
        assert!(state.is_provider_disabled("agy"));
        assert!(!state.is_provider_disabled("claude"));
        assert!(!state.is_provider_disabled("codex"));
        assert_eq!(state.cli_auto_update_settings.get("claude"), Some(&true));
        assert_eq!(
            state.reorder_accounts_ids(0, 1),
            Some(vec![
                "c2".to_string(),
                "c1".to_string(),
                "c3".to_string(),
                "x1".to_string(),
            ])
        );

        let now = chrono::DateTime::parse_from_rfc3339("2026-12-07T00:01:00Z")
            .unwrap()
            .timestamp();
        let meters = state.status_bar_meters_at(now, None);
        assert_eq!(meters.len(), 4);
        assert_eq!(meters[0].account_key, "c1");
        assert_eq!(meters[0].remaining_percent, Some(0));
        assert!(meters[0].is_limited);
        assert_eq!(meters[1].account_key, "c2");
        assert_eq!(meters[1].remaining_percent, Some(30));
        assert!(!meters[1].is_limited);
        assert_eq!(meters[2].account_key, "c3");
        assert_eq!(meters[2].remaining_percent, Some(85));
        assert!(!meters[2].is_limited);
        assert_eq!(meters[3].account_key, "x1");
        assert_eq!(meters[3].remaining_percent, None);
        assert!(!meters[3].is_limited);

        state.accounts[0].status.failure_class = Some("subscription_limit_exhausted".to_string());
        let claude_items: Vec<&ProviderAccountWithStatus> = state
            .accounts
            .iter()
            .filter(|item| item.account.provider_kind == "claude")
            .collect();
        let guide = classify_account_recovery(
            &state.accounts[0],
            "Claude",
            &claude_items,
            false,
            false,
            1,
            crate::ui_components::nara::NaraDisplayLang::Ko,
        )
        .unwrap();
        assert_eq!(guide.kind, ProviderAccountRecoveryKind::LimitExhausted);
        assert!(
            guide
                .detail
                .contains("다른 계정으로 자동 전환하지 않습니다")
        );
        assert!(!guide.allow_cli_relogin);

        state
            .windows
            .retain(|w| w.account_id.as_deref() != Some("c2"));
        state.windows.push(RateLimitWindow {
            provider: "claude".to_string(),
            account_id: Some("c2".to_string()),
            account_label: Some("Claude #2".to_string()),
            window_id: "5h".to_string(),
            status: "ok".to_string(),
            used_percent: Some(50.0),
            used_percent_at: None,
            resets_at: Some("2026-12-07T00:00:30Z".to_string()),
            window_minutes: None,
            observed_at: "2026-12-07T00:00:00Z".to_string(),
            label: "5h".to_string(),
            stale: false,
            ..Default::default()
        });
        let updated_meters = state.status_bar_meters_at(now, None);
        assert_eq!(updated_meters[1].account_key, "c2");
        assert_eq!(updated_meters[1].remaining_percent, None);
        assert!(!updated_meters[1].is_limited);
        assert_eq!(
            updated_meters[1].status_label.as_deref(),
            Some("주간 한도 미확인")
        );

        state.is_b_off = true;
        for mode in [
            crate::theme::ThemeMode::Dark,
            crate::theme::ThemeMode::Light,
        ] {
            let palette = ThemePalette::for_mode(mode);
            let _ = render_provider_accounts_settings(&state, palette, |_| {});
        }
    }

    #[test]
    fn search_filtering_matches_label_provider_email_id_and_auth_status() {
        let mut a1 = mk_acct(
            "acct-work",
            "claude",
            "Claude 업무",
            AccountAuthState::Ready,
            true,
        );
        a1.status.account_email = Some("dev@acme.test".to_string());
        let mut a2 = mk_acct(
            "acct-agy",
            "agy",
            "AGY 보조",
            AccountAuthState::NeedsLogin,
            true,
        );
        a2.status.account_email = Some("alt@acme.test".to_string());
        let a3 = mk_acct(
            "acct-codex",
            "codex",
            "Codex CLI",
            AccountAuthState::Error,
            false,
        );

        let state = ProviderAccountsViewState {
            registry: test_registry(),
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
            registry: sample_accounts_test_registry(),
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
        assert_eq!(
            active.get("claude").map(String::as_str),
            Some("claude-first-ready")
        );
        assert_eq!(active.get("codex").map(String::as_str), Some("codex-ready"));
        assert_eq!(
            active.get("agy").map(String::as_str),
            Some("agy-expiring-only")
        );
        assert!(!active.contains_key("gemini"));

        assert!(state.is_active_account("claude-first-ready"));
        assert!(state.is_active_account("codex-ready"));
        assert!(state.is_active_account("agy-expiring-only"));
        assert!(!state.is_active_account("claude-second-ready"));
        assert!(!state.is_active_account("claude-login"));
        assert!(!state.is_active_account("codex-expiring"));
        assert!(!state.is_active_account("gemini-disabled-provider"));

        let mut low_priority = mk_acct(
            "claude-low-priority",
            "claude",
            "Claude Low",
            AccountAuthState::Ready,
            true,
        );
        low_priority.account.priority = 20;
        let mut high_priority = mk_acct(
            "claude-high-priority",
            "claude",
            "Claude High",
            AccountAuthState::Ready,
            true,
        );
        high_priority.account.priority = 5;
        let unsorted_state = ProviderAccountsViewState {
            registry: sample_accounts_test_registry(),
            accounts: vec![low_priority, high_priority],
            ..Default::default()
        };
        assert_eq!(
            unsorted_state
                .active_account_ids_by_provider()
                .get("claude")
                .map(String::as_str),
            Some("claude-high-priority")
        );

        let mut same_prio_newer = mk_acct(
            "claude-a-newer",
            "claude",
            "Claude Newer",
            AccountAuthState::Ready,
            true,
        );
        same_prio_newer.account.priority = 10;
        same_prio_newer.account.created_at = "2026-01-02T00:00:00Z".to_string();
        let mut same_prio_older = mk_acct(
            "claude-z-older",
            "claude",
            "Claude Older",
            AccountAuthState::Ready,
            true,
        );
        same_prio_older.account.priority = 10;
        same_prio_older.account.created_at = "2026-01-01T00:00:00Z".to_string();
        let tie_state = ProviderAccountsViewState {
            registry: sample_accounts_test_registry(),
            accounts: vec![same_prio_newer, same_prio_older],
            ..Default::default()
        };
        assert_eq!(
            tie_state
                .active_account_ids_by_provider()
                .get("claude")
                .map(String::as_str),
            Some("claude-z-older")
        );
    }

    #[test]
    fn local_reset_time_formatting_handles_offsets_rollovers_and_midnight() {
        let format_resets_at_short_with_offset =
            |t: &str, m: i32| quota_reset_label(t, chrono::FixedOffset::east_opt(m * 60));
        assert_eq!(
            format_resets_at_short_with_offset("2026-12-01T04:00:00Z", 540).as_deref(),
            Some("12/1 13:00 UTC+9")
        );
        assert_eq!(
            format_resets_at_short_with_offset("2026-12-03T06:52:00.123Z", 540).as_deref(),
            Some("12/3 15:52 UTC+9")
        );
        assert_eq!(
            format_resets_at_short_with_offset("2026-11-30T04:30:00Z", 540).as_deref(),
            Some("11/30 13:30 UTC+9")
        );
        assert_eq!(
            format_resets_at_short_with_offset("2026-12-02T15:00:00Z", 540).as_deref(),
            Some("12/3 00:00 UTC+9")
        );
        assert_eq!(
            format_resets_at_short_with_offset("2026-12-03", 540).as_deref(),
            Some("12/3")
        );
        assert_eq!(
            format_resets_at_short_with_offset("2026-11-30T23:30:00Z", 540).as_deref(),
            Some("12/1 08:30 UTC+9")
        );
        assert_eq!(
            format_resets_at_short_with_offset("2026-12-01T01:30:00Z", -300).as_deref(),
            Some("11/30 20:30 UTC-5")
        );
        assert_eq!(
            format_resets_at_short_with_offset("2026-12-31T20:00:00Z", 540).as_deref(),
            Some("1/1 05:00 UTC+9")
        );
        assert_eq!(format_resets_at_short_with_offset("", 540), None);
        assert_eq!(
            format_resets_at_short_with_offset("not-a-timestamp", 540),
            None
        );
        assert_eq!(
            format_resets_at_short_with_offset("2026-02-30T10:00:00Z", 540),
            None
        );
    }

    #[test]
    fn multi_window_status_bar_meters_sort_windows_format_resets_and_skip_expired() {
        let state = ProviderAccountsViewState {
            registry: sample_accounts_test_registry(),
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
                    used_percent_at: None,
                    resets_at: Some("2026-12-01T04:00:00Z".to_string()),
                    window_minutes: None,
                    observed_at: "2026-11-30T00:00:00Z".to_string(),
                    label: "weekly".to_string(),
                    stale: false,
                    ..Default::default()
                },
                RateLimitWindow {
                    provider: "claude".to_string(),
                    account_id: Some("c1".to_string()),
                    account_label: Some("Claude".to_string()),
                    window_id: "5h".to_string(),
                    status: "expired".to_string(),
                    used_percent: Some(90.0),
                    used_percent_at: None,
                    resets_at: Some("2026-11-30T01:00:00Z".to_string()),
                    window_minutes: None,
                    observed_at: "2026-11-29T20:00:00Z".to_string(),
                    label: "5h".to_string(),
                    stale: false,
                    ..Default::default()
                },
                RateLimitWindow {
                    provider: "codex".to_string(),
                    account_id: Some("x1".to_string()),
                    account_label: Some("Codex".to_string()),
                    window_id: "weekly".to_string(),
                    status: "ok".to_string(),
                    used_percent: Some(55.0),
                    used_percent_at: None,
                    resets_at: Some("2026-12-03T06:52:00Z".to_string()),
                    window_minutes: None,
                    observed_at: "2026-11-30T00:00:00Z".to_string(),
                    label: "weekly".to_string(),
                    stale: false,
                    ..Default::default()
                },
                RateLimitWindow {
                    provider: "gemini".to_string(),
                    account_id: Some("g1".to_string()),
                    account_label: Some("Gemini".to_string()),
                    window_id: "weekly".to_string(),
                    status: "warning".to_string(),
                    used_percent: Some(79.0),
                    used_percent_at: None,
                    resets_at: Some("2026-12-02T15:00:00Z".to_string()),
                    window_minutes: None,
                    observed_at: "2026-11-30T00:00:00Z".to_string(),
                    label: "weekly".to_string(),
                    stale: false,
                    ..Default::default()
                },
                RateLimitWindow {
                    provider: "gemini".to_string(),
                    account_id: Some("g1".to_string()),
                    account_label: Some("Gemini".to_string()),
                    window_id: "five_hour".to_string(),
                    status: "ok".to_string(),
                    used_percent: Some(26.0),
                    used_percent_at: None,
                    resets_at: Some("2026-11-30T04:30:00Z".to_string()),
                    window_minutes: None,
                    observed_at: "2026-11-30T00:00:00Z".to_string(),
                    label: "5h".to_string(),
                    stale: false,
                    ..Default::default()
                },
                RateLimitWindow {
                    provider: "grok".to_string(),
                    account_id: Some("orphan-expired".to_string()),
                    account_label: Some("Grok".to_string()),
                    window_id: "5h".to_string(),
                    status: "expired".to_string(),
                    used_percent: Some(100.0),
                    used_percent_at: None,
                    resets_at: None,
                    window_minutes: None,
                    observed_at: "2026-11-29T00:00:00Z".to_string(),
                    label: "5h".to_string(),
                    stale: false,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };

        let now = chrono::DateTime::parse_from_rfc3339("2026-11-30T01:01:00Z")
            .unwrap()
            .timestamp();
        let meters = state.status_bar_meters_at(now, chrono::FixedOffset::east_opt(540 * 60));
        assert_eq!(meters.len(), 3);

        assert_eq!(meters[0].label, "Claude");
        assert_eq!(meters[0].windows.len(), 1);
        let claude_p = meters[0].primary_window.as_ref().expect("claude primary");
        assert_eq!(claude_p.window_id, "seven_day");
        assert_eq!(claude_p.window_label, "주간 남음");
        assert_eq!(claude_p.remaining_percent, Some(0));
        assert_eq!(claude_p.severity_label.as_deref(), Some("없음"));
        assert_eq!(
            claude_p.resets_at_short.as_deref(),
            Some("12/1 13:00 UTC+9")
        );
        assert!(claude_p.is_limited);
        assert!(!claude_p.is_warning);

        assert_eq!(meters[1].label, "Codex");
        let codex_p = meters[1].primary_window.as_ref().expect("codex primary");
        assert_eq!(codex_p.window_label, "주간 남음");
        assert_eq!(codex_p.remaining_percent, Some(45));
        assert_eq!(codex_p.severity_label, None);
        assert_eq!(codex_p.resets_at_short.as_deref(), Some("12/3 15:52 UTC+9"));

        assert_eq!(meters[2].label, "Gemini");
        assert_eq!(meters[2].windows.len(), 2);
        assert_eq!(meters[2].windows[0].window_label, "주간 남음");
        assert_eq!(meters[2].windows[0].remaining_percent, Some(21));
        assert_eq!(meters[2].windows[0].severity_label.as_deref(), Some("적음"));
        assert_eq!(
            meters[2].windows[0].resets_at_short.as_deref(),
            Some("12/3 00:00 UTC+9")
        );
        assert!(meters[2].windows[0].is_warning);
        assert_eq!(meters[2].windows[1].window_label, "5시간 남음");
        assert_eq!(meters[2].windows[1].remaining_percent, Some(74));
        assert_eq!(
            meters[2].windows[1].resets_at_short.as_deref(),
            Some("11/30 13:30 UTC+9")
        );
        assert_eq!(meters[2].windows[1].severity_label, None);

        let gemini_p = meters[2].primary_window.as_ref().expect("gemini primary");
        assert_eq!(gemini_p.remaining_percent, Some(21));
        assert_eq!(meters[2].remaining_percent, Some(21));
        assert!(meters[2].is_warning);

        let mut updated = state.clone();
        let mut stale_week = state.windows[2].clone();
        stale_week.window_id = "seven_day".into();
        stale_week.stale = true;
        stale_week.observed_at = "2026-11-30T01:00:00Z".into();
        let offset = chrono::FixedOffset::east_opt(540 * 60);
        let lang = NaraDisplayLang::Ko;
        let mut undated = stale_week.clone();
        undated.resets_at = None;
        undated.used_percent_at = None;
        let meter = build_status_bar_window(&undated, now, offset, lang);
        assert_eq!(meter.severity_label.as_deref(), Some("최신 한도 미확인"));
        assert_eq!(meter.measured_at, None);
        let detail = account_quota_detail(&[&undated], true, now);
        assert!(detail.contains("최신 한도 미확인"));
        assert!(!detail.contains("잰 시각"));
        undated.used_percent_at = Some("2026-11-30T00:15:00Z".into());
        undated.resets_at = Some("2026-11-30T00:45:00Z".into());
        let reset = build_status_bar_window(&undated, now, offset, lang);
        assert_eq!(reset.severity_label.as_deref(), Some("초기화 후 미확인"));
        assert_eq!(reset.measured_at.as_deref(), Some("잰 시각 09:15 UTC+9"));
        assert!(account_quota_detail(&[&undated], true, now).contains("초기화 후 미확인"));
        updated.accounts[1]
            .status
            .quota_snapshot
            .windows
            .push(stale_week);
        let merged = updated.status_bar_meters_at(now, None);
        assert_eq!(merged[1].windows.len(), 1);
        assert_eq!(merged[1].windows[0].remaining_percent, None);
        assert!(!merged[1].is_limited);
        assert!(!merged[1].is_warning);
        for (fresh_id, stale_id) in [("weekly", "seven_day"), ("seven_day", "weekly")] {
            let mut fresh = state.windows[2].clone();
            fresh.window_id = fresh_id.into();
            let mut stale = fresh.clone();
            stale.window_id = stale_id.into();
            stale.status = "stale".into();
            for (snapshot, observation) in [(&fresh, &stale), (&stale, &fresh)] {
                updated.accounts[1].status.quota_snapshot.windows = vec![snapshot.clone()];
                updated.windows[2] = observation.clone();
                let merged = updated.status_bar_meters_at(now, None);
                assert_eq!(merged[1].windows.len(), 1);
                assert_eq!(merged[1].windows[0].remaining_percent, Some(45));
                assert_eq!(merged[1].windows[0].window_id, fresh_id);
            }
        }
        let detail = account_quota_detail(&[&state.windows[3], &state.windows[4]], true, now);
        assert!(detail.starts_with("주간 21% 남음"));
        assert!(detail.contains("5시간 74% 남음"));
        assert!(detail.contains("초기화"));

        for mode in [
            crate::theme::ThemeMode::Dark,
            crate::theme::ThemeMode::Light,
        ] {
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

    #[test]
    fn agy_accounts_use_manual_refresh_copy_without_auto_polling_wording() {
        let registry = test_registry();
        let state = ProviderAccountsViewState {
            registry: registry.clone(),
            accounts: vec![
                mk_acct(
                    "default:agy",
                    "agy",
                    "Antigravity (기본)",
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
            ],
            ..Default::default()
        };

        assert!(is_manual_refresh_only_provider(&registry, "agy"));
        assert!(is_manual_refresh_only_provider(&registry, "Antigravity"));
        assert!(!is_manual_refresh_only_provider(&registry, "codex"));

        let meters = state.status_bar_meters();
        assert_eq!(meters.len(), 2);
        assert_eq!(meters[0].account_key, "default:agy");
        assert_eq!(meters[0].status_label.as_deref(), Some("수동 새로고침"));
        assert_eq!(meters[1].account_key, "default:codex");
        assert_eq!(meters[1].status_label.as_deref(), Some("주간 한도 미확인"));

        let empty_detail = account_quota_detail_with_mode(
            &[],
            true,
            true,
            0,
            crate::ui_components::nara::NaraDisplayLang::Ko,
        );
        assert_eq!(
            empty_detail,
            "자동 조회 안 함 · 새로고침을 눌러 사용량 확인"
        );

        let sample_win = RateLimitWindow {
            provider: "agy".to_string(),
            account_id: Some("default:agy".to_string()),
            account_label: Some("Antigravity (기본)".to_string()),
            window_id: "5h".to_string(),
            status: "ok".to_string(),
            used_percent: Some(20.0),
            used_percent_at: None,
            resets_at: None,
            window_minutes: None,
            observed_at: "2026-12-01T00:00:00Z".to_string(),
            label: "5h".to_string(),
            stale: false,
            ..Default::default()
        };
        let with_win_detail = account_quota_detail_with_mode(
            &[&sample_win],
            true,
            true,
            0,
            crate::ui_components::nara::NaraDisplayLang::Ko,
        );
        assert!(with_win_detail.contains("80% 남음"));
        assert!(with_win_detail.contains("수동 새로고침 전용"));
    }

    #[test]
    fn isolated_login_command_formats_env_vars_and_uses_standard_provider_copy() {
        let mut env = HashMap::new();
        env.insert(
            "CODEX_HOME".to_string(),
            "/tmp/profiles/codex work".to_string(),
        );
        env.insert("AGY_HOME".to_string(), "/tmp/profiles/agy".to_string());
        let cmd = AccountLoginCommandResponse {
            account_id: "acct-codex-2".to_string(),
            command: "codex login".to_string(),
            argv: vec!["codex".to_string(), "login".to_string()],
            env_keys: vec!["CODEX_HOME".to_string(), "CLAUDE_CONFIG_DIR".to_string()],
            env,
            cwd: "/tmp".to_string(),
            profile_dir: "/tmp/profiles/codex work".to_string(),
        };

        let entries = isolated_login_env_entries(&cmd);
        assert_eq!(
            entries,
            vec![
                (
                    "AGY_HOME".to_string(),
                    Some("/tmp/profiles/agy".to_string())
                ),
                ("CLAUDE_CONFIG_DIR".to_string(), None),
                (
                    "CODEX_HOME".to_string(),
                    Some("/tmp/profiles/codex work".to_string())
                ),
            ]
        );
        assert_eq!(
            format_isolated_login_command(&cmd),
            "AGY_HOME=/tmp/profiles/agy CODEX_HOME='/tmp/profiles/codex work' codex login"
        );

        let state = ProviderAccountsViewState {
            login_command: Some(cmd),
            login_command_notice: Some("명령을 복사했습니다.".to_string()),
            ..Default::default()
        };
        for mode in [
            crate::theme::ThemeMode::Dark,
            crate::theme::ThemeMode::Light,
        ] {
            let palette = ThemePalette::for_mode(mode);
            let _ = render_provider_accounts_settings(&state, palette, |_| {});
        }

        let prod_source = include_str!("provider_accounts_view.rs")
            .split("#[cfg(test)]")
            .next()
            .unwrap_or("");
        assert!(!prod_source.contains("AI 제공자"));
    }

    #[test]
    fn provider_toggle_rows_surface_needs_login_and_reauth_target_on_oauth_expiry() {
        let mut state = ProviderAccountsViewState {
            registry: test_registry(),
            accounts: vec![
                mk_acct(
                    "a-claude",
                    "claude",
                    "Claude",
                    AccountAuthState::NeedsLogin,
                    true,
                ),
                mk_acct("a-codex", "codex", "Codex", AccountAuthState::Ready, true),
            ],
            ..Default::default()
        };
        let rows = state.provider_toggle_rows();
        let claude = rows.iter().find(|r| r.id == "claude").expect("claude row");
        assert!(claude.needs_login);
        assert_eq!(claude.reauth_account_id.as_deref(), Some("a-claude"));
        let codex = rows.iter().find(|r| r.id == "codex").expect("codex row");
        assert!(!codex.needs_login);

        state.mark_provider_auth_expired("codex");
        let rows_expired = state.provider_toggle_rows();
        let codex_expired = rows_expired
            .iter()
            .find(|r| r.id == "codex")
            .expect("codex expired row");
        assert!(codex_expired.needs_login);
        state.clear_provider_auth_expired("codex");
        let rows_recovered = state.provider_toggle_rows();
        let codex_ok = rows_recovered
            .iter()
            .find(|r| r.id == "codex")
            .expect("codex recovered row");
        assert!(!codex_ok.needs_login);
    }

    #[test]
    fn provider_toggle_rows_ignore_disabled_and_archived_accounts_and_render_probe_errors() {
        let mut archived_ready = mk_acct(
            "a-claude-arch",
            "claude",
            "Archived",
            AccountAuthState::Ready,
            true,
        );
        archived_ready.account.archived_at = Some("2026-12-01T00:00:00Z".to_string());
        let mut active_needs = mk_acct(
            "a-claude-live",
            "claude",
            "Live",
            AccountAuthState::NeedsLogin,
            true,
        );
        active_needs.status.error_message = Some("Claude Code 로그인이 필요합니다".to_string());
        let mut disabled_needs = mk_acct(
            "a-codex-off",
            "codex",
            "Codex Off",
            AccountAuthState::NeedsLogin,
            false,
        );
        disabled_needs.status.error_message = Some("비활성".to_string());
        let mut ollama_err = mk_acct(
            "a-ollama",
            "ollama",
            "Ollama",
            AccountAuthState::Error,
            true,
        );
        ollama_err.account.auth_mode = ProviderAccountAuthMode::LocalNone;
        ollama_err.account.endpoint_url = Some("http://127.0.0.1:1".to_string());
        ollama_err.status.error_message = Some("엔드포인트 연결 실패".to_string());

        let state = ProviderAccountsViewState {
            registry: test_registry(),
            accounts: vec![archived_ready, active_needs, disabled_needs, ollama_err],
            ..Default::default()
        };

        let rows = state.provider_toggle_rows();
        let claude = rows.iter().find(|r| r.id == "claude").expect("claude row");
        assert!(claude.needs_login);
        assert_eq!(claude.reauth_account_id.as_deref(), Some("a-claude-live"));
        let codex = rows.iter().find(|r| r.id == "codex").expect("codex row");
        assert!(!codex.needs_login);

        for mode in [
            crate::theme::ThemeMode::Dark,
            crate::theme::ThemeMode::Light,
        ] {
            let palette = ThemePalette::for_mode(mode);
            let _ = render_provider_accounts_settings(&state, palette, |_| {});
        }
    }

    #[cfg(unix)]
    #[test]
    fn backend_controller_and_provider_accounts_view_round_trip_isolated_probe_states() {
        use std::io::{BufRead, BufReader};
        use std::os::unix::fs::PermissionsExt;
        use std::path::PathBuf;
        use std::process::{Child, Command, Stdio};
        use std::sync::Arc;
        use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

        use crate::backend::{BackendController, BackendMsg};
        use desk_protocol::{
            CreateProviderAccountRequest, DeskClient, DeskConfig, ProviderDescriptorDto,
        };

        struct ChildGuard(Option<Child>);
        impl Drop for ChildGuard {
            fn drop(&mut self) {
                if let Some(mut child) = self.0.take() {
                    let _ = child.kill();
                    let _ = child.wait();
                }
            }
        }
        struct TempDirGuard(PathBuf);
        impl Drop for TempDirGuard {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        let server_bin = crate::test_server_bin::af_desk_server_bin();

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "af-g30-g61-view-e2e-{}-{nanos}",
            std::process::id()
        ));
        let data_dir = root.join("data");
        let lock_dir = root.join("lock");
        let bin_dir = root.join("bin");
        let fake_home = root.join("home");
        std::fs::create_dir_all(&data_dir).unwrap();
        std::fs::create_dir_all(&lock_dir).unwrap();
        std::fs::create_dir_all(&bin_dir).unwrap();
        std::fs::create_dir_all(&fake_home).unwrap();
        let _guard = TempDirGuard(root.clone());

        let token = "g30-g61-view-e2e-token-0123456789abcdef";
        let migrations_dir = crate::test_server_bin::migrations_dir();
        let child = Command::new(&server_bin)
            .args([
                "--host",
                "127.0.0.1",
                "--port",
                "0",
                "--lock-home",
                lock_dir.to_str().unwrap(),
                "--data-dir",
                data_dir.to_str().unwrap(),
                "--migrations-dir",
                migrations_dir.to_str().unwrap(),
            ])
            .env("AFDESK_TOKEN", token)
            .env("AFDESK_TEST", "1")
            .env("AFDESK_ISOLATED_BIN_DIR", &bin_dir)
            .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
            .env("HOME", &fake_home)
            .env("PATH", &bin_dir)
            .env_remove("AGY_HOME")
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("CODEX_HOME")
            .env_remove("ANTHROPIC_API_KEY")
            .env_remove("OPENAI_API_KEY")
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("spawn af-desk-server");
        let mut child_guard = ChildGuard(Some(child));
        let stdout = child_guard
            .0
            .as_mut()
            .and_then(|c| c.stdout.take())
            .unwrap();
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        assert!(reader.read_line(&mut line).unwrap() > 0);
        let ready: Value = serde_json::from_str(line.trim()).unwrap();
        let base_url = ready["url"].as_str().unwrap().to_string();

        let runtime = Arc::new(tokio::runtime::Runtime::new().unwrap());
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let closed_port = closed.local_addr().unwrap().port();
        drop(closed);

        let (claude_id, ollama_id) = runtime.block_on(async {
            let client = DeskClient::new(DeskConfig::new(&base_url, token).unwrap()).unwrap();
            let claude = client
                .create_provider_account(&CreateProviderAccountRequest {
                    provider_kind: "claude".to_string(),
                    label: Some("Claude View E2E".to_string()),
                    display_alias: None,
                    auth_mode: ProviderAccountAuthMode::SubscriptionCli,
                    profile_isolation: Some("isolated_dir".to_string()),
                    api_key: None,
                    endpoint_url: None,
                    default_model: None,
                    default_effort: None,
                })
                .await
                .unwrap();
            let ollama = client
                .create_provider_account(&CreateProviderAccountRequest {
                    provider_kind: "ollama".to_string(),
                    label: Some("Ollama Closed".to_string()),
                    display_alias: None,
                    auth_mode: ProviderAccountAuthMode::LocalNone,
                    profile_isolation: None,
                    api_key: None,
                    endpoint_url: Some(format!("http://127.0.0.1:{closed_port}")),
                    default_model: None,
                    default_effort: None,
                })
                .await
                .unwrap();
            (claude.account.id, ollama.account.id)
        });

        let (ui_tx, ui_rx) = async_channel::unbounded();
        let backend = Arc::new(BackendController::new(Arc::clone(&runtime), ui_tx));
        let client = DeskClient::new(DeskConfig::new(&base_url, token).unwrap()).unwrap();
        backend.connect_client(client);

        let mut view_state = ProviderAccountsViewState {
            registry: ProviderRegistry::new(vec![
                ProviderDescriptorDto {
                    id: "claude".to_string(),
                    display_name: "Claude".to_string(),
                    ..Default::default()
                },
                ProviderDescriptorDto {
                    id: "codex".to_string(),
                    display_name: "Codex".to_string(),
                    ..Default::default()
                },
            ]),
            ..Default::default()
        };

        let pump = |state: &mut ProviderAccountsViewState,
                    pred: &dyn Fn(&ProviderAccountsViewState) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(10);
            while Instant::now() < deadline {
                while let Ok(msg) = ui_rx.try_recv() {
                    match msg {
                        BackendMsg::ProviderAccountProbeStarted(_, req, id) => {
                            if backend.latest_account_action(req) {
                                state.probing_account_id = Some(id);
                            }
                        }
                        BackendMsg::ProviderAccountActionResult(_, req, res) => {
                            if res.is_ok() {
                                backend.refresh_provider_accounts();
                            }
                            if backend.latest_account_action(req) {
                                state.probing_account_id = None;
                                state.error_message = res.err();
                            }
                        }
                        BackendMsg::ProviderAccountsLoaded(_, _, Ok(list)) => {
                            state.host_kind = list.host_kind;
                            state.is_b_off = list.is_b_off;
                            state.accounts = list.accounts;
                        }
                        BackendMsg::ProviderAccountsLoaded(_, _, Err(err)) => {
                            state.error_message = Some(err);
                        }
                        _ => {}
                    }
                }
                if pred(state) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            panic!(
                "timed out waiting for ProviderAccountsViewState: {:?}",
                state.accounts
            );
        };

        let conn_gen = backend.connection_generation();
        backend.probe_provider_account(conn_gen, claude_id.clone());
        pump(&mut view_state, &|s| {
            s.probing_account_id.is_none()
                && s.accounts
                    .iter()
                    .find(|a| a.account.id == claude_id)
                    .is_some_and(|a| a.status.auth_state == AccountAuthState::NotConnected)
        });

        backend.probe_provider_account(conn_gen, ollama_id.clone());
        pump(&mut view_state, &|s| {
            s.probing_account_id.is_none()
                && s.accounts
                    .iter()
                    .find(|a| a.account.id == ollama_id)
                    .is_some_and(|a| {
                        a.status.auth_state == AccountAuthState::Error
                            && a.status.error_message.is_some()
                    })
        });

        let claude_bin = bin_dir.join("claude");
        std::fs::write(
            &claude_bin,
            r#"#!/bin/sh
set -eu
[ "$1" = "auth" ] && [ "$2" = "status" ]
if [ -f "$CLAUDE_CONFIG_DIR/authenticated" ]; then
  printf '{"loggedIn":true,"authMethod":"claude.ai","apiKeySource":"none","apiProvider":"firstParty","accountUuid":"acct-gpui-1","email":"gpui@example.com","configDirectory":"%s"}\n' "$CLAUDE_CONFIG_DIR"
  exit 0
fi
printf '{"loggedIn":false,"authMethod":"none","apiKeySource":"none","apiProvider":"firstParty","configDirectory":"%s"}\n' "$CLAUDE_CONFIG_DIR"
exit 1
"#,
        )
        .unwrap();
        std::fs::set_permissions(&claude_bin, std::fs::Permissions::from_mode(0o755)).unwrap();

        backend.probe_provider_account(conn_gen, claude_id.clone());
        pump(&mut view_state, &|s| {
            s.probing_account_id.is_none()
                && s.accounts
                    .iter()
                    .find(|a| a.account.id == claude_id)
                    .is_some_and(|a| a.status.auth_state == AccountAuthState::NeedsLogin)
        });
        let rows_needs = view_state.provider_toggle_rows();
        let claude_needs = rows_needs.iter().find(|r| r.id == "claude").unwrap();
        assert!(claude_needs.needs_login);
        assert_eq!(
            claude_needs.reauth_account_id.as_deref(),
            Some(claude_id.as_str())
        );
        let _ = render_provider_accounts_settings(
            &view_state,
            ThemePalette::for_mode(crate::theme::ThemeMode::Dark),
            |_| {},
        );

        std::fs::write(
            data_dir
                .join("profiles")
                .join(&claude_id)
                .join("authenticated"),
            "1",
        )
        .unwrap();
        backend.probe_provider_account(conn_gen, claude_id.clone());
        pump(&mut view_state, &|s| {
            s.probing_account_id.is_none()
                && s.accounts
                    .iter()
                    .find(|a| a.account.id == claude_id)
                    .is_some_and(|a| {
                        a.status.auth_state == AccountAuthState::Ready
                            && a.status.account_email.as_deref() == Some("gpui@example.com")
                            && a.status.error_message.is_none()
                    })
        });
        let rows_ready = view_state.provider_toggle_rows();
        let claude_ready = rows_ready.iter().find(|r| r.id == "claude").unwrap();
        assert!(!claude_ready.needs_login);
        assert!(claude_ready.reauth_account_id.is_none());
        let _ = render_provider_accounts_settings(
            &view_state,
            ThemePalette::for_mode(crate::theme::ThemeMode::Light),
            |_| {},
        );
    }

    #[test]
    fn cli_update_row_stays_hidden_when_capability_is_off() {
        let mut state = ProviderAccountsViewState {
            cli_update_available: false,
            ..Default::default()
        };
        state.cli_updates.insert(
            "claude".to_string(),
            ProviderCliUpdateStatus {
                provider: "claude".to_string(),
                installed: true,
                current_version: Some("1.0.0".to_string()),
                latest_version: None,
                new_version_available: None,
                check_status: None,
                latest_published_at: None,
                checked_at: None,
                install_method: None,
                executable_path: None,
                state: ProviderCliUpdateState::Idle,
                last_update: None,
                af_reinstall_needed: false,
                af_reinstall_roots: Some(Vec::new()),
                auto_update: None,
                post_update_check: None,
            },
        );
        assert!(visible_provider_cli_update(&state, "claude").is_none());

        state.cli_update_available = true;
        assert!(visible_provider_cli_update(&state, "claude").is_some());
    }

    #[test]
    fn take_unfetched_cli_update_providers_dedups_per_generation_and_resets() {
        let mut state = ProviderAccountsViewState {
            cli_update_available: true,
            installed_providers: vec![
                ProviderInfo {
                    id: "claude".to_string(),
                    display_name: "Claude".to_string(),
                    capabilities: Default::default(),
                    models: Vec::new(),
                    dropped_models: None,
                },
                ProviderInfo {
                    id: "codex".to_string(),
                    display_name: "Codex".to_string(),
                    capabilities: Default::default(),
                    models: Vec::new(),
                    dropped_models: None,
                },
            ],
            ..Default::default()
        };
        assert_eq!(
            state.take_unfetched_cli_update_providers(1),
            vec!["claude".to_string(), "codex".to_string()]
        );
        assert!(state.take_unfetched_cli_update_providers(1).is_empty());
        assert_eq!(
            state.take_unfetched_cli_update_providers(2),
            vec!["claude".to_string(), "codex".to_string()]
        );
        state.cli_update_available = false;
        assert!(state.take_unfetched_cli_update_providers(2).is_empty());
        state.cli_update_available = true;
        assert_eq!(
            state.take_unfetched_cli_update_providers(2),
            vec!["claude".to_string(), "codex".to_string()]
        );
    }

    #[test]
    fn apply_cli_update_loaded_preserves_error_on_background_fetch() {
        let mut state = ProviderAccountsViewState::default();
        state.cli_update_errors.insert(
            "claude".to_string(),
            "진행 중인 af 작업이 있어 업데이트를 미뤘습니다 (af_run_active)".to_string(),
        );
        let status = ProviderCliUpdateStatus {
            provider: "claude".to_string(),
            installed: true,
            current_version: Some("1.0.0".to_string()),
            latest_version: None,
            new_version_available: None,
            check_status: None,
            latest_published_at: None,
            checked_at: None,
            install_method: None,
            executable_path: None,
            state: ProviderCliUpdateState::Idle,
            last_update: None,
            af_reinstall_needed: false,
            af_reinstall_roots: Some(Vec::new()),
            auto_update: None,
            post_update_check: None,
        };
        state.cli_update_pending_confirm = Some("codex".to_string());
        state.apply_cli_update_loaded("claude".to_string(), Ok(status.clone()), false);
        assert_eq!(state.cli_update_pending_confirm.as_deref(), Some("codex"));
        assert!(state.cli_update_errors.contains_key("claude"));
        assert_eq!(state.cli_updates.get("claude"), Some(&status));

        state.cli_update_pending_confirm = Some("claude".to_string());
        state.apply_cli_update_loaded("claude".to_string(), Ok(status), true);
        assert!(state.cli_update_pending_confirm.is_none());
        assert!(!state.cli_update_errors.contains_key("claude"));

        state
            .cli_auto_update_errors
            .insert("claude".to_string(), "저장 실패: offline".to_string());
        assert!(!state.cli_update_errors.contains_key("claude"));
        state.cli_update_pending_confirm = Some("claude".to_string());
        state.cli_auto_update_pending_consent = Some("claude".to_string());
        state.set_server_connected(false);
        assert!(!state.server_connected);
        assert!(state.cli_update_pending_confirm.is_none());
        assert!(state.cli_auto_update_pending_consent.is_none());
    }

    #[test]
    fn account_scoped_auth_expiry_does_not_taint_other_accounts_or_provider() {
        let mut state = ProviderAccountsViewState {
            accounts: vec![
                mk_acct("cx-1", "codex", "계정 1", AccountAuthState::Ready, true),
                mk_acct("cx-2", "codex", "계정 2", AccountAuthState::Ready, true),
            ],
            ..Default::default()
        };
        state.mark_account_auth_expired("cx-2");
        assert!(state.is_account_auth_expired("cx-2"));
        assert!(!state.is_account_auth_expired("cx-1"));
        assert!(!state.provider_reauth_state("codex").0);

        state.clear_account_auth_expired("cx-2");
        assert!(!state.is_account_auth_expired("cx-2"));
    }

    #[test]
    fn validate_account_alias_enforces_length_uniqueness_and_cross_service_allowance() {
        let mut cx1 = mk_acct("cx-1", "codex", "계정 1", AccountAuthState::Ready, true);
        cx1.account.default_display_number = Some(1);
        cx1.account.display_alias = Some("노을".to_string());
        let mut cx2 = mk_acct("cx-2", "codex", "", AccountAuthState::Ready, true);
        cx2.account.default_display_number = Some(2);
        let mut cl1 = mk_acct("cl-1", "claude", "계정 1", AccountAuthState::Ready, true);
        cl1.account.default_display_number = Some(1);
        let codex_items = vec![&cx1, &cx2];
        let claude_items = vec![&cl1];

        assert_eq!(
            validate_account_alias(
                "   ",
                Some(&cx2),
                &codex_items,
                crate::ui_components::nara::NaraDisplayLang::Ko
            ),
            Ok((None, "계정 2".to_string()))
        );
        assert_eq!(
            validate_account_alias(
                "  아침   작업  ",
                Some(&cx2),
                &codex_items,
                crate::ui_components::nara::NaraDisplayLang::Ko
            ),
            Ok((Some("아침 작업".to_string()), "아침 작업".to_string()))
        );
        assert!(
            validate_account_alias(
                "노을",
                Some(&cx2),
                &codex_items,
                crate::ui_components::nara::NaraDisplayLang::Ko
            )
            .is_err()
        );
        assert!(
            validate_account_alias(
                "계정 1",
                Some(&cx2),
                &codex_items,
                crate::ui_components::nara::NaraDisplayLang::Ko
            )
            .is_err()
        );
        assert!(
            validate_account_alias(
                "가나다라마바사아자차카타파하호",
                Some(&cx2),
                &codex_items,
                crate::ui_components::nara::NaraDisplayLang::Ko
            )
            .is_err()
        );
        assert_eq!(
            validate_account_alias(
                "노을",
                Some(&cl1),
                &claude_items,
                crate::ui_components::nara::NaraDisplayLang::Ko
            ),
            Ok((Some("노을".to_string()), "노을".to_string()))
        );
        assert_eq!(effective_account_display_name(&cx1, &codex_items), "노을");
        assert_eq!(effective_account_display_name(&cx2, &codex_items), "계정 2");
    }

    #[test]
    fn classify_account_recovery_distinguishes_expired_transient_mismatch_and_unsupported() {
        let mut expired = mk_acct(
            "cl-2",
            "claude",
            "계정 2",
            AccountAuthState::NeedsLogin,
            true,
        );
        expired.account.display_alias = Some("노을".to_string());
        expired.status.failure_class = Some("cli_auth_expired".to_string());
        let g1 = classify_account_recovery(
            &expired,
            "Claude",
            &[&expired],
            false,
            false,
            1,
            crate::ui_components::nara::NaraDisplayLang::Ko,
        )
        .unwrap();
        assert_eq!(g1.kind, ProviderAccountRecoveryKind::LoginExpired);
        assert!(g1.allow_cli_relogin);
        assert!(g1.title.contains("노을"));

        let mut transient = mk_acct("cl-1", "claude", "계정 1", AccountAuthState::Ready, true);
        transient.status.failure_class = Some("auth_check_delayed".to_string());
        let g2 = classify_account_recovery(
            &transient,
            "Claude",
            &[&transient],
            false,
            false,
            1,
            crate::ui_components::nara::NaraDisplayLang::Ko,
        )
        .unwrap();
        assert_eq!(g2.kind, ProviderAccountRecoveryKind::Transient);
        assert!(!g2.allow_cli_relogin);

        let mut mismatch = mk_acct("cx-1", "codex", "계정 1", AccountAuthState::Ready, true);
        mismatch.status.failure_class = Some("account_org_mismatch".to_string());
        let g3 = classify_account_recovery(
            &mismatch,
            "Codex",
            &[&mismatch],
            false,
            false,
            1,
            crate::ui_components::nara::NaraDisplayLang::Ko,
        )
        .unwrap();
        assert_eq!(g3.kind, ProviderAccountRecoveryKind::AccountMismatch);
        assert!(!g3.allow_cli_relogin);

        let mut unsupported = mk_acct("ag-2", "agy", "계정 2", AccountAuthState::Ready, true);
        unsupported.status.verification_state = Some(AccountVerificationState::Unsupported);
        let g4 = classify_account_recovery(
            &unsupported,
            "AGY",
            &[&unsupported],
            false,
            false,
            1,
            crate::ui_components::nara::NaraDisplayLang::Ko,
        )
        .unwrap();
        assert_eq!(g4.kind, ProviderAccountRecoveryKind::Unsupported);
        assert!(!g4.allow_cli_relogin);
    }

    #[test]
    fn impact_snapshot_changed_detects_blocking_work_and_affected_project_deltas() {
        let base = ProviderAccountImpactResponse {
            account_id: "cx-1".to_string(),
            provider: "codex".to_string(),
            affected_projects: vec![desk_protocol::ProviderAccountImpactProject {
                project_id: "p1".to_string(),
                name: "Demo".to_string(),
            }],
            affected_scheduled_jobs: Vec::new(),
            affected_automations: Vec::new(),
            blocking_work: desk_protocol::ProviderAccountImpactBlockingWork {
                running_turns: 0,
                pending_approvals: 0,
            },
            preserved_records: desk_protocol::ProviderAccountImpactPreservedRecords {
                session_count: 2,
                usage_record_count: Some(5),
                usage_records_preserved: true,
            },
            capabilities: desk_protocol::ProviderAccountImpactCapabilities {
                individual_logout_supported: true,
                disconnect_supported: true,
            },
        };
        assert!(!impact_snapshot_changed(&base, &base));

        let mut with_running = base.clone();
        with_running.blocking_work.running_turns = 1;
        assert!(impact_snapshot_changed(&base, &with_running));

        let mut with_extra_project = base.clone();
        with_extra_project
            .affected_projects
            .push(desk_protocol::ProviderAccountImpactProject {
                project_id: "p2".to_string(),
                name: "Next".to_string(),
            });
        assert!(impact_snapshot_changed(&base, &with_extra_project));

        let mut state = ProviderAccountsViewState {
            pending_impact: Some(AccountImpactDialogState {
                request: 2,
                account_id: base.account_id.clone(),
                mode: AccountImpactActionMode::Disconnect,
                loading: false,
                submitting: true,
                impact: Some(base),
                error: None,
            }),
            ..Default::default()
        };
        assert!(!state.finish_impact(1, &Ok(())));
        assert!(state.finish_impact(2, &Err("connection lost".into())));
        assert!(!state.finish_impact(1, &Ok(())));
        let dialog = state.pending_impact.as_mut().unwrap();
        assert_eq!(dialog.error.as_deref(), Some("connection lost"));
        assert!(!dialog.submitting);
        dialog.request = 3;
        dialog.submitting = true;
        assert!(state.finish_impact(3, &Ok(())));
        assert!(state.pending_impact.is_none());
    }

    #[test]
    fn billing_inactive_and_limit_exhausted_copy_reflect_auto_rotate_and_usable_count() {
        let mut billing = mk_acct(
            "fc-1",
            "fourth_cli",
            "계정 1",
            AccountAuthState::Ready,
            true,
        );
        billing.status.failure_class = Some("billing_inactive".to_string());
        let usable = mk_acct(
            "fc-2",
            "fourth_cli",
            "계정 2",
            AccountAuthState::Ready,
            true,
        );

        let g_on = classify_account_recovery(
            &billing,
            "Fourth CLI",
            &[&billing, &usable],
            false,
            true,
            1,
            crate::ui_components::nara::NaraDisplayLang::Ko,
        )
        .expect("billing guide on");
        assert_eq!(g_on.kind, ProviderAccountRecoveryKind::BillingInactive);
        assert!(g_on.detail.contains("남은 계정으로 실행"));
        assert!(!g_on.allow_cli_relogin);

        let g_off = classify_account_recovery(
            &billing,
            "Fourth CLI",
            &[&billing, &usable],
            false,
            false,
            1,
            crate::ui_components::nara::NaraDisplayLang::Ko,
        )
        .expect("billing guide off");
        assert!(g_off.detail.contains("직접 선택하세요"));

        let g_zero = classify_account_recovery(
            &billing,
            "Fourth CLI",
            &[&billing],
            false,
            true,
            0,
            crate::ui_components::nara::NaraDisplayLang::Ko,
        )
        .expect("billing guide zero");
        assert!(g_zero.detail.contains("사용 가능한 계정 없음"));
        assert!(!g_zero.detail.contains("남은 계정으로 실행"));

        let mut limited = mk_acct(
            "fc-3",
            "fourth_cli",
            "계정 3",
            AccountAuthState::Ready,
            true,
        );
        limited.status.failure_class = Some("subscription_limit_exhausted".to_string());
        let lim_on = classify_account_recovery(
            &limited,
            "Fourth CLI",
            &[&limited, &usable],
            false,
            true,
            1,
            crate::ui_components::nara::NaraDisplayLang::Ko,
        )
        .expect("limit guide on");
        assert!(lim_on.detail.contains("남은 계정으로 자동 전환됩니다"));
        let lim_off = classify_account_recovery(
            &limited,
            "Fourth CLI",
            &[&limited, &usable],
            false,
            false,
            1,
            crate::ui_components::nara::NaraDisplayLang::Ko,
        )
        .expect("limit guide off");
        assert!(
            lim_off
                .detail
                .contains("다른 계정으로 자동 전환하지 않습니다")
        );
        let lim_zero = classify_account_recovery(
            &limited,
            "Fourth CLI",
            &[&limited],
            false,
            true,
            0,
            crate::ui_components::nara::NaraDisplayLang::Ko,
        )
        .expect("limit guide zero");
        assert!(
            lim_zero
                .detail
                .contains("다른 계정으로 자동 전환하지 않습니다")
        );

        let mut two_accounts = ProviderAccountsViewState {
            accounts: vec![billing.clone(), usable],
            ..Default::default()
        };
        assert_eq!(
            two_accounts.usable_account_count_for_provider("fourth_cli"),
            1
        );
        assert!(two_accounts.has_billing_inactive_account_for_provider("fourth_cli"));
        assert!(!two_accounts.should_show_no_usable_accounts_danger("fourth_cli"));
        assert_eq!(
            two_accounts
                .active_account_ids_by_provider()
                .get("fourth_cli")
                .map(String::as_str),
            Some("fc-2")
        );

        two_accounts.accounts.pop();
        assert_eq!(
            two_accounts.usable_account_count_for_provider("fourth_cli"),
            0
        );
        assert!(two_accounts.should_show_no_usable_accounts_danger("fourth_cli"));
        assert!(
            !two_accounts
                .active_account_ids_by_provider()
                .contains_key("fourth_cli")
        );
    }

    #[test]
    fn owner_auto_rotate_gates_on_capabilities_and_kill_switch_and_emits_minimal_patches() {
        let mut state = ProviderAccountsViewState::default();
        let full_caps = ProviderAccountCapabilities {
            official_login: true,
            identity_verification: true,
            isolated_multi_profile: true,
            individual_logout: false,
            concurrent_multi_account: false,
            per_account_usage_source: false,
            latest_version_check: false,
            opt_in_auto_update: false,
        };
        let partial_caps = ProviderAccountCapabilities {
            official_login: true,
            identity_verification: false,
            isolated_multi_profile: false,
            ..full_caps
        };
        state
            .account_capabilities_by_provider
            .insert("fourth_cli".to_string(), full_caps);
        state
            .account_capabilities_by_provider
            .insert("agy".to_string(), partial_caps);
        state.sync_from_settings(&serde_json::json!({
            "providers": {
                "default": "fourth_cli",
                "accountFailover": {
                    "fourth_cli": {
                        "ownerAutoRotate": true,
                        "proactiveSwitchRemainingPct": 15,
                        "autoSwitchOnLimit": true,
                        "backupAccountIds": ["fc-2"],
                        "customKey": "drop-me"
                    },
                    "agy": {
                        "ownerAutoRotate": true,
                        "proactiveSwitchRemainingPct": 15
                    }
                }
            }
        }));
        assert_eq!(
            state.owner_auto_rotate_support("fourth_cli"),
            OwnerAutoRotateSupport::Supported
        );
        assert!(state.effective_owner_auto_rotate_for("fourth_cli"));
        assert_eq!(
            state.owner_auto_rotate_support("agy"),
            OwnerAutoRotateSupport::Unsupported
        );
        assert!(!state.effective_owner_auto_rotate_for("agy"));
        assert_eq!(
            state.owner_auto_rotate_support("unknown_cli"),
            OwnerAutoRotateSupport::Unsupported
        );

        state.is_b_off = true;
        assert_eq!(
            state.owner_auto_rotate_support("fourth_cli"),
            OwnerAutoRotateSupport::DisabledByKillSwitch
        );
        assert!(!state.effective_owner_auto_rotate_for("fourth_cli"));
        state.is_b_off = false;

        let patch = state
            .provider_account_failover_patch("fourth_cli", true, None)
            .expect("valid patch");
        let entry = &patch["providers"]["accountFailover"]["fourth_cli"];
        assert_eq!(entry["ownerAutoRotate"], serde_json::json!(true));
        assert_eq!(
            entry["proactiveSwitchRemainingPct"],
            serde_json::Value::Null
        );
        assert!(entry.get("customKey").is_none());
        assert!(entry.get("backupAccountIds").is_none());
        assert!(entry.get("autoSwitchOnLimit").is_none());

        let pct_patch = state
            .provider_account_failover_proactive_pct_patch("fourth_cli", Some(20))
            .expect("valid pct patch");
        let pct_entry = &pct_patch["providers"]["accountFailover"]["fourth_cli"];
        assert_eq!(
            pct_entry["proactiveSwitchRemainingPct"],
            serde_json::json!(20)
        );
        assert!(pct_entry.get("ownerAutoRotate").is_none());
    }

    #[test]
    fn take_unfetched_cli_update_providers_includes_synthetic_registered_provider() {
        let mut state = ProviderAccountsViewState {
            cli_update_available: true,
            registry: desk_protocol::ProviderRegistry::new(vec![
                desk_protocol::ProviderDescriptorDto {
                    id: "acme-ai".to_string(),
                    display_name: "Acme AI".to_string(),
                    enabled: true,
                    ..Default::default()
                },
            ]),
            installed_providers: vec![
                ProviderInfo {
                    id: "acme-ai".to_string(),
                    display_name: "Acme AI".to_string(),
                    capabilities: Default::default(),
                    models: Vec::new(),
                    dropped_models: None,
                },
                ProviderInfo {
                    id: "unregistered".to_string(),
                    display_name: "Unregistered".to_string(),
                    capabilities: Default::default(),
                    models: Vec::new(),
                    dropped_models: None,
                },
            ],
            ..Default::default()
        };
        assert_eq!(
            state.take_unfetched_cli_update_providers(1),
            vec!["acme-ai".to_string()]
        );
        assert!(state.take_unfetched_cli_update_providers(1).is_empty());
    }

    #[test]
    fn provider_catalog_meta_only_emits_server_provided_fields() {
        let mut empty = ProviderAccountsViewState {
            registry: desk_protocol::ProviderRegistry::new(vec![
                desk_protocol::ProviderDescriptorDto {
                    id: "claude".into(),
                    display_name: "Claude".into(),
                    ..Default::default()
                },
            ]),
            ..Default::default()
        };
        assert!(empty.provider_catalog_meta_parts("claude").is_empty());
        assert!(!empty.provider_supports_cli_auto_update("claude"));
        empty.account_capabilities_by_provider.insert(
            "claude".into(),
            desk_protocol::ProviderAccountCapabilities::DEFAULT_DISABLED,
        );
        assert!(empty.provider_catalog_meta_parts("claude").is_empty());

        let populated = ProviderAccountsViewState {
            registry: desk_protocol::ProviderRegistry::new(vec![
                desk_protocol::ProviderDescriptorDto {
                    id: "codex".into(),
                    display_name: "Codex".into(),
                    capabilities: desk_protocol::ProviderCapabilitiesDto {
                        per_account_usage_source: Some(true),
                        opt_in_auto_update: Some(false),
                        ..Default::default()
                    },
                    min_usage_interval_secs: Some(60),
                    ..Default::default()
                },
                desk_protocol::ProviderDescriptorDto {
                    id: "zero".into(),
                    display_name: "Zero".into(),
                    min_usage_interval_secs: Some(0),
                    ..Default::default()
                },
            ]),
            ..Default::default()
        };
        assert_eq!(
            populated.provider_catalog_meta_parts("codex"),
            vec!["계정별 사용량", "확인 간격 최소 60초", "수동 업데이트"]
        );
        assert!(populated.provider_catalog_meta_parts("zero").is_empty());

        let mut priority = ProviderAccountsViewState {
            registry: desk_protocol::ProviderRegistry::new(vec![
                desk_protocol::ProviderDescriptorDto {
                    id: "codex".into(),
                    display_name: "Codex".into(),
                    capabilities: desk_protocol::ProviderCapabilitiesDto {
                        latest_version_check: Some(false),
                        opt_in_auto_update: Some(true),
                        ..Default::default()
                    },
                    ..Default::default()
                },
            ]),
            ..Default::default()
        };
        priority.account_capabilities_by_provider.insert(
            "codex".into(),
            desk_protocol::ProviderAccountCapabilities {
                latest_version_check: true,
                opt_in_auto_update: false,
                ..desk_protocol::ProviderAccountCapabilities::DEFAULT_DISABLED
            },
        );
        assert!(!priority.provider_supports_cli_lookup("codex"));
        assert!(priority.provider_supports_cli_auto_update("codex"));
    }
}
