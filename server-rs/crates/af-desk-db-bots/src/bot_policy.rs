use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

pub const GENERAL_APPROVAL_TTL_SEC: u64 = 600;
pub const HIGH_RISK_APPROVAL_TTL_SEC: u64 = 300;
pub const COMPUTER_APP_CAPABILITY: &str = "computer.app";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionClass {
    ReadLocal,
    ReadRemoteVerified,
    ReadRemote,
    DraftLocal,
    WriteScoped,
    WriteExternal,
    Send,
    Financial,
    Destructive,
    BotContact,
    CredentialFill,
    AfDelegate,
}

impl ActionClass {
    pub const ALL: [Self; 12] = [
        Self::ReadLocal,
        Self::ReadRemoteVerified,
        Self::ReadRemote,
        Self::DraftLocal,
        Self::WriteScoped,
        Self::WriteExternal,
        Self::Send,
        Self::Financial,
        Self::Destructive,
        Self::BotContact,
        Self::CredentialFill,
        Self::AfDelegate,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ReadLocal => "read_local",
            Self::ReadRemoteVerified => "read_remote_verified",
            Self::ReadRemote => "read_remote",
            Self::DraftLocal => "draft_local",
            Self::WriteScoped => "write_scoped",
            Self::WriteExternal => "write_external",
            Self::Send => "send",
            Self::Financial => "financial",
            Self::Destructive => "destructive",
            Self::BotContact => "bot_contact",
            Self::CredentialFill => "credential_fill",
            Self::AfDelegate => "af_delegate",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "read_local" => Some(Self::ReadLocal),
            "read_remote_verified" => Some(Self::ReadRemoteVerified),
            "read_remote" => Some(Self::ReadRemote),
            "draft_local" => Some(Self::DraftLocal),
            "write_scoped" => Some(Self::WriteScoped),
            "write_external" => Some(Self::WriteExternal),
            "send" => Some(Self::Send),
            "financial" => Some(Self::Financial),
            "destructive" => Some(Self::Destructive),
            "bot_contact" => Some(Self::BotContact),
            "credential_fill" => Some(Self::CredentialFill),
            "af_delegate" => Some(Self::AfDelegate),
            _ => None,
        }
    }
}

impl fmt::Display for ActionClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolRoute {
    Host,
    McpNative,
    LocalShim,
    AfDelegate,
}

impl ToolRoute {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Host => "host",
            Self::McpNative => "mcp_native",
            Self::LocalShim => "local_shim",
            Self::AfDelegate => "af_delegate",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum AutonomyLevel {
    L0 = 0,
    L1 = 1,
    L2 = 2,
    L3 = 3,
}

impl AutonomyLevel {
    pub const ALL: [Self; 4] = [Self::L0, Self::L1, Self::L2, Self::L3];

    pub const fn as_u8(self) -> u8 {
        self as u8
    }

    pub const fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::L0),
            1 => Some(Self::L1),
            2 => Some(Self::L2),
            3 => Some(Self::L3),
            _ => None,
        }
    }
}

impl Serialize for AutonomyLevel {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u8(self.as_u8())
    }
}

impl<'de> Deserialize<'de> for AutonomyLevel {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let v = u8::deserialize(deserializer)?;
        Self::from_u8(v).ok_or_else(|| serde::de::Error::custom("autonomyLevel must be 0..=3"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BotState {
    Active,
    Paused,
    Estopped,
    Archived,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ExternalBotAvailability {
    Ready,
    QuotaCooldown {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resets_at: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        window_id: Option<String>,
    },
    SubscriptionSuspended {
        reason_code: String,
    },
    AuthExpired,
    PairingRevoked,
    CliMissing,
}

impl ExternalBotAvailability {
    pub const fn is_ready(&self) -> bool {
        matches!(self, Self::Ready)
    }

    pub const fn skip_outcome(&self) -> Option<&'static str> {
        match self {
            Self::Ready => None,
            Self::QuotaCooldown { .. } => Some("skipped_quota"),
            Self::SubscriptionSuspended { .. } => Some("skipped_subscription"),
            Self::AuthExpired => Some("skipped_auth"),
            Self::PairingRevoked => Some("skipped_revoked"),
            Self::CliMissing => Some("skipped_cli_missing"),
        }
    }

    pub const fn error_code(&self) -> Option<&'static str> {
        match self {
            Self::Ready => None,
            Self::QuotaCooldown { .. } => Some("usage_limit_reached"),
            Self::SubscriptionSuspended { .. } => Some("billing_inactive"),
            Self::AuthExpired => Some("auth_required"),
            Self::PairingRevoked => Some("pairing_revoked"),
            Self::CliMissing => Some("cli_missing"),
        }
    }

    pub const fn can_execute(bot_state: BotState, availability: &Self) -> bool {
        matches!(bot_state, BotState::Active) && availability.is_ready()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetKind {
    Path,
    Origin,
    Connector,
    Recipient,
    Bot,
    Repo,
    App,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionTarget {
    pub kind: TargetKind,
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub element_sha256: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionAmount {
    pub currency: [u8; 3],
    pub minor: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolEnvelopeV1 {
    pub action_id: String,
    pub bot_id: String,
    pub run_id: String,
    pub chain_id: String,
    pub tool: String,
    pub class: ActionClass,
    pub route: ToolRoute,
    pub reversible: Option<bool>,
    pub target: ActionTarget,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amount: Option<ActionAmount>,
    pub payload_sha256: String,
    pub taint: bool,
    pub policy_epoch: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binding_generation: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_manifest_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_room_handoff: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotCapability {
    pub bot_id: String,
    pub capability: String,
    pub scope_json: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotConnection {
    pub bot_id: String,
    pub connector_id: String,
    pub tool_manifest_sha256: String,
    pub verified_read_only: bool,
    pub vault_ref: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GuardMode {
    AskEveryTime,
    DailyAllowance,
    Deny,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotGuard {
    pub bot_id: String,
    pub guard: String,
    pub mode: GuardMode,
    pub daily_cap: Option<u64>,
    pub per_action_cap_minor: Option<u64>,
    pub tz: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CredentialGrant {
    pub bot_id: String,
    pub credential_id: String,
    pub origin: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisteredTool {
    pub tool: String,
    pub class: ActionClass,
    pub reversible: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route: Option<ToolRoute>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connector_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guard_key: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PolicySnapshot {
    pub bot_id: String,
    pub bot_state: BotState,
    pub autonomy_level: AutonomyLevel,
    pub policy_epoch: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binding_generation: Option<u64>,
    pub estop: bool,
    pub chain_authority_ceiling: AutonomyLevel,
    pub capabilities: Vec<BotCapability>,
    pub connections: Vec<BotConnection>,
    pub guards: Vec<BotGuard>,
    #[serde(default)]
    pub guard_remaining_by_key: BTreeMap<String, u64>,
    #[serde(default)]
    pub known_recipients: Vec<String>,
    #[serde(default)]
    pub scoped_write_external_targets: Vec<String>,
    #[serde(default)]
    pub allowed_repos: Vec<String>,
    #[serde(default)]
    pub credential_grants: Vec<CredentialGrant>,
    #[serde(default)]
    pub registered_tools: Vec<RegisteredTool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecisionEffect {
    Allow = 0,
    Ask = 1,
    Deny = 2,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PolicyDecision {
    pub effect: DecisionEffect,
    pub reason_code: String,
    pub effective_class: ActionClass,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_ttl_sec: Option<u64>,
}

impl PolicyDecision {
    fn allow(reason_code: impl Into<String>, effective_class: ActionClass) -> Self {
        Self {
            effect: DecisionEffect::Allow,
            reason_code: reason_code.into(),
            effective_class,
            approval_ttl_sec: None,
        }
    }

    fn ask(
        reason_code: impl Into<String>,
        effective_class: ActionClass,
        approval_ttl_sec: u64,
    ) -> Self {
        Self {
            effect: DecisionEffect::Ask,
            reason_code: reason_code.into(),
            effective_class,
            approval_ttl_sec: Some(approval_ttl_sec),
        }
    }

    fn deny(reason_code: impl Into<String>, effective_class: ActionClass) -> Self {
        Self {
            effect: DecisionEffect::Deny,
            reason_code: reason_code.into(),
            effective_class,
            approval_ttl_sec: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WriteScopeResult {
    InScope,
    OutOfScope,
    InvalidFailClosed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ToolClassification {
    effective_class: ActionClass,
    guard_key: Option<String>,
    secondary_guard_keys: Vec<String>,
    write_scope_status: Option<WriteScopeResult>,
}

fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_valid_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 128
}

fn is_valid_guard_key(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.is_empty() || bytes.len() > 128 {
        return false;
    }
    let first_ok = bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit();
    first_ok
        && bytes[1..].iter().all(|&b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b':' | b'_' | b'-')
        })
}

fn is_high_risk_guard_key(guard: &str) -> bool {
    let lower = guard.to_ascii_lowercase();
    lower == "financial"
        || lower == "destructive"
        || lower.starts_with("financial:")
        || lower.starts_with("destructive:")
}

fn validate_envelope(env: &ToolEnvelopeV1) -> bool {
    if !is_valid_id(&env.action_id)
        || !is_valid_id(&env.bot_id)
        || !is_valid_id(&env.run_id)
        || !is_valid_id(&env.chain_id)
        || !is_valid_id(&env.tool)
    {
        return false;
    }
    if env.target.value.is_empty() || env.target.value.len() > 2048 {
        return false;
    }
    if env
        .target
        .url_sha256
        .as_deref()
        .is_some_and(|h| !is_valid_sha256_hex(h))
    {
        return false;
    }
    if env
        .target
        .element_sha256
        .as_deref()
        .is_some_and(|h| !is_valid_sha256_hex(h))
    {
        return false;
    }
    if !is_valid_sha256_hex(&env.payload_sha256) {
        return false;
    }
    if env.policy_epoch < 1 {
        return false;
    }
    if env.binding_generation.is_some_and(|g| g < 1) {
        return false;
    }
    if env
        .schema_sha256
        .as_deref()
        .is_some_and(|h| !is_valid_sha256_hex(h))
    {
        return false;
    }
    if env
        .tool_manifest_sha256
        .as_deref()
        .is_some_and(|h| !is_valid_sha256_hex(h))
    {
        return false;
    }
    if env
        .credential_id
        .as_deref()
        .is_some_and(|id| !is_valid_id(id))
    {
        return false;
    }
    if let Some(amt) = &env.amount
        && !amt.currency.iter().all(u8::is_ascii_alphabetic)
    {
        return false;
    }
    true
}

fn validate_snapshot(snap: &PolicySnapshot) -> bool {
    if !is_valid_id(&snap.bot_id) || snap.policy_epoch < 1 {
        return false;
    }
    if snap.binding_generation.is_some_and(|g| g < 1) {
        return false;
    }
    for cap in &snap.capabilities {
        if !is_valid_id(&cap.bot_id)
            || !is_valid_id(&cap.capability)
            || cap.scope_json.len() < 2
            || cap.scope_json.len() > 16384
        {
            return false;
        }
    }
    for conn in &snap.connections {
        if !is_valid_id(&conn.bot_id)
            || !is_valid_id(&conn.connector_id)
            || !is_valid_sha256_hex(&conn.tool_manifest_sha256)
        {
            return false;
        }
    }
    for guard in &snap.guards {
        if !is_valid_id(&guard.bot_id)
            || !is_valid_guard_key(&guard.guard)
            || guard.tz.is_empty()
            || guard.tz.len() > 64
        {
            return false;
        }
        if is_high_risk_guard_key(&guard.guard) && guard.mode == GuardMode::DailyAllowance {
            return false;
        }
        let is_allowance = guard.mode == GuardMode::DailyAllowance;
        let has_valid_cap = guard.daily_cap.is_some_and(|c| c >= 1);
        if is_allowance != has_valid_cap || (guard.daily_cap.is_some() && !is_allowance) {
            return false;
        }
    }
    for tool in &snap.registered_tools {
        if !is_valid_id(&tool.tool) {
            return false;
        }
        if tool
            .schema_sha256
            .as_deref()
            .is_some_and(|h| !is_valid_sha256_hex(h))
        {
            return false;
        }
        if tool
            .connector_id
            .as_deref()
            .is_some_and(|c| !is_valid_id(c))
        {
            return false;
        }
        if tool
            .guard_key
            .as_deref()
            .is_some_and(|k| !is_valid_guard_key(k))
        {
            return false;
        }
    }
    true
}

pub fn normalize_workspace_path(raw_path: &str) -> Option<String> {
    if raw_path.is_empty() || raw_path.contains('\0') || raw_path.contains('\\') {
        return None;
    }
    let trimmed = raw_path.strip_prefix("./").unwrap_or(raw_path);
    if trimmed.is_empty() || trimmed.starts_with('/') {
        return None;
    }
    let mut clean: Vec<&str> = Vec::new();
    for seg in trimmed.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return None;
        }
        clean.push(seg);
    }
    Some(clean.join("/"))
}

fn match_single_segment(pattern: &str, segment: &str) -> bool {
    let pat: Vec<char> = pattern.chars().collect();
    let seg: Vec<char> = segment.chars().collect();
    let m = pat.len();
    let n = seg.len();
    let mut prev = vec![false; n + 1];
    prev[0] = true;
    for i in 1..=m {
        let mut curr = vec![false; n + 1];
        let ch = pat[i - 1];
        if ch == '*' {
            curr[0] = prev[0];
            for j in 1..=n {
                curr[j] = prev[j] || curr[j - 1];
            }
        } else {
            for j in 1..=n {
                if ch == seg[j - 1] {
                    curr[j] = prev[j - 1];
                }
            }
        }
        prev = curr;
    }
    prev[n]
}

pub fn matches_normalized_glob(normalized_path: &str, pattern: &str) -> bool {
    if pattern.is_empty() || pattern.contains('\0') || pattern.contains('\\') {
        return false;
    }
    let clean_pattern = pattern.strip_prefix("./").unwrap_or(pattern);
    if clean_pattern.starts_with('/') {
        return false;
    }
    let pat_segs: Vec<&str> = clean_pattern.split('/').collect();
    if pat_segs
        .iter()
        .any(|s| s.is_empty() || *s == "." || *s == "..")
    {
        return false;
    }
    let path_segs: Vec<&str> = normalized_path.split('/').collect();
    let p_len = pat_segs.len();
    let s_len = path_segs.len();
    let mut prev = vec![false; s_len + 1];
    prev[0] = true;
    for pat in pat_segs.iter().take(p_len) {
        let mut curr = vec![false; s_len + 1];
        if *pat == "**" {
            curr[0] = prev[0];
            for si in 1..=s_len {
                curr[si] = prev[si] || curr[si - 1];
            }
        } else {
            for si in 1..=s_len {
                if prev[si - 1] && match_single_segment(pat, path_segs[si - 1]) {
                    curr[si] = true;
                }
            }
        }
        prev = curr;
    }
    prev[s_len]
}

pub fn extract_write_scope_patterns(scope_json: &str) -> Option<Vec<String>> {
    let parsed: serde_json::Value = serde_json::from_str(scope_json).ok()?;
    let obj = parsed.as_object()?;
    let mut patterns = Vec::new();
    if let Some(glob) = obj.get("glob").and_then(serde_json::Value::as_str) {
        patterns.push(glob.to_string());
    } else if let Some(globs) = obj.get("globs").and_then(serde_json::Value::as_array) {
        if !globs.iter().all(serde_json::Value::is_string) {
            return None;
        }
        for g in globs {
            if let Some(s) = g.as_str() {
                patterns.push(s.to_string());
            }
        }
    } else {
        let prefix = obj.get("prefix").and_then(serde_json::Value::as_str)?;
        let clean_prefix = prefix.trim_end_matches('/');
        if clean_prefix.is_empty() {
            return None;
        }
        patterns.push(format!("{clean_prefix}/**"));
    }
    if patterns.is_empty() {
        None
    } else {
        Some(patterns)
    }
}

pub fn is_valid_bundle_id(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= 255
        && !raw.starts_with('.')
        && !raw.ends_with('.')
        && !raw.contains("..")
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

pub fn extract_computer_app_bundle_ids(scope_json: &str) -> Option<Vec<String>> {
    let parsed: serde_json::Value = serde_json::from_str(scope_json).ok()?;
    let obj = parsed.as_object()?;
    let mut ids = Vec::new();
    if let Some(bundle_ids_val) = obj.get("bundleIds") {
        if let Some(star) = bundle_ids_val.as_str() {
            if star != "*" {
                return None;
            }
            ids.push("*".to_string());
        } else {
            let bundle_ids = bundle_ids_val.as_array()?;
            for entry in bundle_ids {
                let s = entry.as_str()?;
                if s != "*" && !is_valid_bundle_id(s) {
                    return None;
                }
                ids.push(s.to_string());
            }
        }
    } else {
        let bundle_id = obj.get("bundleId").and_then(serde_json::Value::as_str)?;
        if bundle_id != "*" && !is_valid_bundle_id(bundle_id) {
            return None;
        }
        ids.push(bundle_id.to_string());
    }
    Some(ids)
}

fn check_computer_app_scope(
    target_bundle_id: &str,
    capabilities: &[BotCapability],
) -> WriteScopeResult {
    if !is_valid_bundle_id(target_bundle_id) {
        return WriteScopeResult::InvalidFailClosed;
    }
    let app_caps: Vec<&BotCapability> = capabilities
        .iter()
        .filter(|c| c.capability == COMPUTER_APP_CAPABILITY)
        .collect();
    if app_caps.is_empty() {
        return WriteScopeResult::OutOfScope;
    }
    let mut matched = false;
    for cap in app_caps {
        let Some(bundle_ids) = extract_computer_app_bundle_ids(&cap.scope_json) else {
            return WriteScopeResult::InvalidFailClosed;
        };
        if bundle_ids
            .iter()
            .any(|allowed| allowed == "*" || allowed == target_bundle_id)
        {
            matched = true;
        }
    }
    if matched {
        WriteScopeResult::InScope
    } else {
        WriteScopeResult::OutOfScope
    }
}

pub fn is_computer_app_bundle_allowed(capabilities: &[BotCapability], bundle_id: &str) -> bool {
    check_computer_app_scope(bundle_id, capabilities) == WriteScopeResult::InScope
}

pub fn classify_computer_app_write(capabilities: &[BotCapability], bundle_id: &str) -> ActionClass {
    if is_computer_app_bundle_allowed(capabilities, bundle_id) {
        ActionClass::WriteScoped
    } else {
        ActionClass::WriteExternal
    }
}

fn check_write_scope(env: &ToolEnvelopeV1, capabilities: &[BotCapability]) -> WriteScopeResult {
    match env.target.kind {
        TargetKind::Path => {
            let Some(normalized_target) = normalize_workspace_path(&env.target.value) else {
                return WriteScopeResult::InvalidFailClosed;
            };
            let write_caps: Vec<&BotCapability> = capabilities
                .iter()
                .filter(|c| c.capability == "fs.write")
                .collect();
            if write_caps.is_empty() {
                return WriteScopeResult::OutOfScope;
            }
            for cap in write_caps {
                let Some(patterns) = extract_write_scope_patterns(&cap.scope_json) else {
                    return WriteScopeResult::InvalidFailClosed;
                };
                if patterns
                    .iter()
                    .any(|pat| matches_normalized_glob(&normalized_target, pat))
                {
                    return WriteScopeResult::InScope;
                }
            }
            WriteScopeResult::OutOfScope
        }
        TargetKind::App => check_computer_app_scope(&env.target.value, capabilities),
        _ => WriteScopeResult::InvalidFailClosed,
    }
}

fn classify_action(env: &ToolEnvelopeV1, snap: &PolicySnapshot) -> ToolClassification {
    if env.reversible.is_none() {
        return ToolClassification {
            effective_class: ActionClass::Destructive,
            guard_key: None,
            secondary_guard_keys: Vec::new(),
            write_scope_status: None,
        };
    }
    let Some(registered) = snap.registered_tools.iter().find(|t| t.tool == env.tool) else {
        return ToolClassification {
            effective_class: ActionClass::Destructive,
            guard_key: None,
            secondary_guard_keys: Vec::new(),
            write_scope_status: None,
        };
    };

    let mut secondary_guard_keys = vec![registered.class.as_str().to_string()];
    if let Some(gk) = &registered.guard_key {
        secondary_guard_keys.push(gk.clone());
    }

    if env.class != registered.class {
        return ToolClassification {
            effective_class: ActionClass::Destructive,
            guard_key: Some("destructive".to_string()),
            secondary_guard_keys,
            write_scope_status: None,
        };
    }

    if env.reversible == Some(true) && !registered.reversible {
        return ToolClassification {
            effective_class: ActionClass::Destructive,
            guard_key: Some("destructive".to_string()),
            secondary_guard_keys,
            write_scope_status: None,
        };
    }

    if registered
        .route
        .is_some_and(|expected| env.route != expected)
    {
        return ToolClassification {
            effective_class: ActionClass::Destructive,
            guard_key: Some("destructive".to_string()),
            secondary_guard_keys,
            write_scope_status: None,
        };
    }

    if let Some(expected_schema) = &registered.schema_sha256
        && env.schema_sha256.as_deref() != Some(expected_schema.as_str())
    {
        return ToolClassification {
            effective_class: ActionClass::Destructive,
            guard_key: Some("destructive".to_string()),
            secondary_guard_keys,
            write_scope_status: None,
        };
    }

    let mut effective_class = registered.class;
    if let Some(connector_id) = &registered.connector_id {
        let Some(conn) = snap
            .connections
            .iter()
            .find(|c| &c.connector_id == connector_id)
        else {
            return ToolClassification {
                effective_class: ActionClass::Destructive,
                guard_key: Some("destructive".to_string()),
                secondary_guard_keys,
                write_scope_status: None,
            };
        };
        if env.tool_manifest_sha256.as_deref() != Some(conn.tool_manifest_sha256.as_str()) {
            return ToolClassification {
                effective_class: ActionClass::Destructive,
                guard_key: Some("destructive".to_string()),
                secondary_guard_keys,
                write_scope_status: None,
            };
        }
        if effective_class == ActionClass::ReadRemoteVerified && !conn.verified_read_only {
            effective_class = ActionClass::ReadRemote;
        }
    } else if effective_class == ActionClass::ReadRemoteVerified {
        effective_class = ActionClass::ReadRemote;
    }

    if (env.reversible != Some(true) || !registered.reversible)
        && !matches!(
            effective_class,
            ActionClass::Financial
                | ActionClass::Send
                | ActionClass::BotContact
                | ActionClass::CredentialFill
                | ActionClass::AfDelegate
        )
    {
        effective_class = ActionClass::Destructive;
    }

    let mut write_scope_status = None;
    if effective_class == ActionClass::WriteScoped {
        let scope = check_write_scope(env, &snap.capabilities);
        write_scope_status = Some(scope);
        if scope == WriteScopeResult::InvalidFailClosed {
            return ToolClassification {
                effective_class: ActionClass::Destructive,
                guard_key: Some("destructive".to_string()),
                secondary_guard_keys,
                write_scope_status,
            };
        }
        if env.target.kind == TargetKind::App && scope == WriteScopeResult::OutOfScope {
            effective_class = ActionClass::WriteExternal;
        }
    } else if matches!(
        effective_class,
        ActionClass::WriteExternal | ActionClass::ReadLocal
    ) && env.target.kind == TargetKind::App
    {
        let scope = check_computer_app_scope(&env.target.value, &snap.capabilities);
        write_scope_status = Some(scope);
        if scope == WriteScopeResult::InvalidFailClosed {
            return ToolClassification {
                effective_class: ActionClass::Destructive,
                guard_key: Some("destructive".to_string()),
                secondary_guard_keys,
                write_scope_status,
            };
        }
    }

    ToolClassification {
        effective_class,
        guard_key: registered.guard_key.clone(),
        secondary_guard_keys,
        write_scope_status,
    }
}

fn find_matching_guard<'a>(
    snap: &'a PolicySnapshot,
    effective_class: ActionClass,
    guard_key: Option<&str>,
) -> Option<&'a BotGuard> {
    if let Some(gk) = guard_key
        && let Some(exact) = snap.guards.iter().find(|g| g.guard == gk)
    {
        return Some(exact);
    }
    snap.guards
        .iter()
        .find(|g| g.guard == effective_class.as_str())
}

fn find_secondary_deny_guard<'a>(
    snap: &'a PolicySnapshot,
    secondary_keys: &[String],
) -> Option<&'a BotGuard> {
    for key in secondary_keys {
        if let Some(m) = snap
            .guards
            .iter()
            .find(|g| &g.guard == key && g.mode == GuardMode::Deny)
        {
            return Some(m);
        }
    }
    None
}

fn evaluate_level_matrix(
    classified: &ToolClassification,
    effective_level: AutonomyLevel,
    env: &ToolEnvelopeV1,
    snap: &PolicySnapshot,
) -> PolicyDecision {
    let eff = classified.effective_class;
    match eff {
        ActionClass::ReadLocal => {
            if env.target.kind == TargetKind::App {
                if classified.write_scope_status == Some(WriteScopeResult::InScope) {
                    if effective_level >= AutonomyLevel::L1 {
                        PolicyDecision::allow("matrix_read_local", eff)
                    } else {
                        PolicyDecision::ask(
                            "matrix_computer_app_read_l0",
                            eff,
                            GENERAL_APPROVAL_TTL_SEC,
                        )
                    }
                } else {
                    PolicyDecision::ask(
                        "matrix_computer_app_read_out_of_scope",
                        eff,
                        GENERAL_APPROVAL_TTL_SEC,
                    )
                }
            } else {
                PolicyDecision::allow("matrix_read_local", eff)
            }
        }
        ActionClass::ReadRemoteVerified => {
            PolicyDecision::allow("matrix_read_remote_verified", eff)
        }
        ActionClass::ReadRemote => {
            if effective_level >= AutonomyLevel::L1 {
                PolicyDecision::allow("matrix_read_remote_l1", eff)
            } else {
                PolicyDecision::ask("matrix_read_remote_l0", eff, GENERAL_APPROVAL_TTL_SEC)
            }
        }
        ActionClass::DraftLocal => {
            if effective_level >= AutonomyLevel::L1 {
                PolicyDecision::allow("matrix_draft_local_l1", eff)
            } else {
                PolicyDecision::ask("matrix_draft_local_l0", eff, GENERAL_APPROVAL_TTL_SEC)
            }
        }
        ActionClass::WriteScoped => {
            if effective_level >= AutonomyLevel::L2
                && classified.write_scope_status == Some(WriteScopeResult::InScope)
            {
                PolicyDecision::allow("matrix_write_scoped_in_scope", eff)
            } else {
                let reason = if classified.write_scope_status == Some(WriteScopeResult::OutOfScope)
                {
                    "matrix_write_scoped_out_of_scope"
                } else {
                    "matrix_write_scoped_ask"
                };
                PolicyDecision::ask(reason, eff, GENERAL_APPROVAL_TTL_SEC)
            }
        }
        ActionClass::WriteExternal => {
            if classified.write_scope_status == Some(WriteScopeResult::OutOfScope) {
                PolicyDecision::ask(
                    "matrix_computer_app_out_of_scope",
                    eff,
                    GENERAL_APPROVAL_TTL_SEC,
                )
            } else if effective_level >= AutonomyLevel::L3 {
                PolicyDecision::allow("matrix_write_external_l3", eff)
            } else if effective_level == AutonomyLevel::L2
                && snap
                    .scoped_write_external_targets
                    .contains(&env.target.value)
            {
                PolicyDecision::allow("matrix_write_external_l2_scoped", eff)
            } else {
                PolicyDecision::ask("matrix_write_external_ask", eff, GENERAL_APPROVAL_TTL_SEC)
            }
        }
        ActionClass::AfDelegate => {
            if effective_level >= AutonomyLevel::L3 {
                PolicyDecision::allow("matrix_af_delegate_l3", eff)
            } else if effective_level == AutonomyLevel::L2
                && snap.allowed_repos.contains(&env.target.value)
            {
                PolicyDecision::allow("matrix_af_delegate_l2_repo", eff)
            } else {
                PolicyDecision::ask("matrix_af_delegate_ask", eff, GENERAL_APPROVAL_TTL_SEC)
            }
        }
        ActionClass::CredentialFill => {
            if effective_level >= AutonomyLevel::L2
                && let Some(cred_id) = &env.credential_id
                && snap.credential_grants.iter().any(|g| {
                    g.bot_id == snap.bot_id
                        && &g.credential_id == cred_id
                        && g.origin == env.target.value
                })
            {
                PolicyDecision::allow("matrix_credential_fill_granted", eff)
            } else {
                PolicyDecision::ask("matrix_credential_fill_ask", eff, GENERAL_APPROVAL_TTL_SEC)
            }
        }
        ActionClass::Send | ActionClass::BotContact => {
            PolicyDecision::allow("matrix_delegated_to_guard", eff)
        }
        ActionClass::Financial => PolicyDecision::ask(
            "matrix_financial_always_ask",
            eff,
            HIGH_RISK_APPROVAL_TTL_SEC,
        ),
        ActionClass::Destructive => PolicyDecision::ask(
            "matrix_destructive_always_ask",
            eff,
            HIGH_RISK_APPROVAL_TTL_SEC,
        ),
    }
}

fn evaluate_guard_rule(
    classified: &ToolClassification,
    env: &ToolEnvelopeV1,
    snap: &PolicySnapshot,
) -> PolicyDecision {
    let eff = classified.effective_class;
    let guard = find_matching_guard(snap, eff, classified.guard_key.as_deref());
    if let Some(g) = guard
        && g.mode == GuardMode::Deny
    {
        return PolicyDecision::deny(format!("guard_deny:{}", g.guard), eff);
    }
    if let Some(secondary) = find_secondary_deny_guard(snap, &classified.secondary_guard_keys) {
        return PolicyDecision::deny(format!("guard_deny:{}", secondary.guard), eff);
    }

    if matches!(eff, ActionClass::Financial | ActionClass::Destructive) {
        return PolicyDecision::ask(
            format!("guard_high_risk_always_ask:{}", eff.as_str()),
            eff,
            HIGH_RISK_APPROVAL_TTL_SEC,
        );
    }

    if let Some(g) = guard
        && let Some(cap) = g.per_action_cap_minor
        && let Some(amt) = &env.amount
        && amt.minor > cap
    {
        return PolicyDecision::ask(
            format!("guard_per_action_cap_exceeded:{}", g.guard),
            eff,
            GENERAL_APPROVAL_TTL_SEC,
        );
    }

    if !matches!(eff, ActionClass::Send | ActionClass::BotContact) {
        return PolicyDecision::allow("guard_not_required", eff);
    }

    let Some(g) = guard else {
        return PolicyDecision::ask(
            format!("guard_ask_every_time:{}", eff.as_str()),
            eff,
            GENERAL_APPROVAL_TTL_SEC,
        );
    };
    if g.mode == GuardMode::AskEveryTime {
        return PolicyDecision::ask(
            format!("guard_ask_every_time:{}", g.guard),
            eff,
            GENERAL_APPROVAL_TTL_SEC,
        );
    }

    if eff == ActionClass::Send && !snap.known_recipients.contains(&env.target.value) {
        return PolicyDecision::ask(
            format!("guard_new_recipient:{}", g.guard),
            eff,
            GENERAL_APPROVAL_TTL_SEC,
        );
    }

    let remaining = snap
        .guard_remaining_by_key
        .get(&g.guard)
        .copied()
        .unwrap_or(0);
    if remaining == 0 {
        return PolicyDecision::ask(
            format!("guard_daily_cap_exhausted:{}", g.guard),
            eff,
            GENERAL_APPROVAL_TTL_SEC,
        );
    }

    PolicyDecision::allow(format!("guard_daily_allowance:{}", g.guard), eff)
}

fn evaluate_taint_rule(effective_class: ActionClass, env: &ToolEnvelopeV1) -> PolicyDecision {
    if !env.taint {
        return PolicyDecision::allow("taint_clean", effective_class);
    }
    if matches!(
        effective_class,
        ActionClass::Financial | ActionClass::Destructive
    ) {
        return PolicyDecision::ask(
            format!("taint_high_risk_ask:{}", effective_class.as_str()),
            effective_class,
            HIGH_RISK_APPROVAL_TTL_SEC,
        );
    }
    if matches!(
        effective_class,
        ActionClass::Send
            | ActionClass::WriteExternal
            | ActionClass::CredentialFill
            | ActionClass::AfDelegate
    ) || (effective_class == ActionClass::BotContact && env.in_room_handoff != Some(true))
    {
        return PolicyDecision::ask(
            format!("taint_blocks_auto:{}", effective_class.as_str()),
            effective_class,
            GENERAL_APPROVAL_TTL_SEC,
        );
    }
    PolicyDecision::allow("taint_ceiling_applied", effective_class)
}

fn most_restrictive(decisions: [PolicyDecision; 5]) -> PolicyDecision {
    let mut iter = decisions.into_iter();
    let Some(mut winning) = iter.next() else {
        return PolicyDecision::deny("empty_decision_fail_closed", ActionClass::Destructive);
    };
    for candidate in iter {
        let shorter_ask_tie = candidate.effect == winning.effect
            && winning.effect == DecisionEffect::Ask
            && candidate.approval_ttl_sec.unwrap_or(u64::MAX)
                < winning.approval_ttl_sec.unwrap_or(u64::MAX);
        if candidate.effect > winning.effect || shorter_ask_tie {
            winning = candidate;
        }
    }
    winning
}

pub fn decide(envelope: &ToolEnvelopeV1, snapshot: &PolicySnapshot) -> PolicyDecision {
    if !validate_envelope(envelope) || !validate_snapshot(snapshot) {
        return PolicyDecision::deny("invalid_policy_input", ActionClass::Destructive);
    }
    if envelope.bot_id != snapshot.bot_id {
        return PolicyDecision::deny("bot_id_mismatch", ActionClass::Destructive);
    }

    let classified = classify_action(envelope, snapshot);
    let eff = classified.effective_class;

    let estop_decision = if let Some(reason) =
        af_protocol::policy::stop_decision(&af_protocol::policy::StopInput {
            host_mode: af_protocol::HostMode::Normal,
            estop: snapshot.estop || snapshot.bot_state == BotState::Estopped,
            scope_paused: snapshot.bot_state == BotState::Paused,
            project_paused: false,
        }) {
        match reason {
            af_protocol::policy::PolicyDenyReason::EstopActive => {
                PolicyDecision::deny("estop_active", eff)
            }
            _ => PolicyDecision::deny("bot_paused", eff),
        }
    } else if snapshot.bot_state == BotState::Archived {
        PolicyDecision::deny("bot_archived", eff)
    } else {
        PolicyDecision::allow("bot_active", eff)
    };

    let epoch_decision = if envelope.policy_epoch != snapshot.policy_epoch {
        PolicyDecision::deny("stale_policy_epoch", eff)
    } else if let Some(expected_gen) = snapshot.binding_generation
        && envelope.binding_generation != Some(expected_gen)
    {
        PolicyDecision::deny("stale_binding_generation", eff)
    } else {
        PolicyDecision::allow("epoch_current", eff)
    };

    let taint_ceiling = if envelope.taint {
        AutonomyLevel::L1
    } else {
        AutonomyLevel::L3
    };
    let effective_level = snapshot
        .autonomy_level
        .min(snapshot.chain_authority_ceiling)
        .min(taint_ceiling);

    let matrix_decision = evaluate_level_matrix(&classified, effective_level, envelope, snapshot);
    let guard_decision = evaluate_guard_rule(&classified, envelope, snapshot);
    let taint_decision = evaluate_taint_rule(eff, envelope);

    let final_decision = most_restrictive([
        estop_decision,
        epoch_decision,
        matrix_decision.clone(),
        guard_decision.clone(),
        taint_decision,
    ]);
    if final_decision.effect == DecisionEffect::Allow {
        if guard_decision.effect == DecisionEffect::Allow
            && guard_decision
                .reason_code
                .starts_with("guard_daily_allowance:")
        {
            return guard_decision;
        }
        if matrix_decision.effect == DecisionEffect::Allow {
            return matrix_decision;
        }
    }
    final_decision
}
