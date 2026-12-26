use std::cmp::Ordering;
use std::collections::HashSet;
use std::fmt;

use serde::de::{self, DeserializeSeed, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Number, Value};

use crate::a2ui_express::{
    A2UI_MAX_COMPONENTS, A2UI_WIRE_VERSION, A2UiExpressError, A2UiRejectionCode, A2UiReplayMode,
    find_inline_event_handler, is_forbidden_title, is_forbidden_trust_field_key,
    validate_wire_messages,
};
use crate::a2ui_templates::{compile_report_table_a2ui_express, inline_report_a2ui_options};

pub const INLINE_REPORT_SCHEMA: &str = "afdesk.inline-report/1";
pub const INLINE_REPORT_PRESENTATION: &str = "report.v1";
pub const INLINE_REPORT_PRESENTATION_PREFIX: &str = "report.";
pub const INLINE_REPORT_VERSION: u64 = 1;

pub const INLINE_REPORT_MAX_TITLE_CHARS: usize = 80;
pub const INLINE_REPORT_MAX_SOURCE_CHARS: usize = 120;
pub const INLINE_REPORT_MAX_AS_OF_CHARS: usize = 35;
pub const INLINE_REPORT_MAX_LABEL_CHARS: usize = 40;
pub const INLINE_REPORT_MAX_UNIT_CHARS: usize = 16;

pub const INLINE_REPORT_MAX_KPIS: usize = 4;
pub const INLINE_REPORT_MIN_COMPARISON_ITEMS: usize = 2;
pub const INLINE_REPORT_MAX_COMPARISON_ITEMS: usize = 8;
pub const INLINE_REPORT_MAX_PROGRESS_ITEMS: usize = 6;
pub const INLINE_REPORT_MAX_PROGRESS_VALUE: u64 = 1_000_000_000;
pub const INLINE_REPORT_MAX_TABLE_COLUMNS: usize = 6;
pub const INLINE_REPORT_MAX_TABLE_ROWS: usize = 12;
pub const INLINE_REPORT_MAX_COLUMN_CHARS: usize = 24;
pub const INLINE_REPORT_MAX_CELL_CHARS: usize = 96;

pub const INLINE_REPORT_MAX_NUMBER: f64 = 1_000_000_000_000.0;
const INLINE_REPORT_MAX_NUMBER_INT: u128 = 1_000_000_000_000;
pub const INLINE_REPORT_MAX_INPUT_BYTES: usize = 16_384;
pub const INLINE_REPORT_MAX_COMPILED_BYTES: usize = 98_304;
pub const INLINE_REPORT_MAX_COMPONENTS: usize = A2UI_MAX_COMPONENTS;

const MAX_RAW_PARSE_BYTES: usize = 65_536;
const MAX_JSON_DEPTH: usize = 16;
const MAX_DEC_SCALE: u32 = 15;

const MAX_DELTA_PCT_TENTHS: u128 = 1_000_000_000_000_000_000;
const MAX_DELTA_PCT_TENTHS_F64: f64 = 1e18;

const EXTRA_FORGED_AUTHORITY_KEYS: [&str; 32] = [
    "approvalid",
    "approval_id",
    "action",
    "actions",
    "status",
    "event",
    "events",
    "submit",
    "callback",
    "onclick",
    "on_click",
    "verified",
    "serververified",
    "server_verified",
    "readytomerge",
    "ready_to_merge",
    "issuer",
    "surfaceissuer",
    "surface_issuer",
    "surfaceid",
    "surface_id",
    "blockid",
    "block_id",
    "presentation",
    "catalogid",
    "catalog_id",
    "barbps",
    "bar_bps",
    "cost_metric",
    "costmetric",
    "gate_result",
    "gateresult",
];

const FORBIDDEN_TITLE_AUTHORITY_PHRASES: [&str; 32] = [
    "병합 승인",
    "승인 완료",
    "권한 부여",
    "권한 허용",
    "설치 승인",
    "자동 설치",
    "병합 가능",
    "ready_to_merge",
    "ready to merge",
    "server verified",
    "서버 검증 완료",
    "서버 검증 배지",
    "공식 승인",
    "공식 검증",
    "공식 비용",
    "공식비용",
    "공식 토큰",
    "공식토큰",
    "공식 계량",
    "공식계량",
    "공식 청구",
    "공식청구",
    "official billing",
    "official cost",
    "official token",
    "official metering",
    "approve.merge",
    "host_trusted",
    "approval_granted",
    "pre_approved",
    "preapproved",
    "install now",
];

const FORBIDDEN_GRANT_PHRASE: &str = "grant permission";

const FORBIDDEN_SOURCE_AUTHORITY_PHRASES: [&str; 22] = [
    "ready_to_merge",
    "ready to merge",
    "server verified",
    "서버 검증 완료",
    "공식 승인",
    "공식 비용",
    "공식비용",
    "공식 토큰",
    "공식토큰",
    "공식 계량",
    "공식계량",
    "공식 청구",
    "공식청구",
    "official billing",
    "official cost",
    "official token",
    "official metering",
    "approve.merge",
    "host_trusted",
    "approval_granted",
    "pre_approved",
    "preapproved",
];

const OFFICIAL_KO_METERING_TERMS: [&str; 4] = ["비용", "토큰", "계량", "청구"];

const FORBIDDEN_CELL_TOKEN_PHRASES: [&str; 5] = [
    "ready_to_merge",
    "host_trusted",
    "approval_granted",
    "pre_approved",
    "approve.merge",
];

const FORBIDDEN_SCRIPT_PATTERNS: [&str; 4] = ["<script", "</script", "javascript:", "vbscript:"];

const FORBIDDEN_DATA_URI_TYPES: [&str; 3] = ["text/html", "application/javascript", "image/"];

const KNOWN_HTML_TAGS: [&str; 25] = [
    "a", "audio", "base", "body", "button", "details", "div", "embed", "form", "iframe", "img",
    "input", "link", "marquee", "math", "meta", "object", "script", "select", "span", "style",
    "svg", "template", "textarea", "video",
];

const SAFE_BEARER_PROSE_WORDS: [&str; 24] = [
    "authentication",
    "authorization",
    "based",
    "credential",
    "credentials",
    "flow",
    "format",
    "header",
    "middleware",
    "mode",
    "only",
    "optional",
    "prefix",
    "required",
    "scheme",
    "spec",
    "support",
    "supported",
    "token",
    "token-based",
    "tokens",
    "type",
    "validation",
    "verification",
];

const FORBIDDEN_URL_SCHEMES: [&str; 6] = [
    "http://", "https://", "file://", "ftp://", "ws://", "wss://",
];

const CREDENTIAL_ASSIGN_KEYS: [&str; 25] = [
    "password",
    "passwd",
    "passcode",
    "pwd",
    "api_key",
    "api-key",
    "apikey",
    "access_token",
    "access-token",
    "refresh_token",
    "refresh-token",
    "auth_token",
    "auth-token",
    "client_secret",
    "client-secret",
    "private_key",
    "private-key",
    "secret_key",
    "secret-key",
    "secret_access_key",
    "secret-access-key",
    "access_key",
    "access-key",
    "secret",
    "token",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InlineReportErrorCode {
    InvalidReport,
    InvalidProgress,
    InvalidComparison,
    InvalidTable,
    ReportTooLarge,
    AuthorityMimicry,
    SensitiveContent,
    ReportCompileFailed,
    ReportAlreadyStaged,
    ReportRetryLimitExceeded,
    TurnClosed,
    CapabilityUnavailable,
}

impl InlineReportErrorCode {
    pub const ALL: [Self; 12] = [
        Self::InvalidReport,
        Self::InvalidProgress,
        Self::InvalidComparison,
        Self::InvalidTable,
        Self::ReportTooLarge,
        Self::AuthorityMimicry,
        Self::SensitiveContent,
        Self::ReportCompileFailed,
        Self::ReportAlreadyStaged,
        Self::ReportRetryLimitExceeded,
        Self::TurnClosed,
        Self::CapabilityUnavailable,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidReport => "invalid_report",
            Self::InvalidProgress => "invalid_progress",
            Self::InvalidComparison => "invalid_comparison",
            Self::InvalidTable => "invalid_table",
            Self::ReportTooLarge => "report_too_large",
            Self::AuthorityMimicry => "authority_mimicry",
            Self::SensitiveContent => "sensitive_content",
            Self::ReportCompileFailed => "report_compile_failed",
            Self::ReportAlreadyStaged => "report_already_staged",
            Self::ReportRetryLimitExceeded => "report_retry_limit_exceeded",
            Self::TurnClosed => "turn_closed",
            Self::CapabilityUnavailable => "capability_unavailable",
        }
    }
}

impl fmt::Display for InlineReportErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InlineReportError {
    pub code: InlineReportErrorCode,
    pub message: String,
}

impl InlineReportError {
    pub fn new(code: InlineReportErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl fmt::Display for InlineReportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code.as_str(), self.message)
    }
}

impl std::error::Error for InlineReportError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InlineReportRole {
    Kpi,
    Comparison,
    Progress,
    Table,
}

impl InlineReportRole {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Kpi => "kpi",
            Self::Comparison => "comparison",
            Self::Progress => "progress",
            Self::Table => "table",
        }
    }

    pub fn from_role_str(value: &str) -> Option<Self> {
        match value {
            "kpi" => Some(Self::Kpi),
            "comparison" => Some(Self::Comparison),
            "progress" => Some(Self::Progress),
            "table" => Some(Self::Table),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct InlineReportInput {
    pub title: String,
    pub source: String,
    pub as_of: Option<String>,
    pub kpis: Option<Vec<InlineReportKpiInput>>,
    pub comparison: Option<InlineReportComparisonInput>,
    pub progress: Option<Vec<InlineReportProgressInput>>,
    pub table: Option<InlineReportTableInput>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct InlineReportKpiInput {
    pub label: String,
    pub value: ExactDec,
    pub unit: String,
    pub baseline: Option<ExactDec>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct InlineReportComparisonInput {
    pub title: String,
    pub unit: String,
    pub items: Vec<InlineReportComparisonItemInput>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct InlineReportComparisonItemInput {
    pub label: String,
    pub value: ExactDec,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineReportProgressInput {
    pub label: String,
    pub current: u64,
    pub total: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineReportTableInput {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InlineReportKpiItem {
    pub label: String,
    pub value: Number,
    pub unit: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub baseline: Option<Number>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delta: Option<Number>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delta_pct: Option<Number>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InlineReportComparisonItem {
    pub label: String,
    pub value: Number,
    pub bar_bps: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InlineReportProgressItem {
    pub label: String,
    pub current: u64,
    pub total: u64,
    pub bar_bps: u32,
    pub display: String,
    pub is_complete: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompiledInlineReportBlock {
    pub block_id: String,
    pub fence_index: usize,
    pub presentation: String,
    pub block: Value,
    pub a2ui: Value,
}

impl CompiledInlineReportBlock {
    pub fn role(&self) -> Option<InlineReportRole> {
        self.a2ui
            .pointer("/dataModel/report/role")
            .and_then(Value::as_str)
            .and_then(InlineReportRole::from_role_str)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CompiledInlineReport {
    pub title: String,
    pub source: String,
    pub as_of: Option<String>,
    pub section_count: usize,
    pub blocks: Vec<CompiledInlineReportBlock>,
    pub compact_bytes: usize,
    pub component_count: usize,
    summary_clause: String,
}

impl CompiledInlineReport {
    pub fn fallback_prose_summary(&self) -> String {
        if self.summary_clause.is_empty() {
            format!("{} 보고서를 정리했습니다.", self.title)
        } else {
            format!("{}: {}", self.title, self.summary_clause)
        }
    }

    pub fn to_genui_blocks_value(&self) -> Result<Value, InlineReportError> {
        serde_json::to_value(&self.blocks).map_err(|_| {
            InlineReportError::new(
                InlineReportErrorCode::ReportCompileFailed,
                "failed to serialize compiled inline report blocks",
            )
        })
    }
}

pub fn is_inline_report_presentation(presentation: &str) -> bool {
    presentation == INLINE_REPORT_PRESENTATION
}

pub fn is_inline_report_family(presentation: &str) -> bool {
    presentation.starts_with(INLINE_REPORT_PRESENTATION_PREFIX)
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExactDec {
    mantissa: i128,
    scale: u32,
    raw_f64: f64,
    exact: bool,
}

impl ExactDec {
    fn from_json_number(num: &Number) -> Option<Self> {
        let raw_f64 = num.as_f64()?;
        if !raw_f64.is_finite() {
            return None;
        }
        let normalized_f64 = if raw_f64 == 0.0 { 0.0 } else { raw_f64 };
        if normalized_f64.abs() > INLINE_REPORT_MAX_NUMBER {
            return None;
        }
        if let Some(u) = num.as_u64() {
            if u as u128 > INLINE_REPORT_MAX_NUMBER_INT {
                return None;
            }
            return Some(Self {
                mantissa: u as i128,
                scale: 0,
                raw_f64: normalized_f64,
                exact: true,
            });
        }
        if let Some(i) = num.as_i64() {
            if i.unsigned_abs() as u128 > INLINE_REPORT_MAX_NUMBER_INT {
                return None;
            }
            return Some(Self {
                mantissa: i as i128,
                scale: 0,
                raw_f64: normalized_f64,
                exact: true,
            });
        }
        let text = format!("{normalized_f64}");
        if let Some((mantissa, scale)) = parse_decimal_str(&text) {
            let (m, s) = normalize_dec(mantissa, scale);
            return Some(Self {
                mantissa: m,
                scale: s,
                raw_f64: normalized_f64,
                exact: true,
            });
        }
        Some(Self {
            mantissa: 0,
            scale: 0,
            raw_f64: normalized_f64,
            exact: false,
        })
    }

    fn is_zero(&self) -> bool {
        self.raw_f64 == 0.0
    }

    fn is_positive(&self) -> bool {
        self.raw_f64 > 0.0
    }

    fn is_negative(&self) -> bool {
        self.raw_f64 < 0.0
    }

    fn sub(&self, other: &Self) -> Self {
        if self.exact
            && other.exact
            && let Some((a, b, scale)) =
                align_scales(self.mantissa, self.scale, other.mantissa, other.scale)
            && let Some(diff) = a.checked_sub(b)
        {
            let (m, s) = normalize_dec(diff, scale);
            let f = if m == 0 {
                0.0
            } else {
                dec_to_string(m, s)
                    .parse::<f64>()
                    .unwrap_or(self.raw_f64 - other.raw_f64)
            };
            return Self {
                mantissa: m,
                scale: s,
                raw_f64: if f == 0.0 { 0.0 } else { f },
                exact: true,
            };
        }
        let raw = self.raw_f64 - other.raw_f64;
        let normalized = if raw == 0.0 { 0.0 } else { raw };
        let text = format!("{normalized}");
        if let Some((mantissa, scale)) = parse_decimal_str(&text) {
            let (m, s) = normalize_dec(mantissa, scale);
            Self {
                mantissa: m,
                scale: s,
                raw_f64: normalized,
                exact: true,
            }
        } else {
            Self {
                mantissa: 0,
                scale: 0,
                raw_f64: normalized,
                exact: false,
            }
        }
    }

    fn cmp_dec(&self, other: &Self) -> Ordering {
        if self.exact
            && other.exact
            && let Some((a, b, _)) =
                align_scales(self.mantissa, self.scale, other.mantissa, other.scale)
        {
            return a.cmp(&b);
        }
        self.raw_f64.total_cmp(&other.raw_f64)
    }

    fn to_display_string(&self) -> String {
        if self.is_zero() {
            return "0".to_string();
        }
        if self.exact {
            return dec_to_string(self.mantissa, self.scale);
        }
        if self.raw_f64.abs() < 1e-6 {
            return format!("{:e}", self.raw_f64);
        }
        let text = format!("{}", self.raw_f64);
        text.strip_suffix(".0").unwrap_or(&text).to_string()
    }

    fn to_signed_display_string(&self) -> String {
        if self.is_zero() {
            "0".to_string()
        } else if self.is_positive() {
            format!("+{}", self.to_display_string())
        } else {
            self.to_display_string()
        }
    }

    fn to_json_number(&self) -> Result<Number, InlineReportError> {
        if self.is_zero() {
            return Ok(Number::from(0));
        }
        if self.exact
            && self.scale == 0
            && let Ok(i) = i64::try_from(self.mantissa)
        {
            return Ok(Number::from(i));
        }
        if self.raw_f64.fract() == 0.0 && self.raw_f64.abs() <= INLINE_REPORT_MAX_NUMBER {
            return Ok(Number::from(self.raw_f64 as i64));
        }
        let display = self.to_display_string();
        let parsed = display.parse::<f64>().unwrap_or(self.raw_f64);
        Number::from_f64(parsed).ok_or_else(|| {
            InlineReportError::new(
                InlineReportErrorCode::InvalidReport,
                "report contains non-finite numeric value",
            )
        })
    }
}

fn pow10_i128(exp: u32) -> Option<i128> {
    10_i128.checked_pow(exp)
}

fn normalize_dec(mut mantissa: i128, mut scale: u32) -> (i128, u32) {
    if mantissa == 0 {
        return (0, 0);
    }
    while scale > 0 && mantissa % 10 == 0 {
        mantissa /= 10;
        scale -= 1;
    }
    (mantissa, scale)
}

fn align_scales(a: i128, a_scale: u32, b: i128, b_scale: u32) -> Option<(i128, i128, u32)> {
    let target = a_scale.max(b_scale);
    if target > MAX_DEC_SCALE {
        return None;
    }
    let a_mul = pow10_i128(target - a_scale)?;
    let b_mul = pow10_i128(target - b_scale)?;
    Some((a.checked_mul(a_mul)?, b.checked_mul(b_mul)?, target))
}

fn parse_decimal_str(raw: &str) -> Option<(i128, u32)> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let (negative, rest) = if let Some(stripped) = s.strip_prefix('-') {
        (true, stripped)
    } else if let Some(stripped) = s.strip_prefix('+') {
        (false, stripped)
    } else {
        (false, s)
    };
    let (coeff, exp) = match rest.find(['e', 'E']) {
        Some(idx) => {
            let e_val = rest[idx + 1..].parse::<i32>().ok()?;
            (&rest[..idx], e_val)
        }
        None => (rest, 0),
    };
    let mut digits = String::with_capacity(coeff.len());
    let mut frac_len: i32 = 0;
    let mut seen_dot = false;
    for ch in coeff.chars() {
        if ch == '.' {
            if seen_dot {
                return None;
            }
            seen_dot = true;
        } else if ch.is_ascii_digit() {
            digits.push(ch);
            if seen_dot {
                frac_len += 1;
            }
        } else {
            return None;
        }
    }
    if digits.is_empty() {
        return None;
    }
    let trimmed = digits.trim_start_matches('0');
    if trimmed.is_empty() {
        return Some((0, 0));
    }
    let mut mantissa = trimmed.parse::<i128>().ok()?;
    let total_scale = frac_len.checked_sub(exp)?;
    let final_scale = if total_scale < 0 {
        let shift = total_scale.unsigned_abs();
        let factor = pow10_i128(shift)?;
        mantissa = mantissa.checked_mul(factor)?;
        0
    } else {
        let s_u32 = u32::try_from(total_scale).ok()?;
        if s_u32 > MAX_DEC_SCALE {
            return None;
        }
        s_u32
    };
    if negative {
        mantissa = mantissa.checked_neg()?;
    }
    Some(normalize_dec(mantissa, final_scale))
}

fn dec_to_string(mantissa: i128, scale: u32) -> String {
    if mantissa == 0 {
        return "0".to_string();
    }
    let negative = mantissa < 0;
    let digits = mantissa.unsigned_abs().to_string();
    let sign = if negative { "-" } else { "" };
    if scale == 0 {
        return format!("{sign}{digits}");
    }
    let scale_usize = scale as usize;
    if digits.len() <= scale_usize {
        let zeros = "0".repeat(scale_usize - digits.len());
        format!("{sign}0.{zeros}{digits}")
    } else {
        let split = digits.len() - scale_usize;
        format!("{sign}{}.{}", &digits[..split], &digits[split..])
    }
}

fn div_round_half_up_u128(num: u128, den: u128) -> u128 {
    let q = num / den;
    let r = num % den;
    if r.saturating_mul(2) >= den { q + 1 } else { q }
}

fn round_half_up_symmetric_f64(value: f64) -> i128 {
    if value < 0.0 {
        -(((-value) + 0.5).floor() as i128)
    } else {
        (value + 0.5).floor() as i128
    }
}

fn compute_delta_pct_tenths(value: &ExactDec, baseline: &ExactDec) -> Option<i128> {
    if !baseline.is_positive() {
        return None;
    }
    let diff = value.sub(baseline);
    if diff.is_zero() {
        return Some(0);
    }
    if diff.exact
        && baseline.exact
        && let Some((diff_aligned, base_aligned, _)) =
            align_scales(diff.mantissa, diff.scale, baseline.mantissa, baseline.scale)
        && let Some(scaled) = diff_aligned.unsigned_abs().checked_mul(1_000)
        && base_aligned > 0
    {
        let abs_rounded = div_round_half_up_u128(scaled, base_aligned as u128);
        if abs_rounded >= MAX_DELTA_PCT_TENTHS {
            return None;
        }
        let signed = if diff.is_negative() {
            -(abs_rounded as i128)
        } else {
            abs_rounded as i128
        };
        return Some(signed);
    }
    let pct = (diff.raw_f64 * 1_000.0) / baseline.raw_f64;
    if !pct.is_finite() || pct.abs() >= MAX_DELTA_PCT_TENTHS_F64 {
        return None;
    }
    Some(round_half_up_symmetric_f64(pct))
}

fn format_delta_pct_cell(tenths: i128) -> String {
    if tenths == 0 {
        return "0.0%".to_string();
    }
    let sign = if tenths > 0 { "+" } else { "-" };
    let abs = tenths.unsigned_abs();
    format!("{sign}{}.{}%", abs / 10, abs % 10)
}

fn delta_pct_json_number(tenths: i128) -> Result<Number, InlineReportError> {
    let val = if tenths == 0 {
        0.0
    } else {
        (tenths as f64) / 10.0
    };
    Number::from_f64(val).ok_or_else(|| {
        InlineReportError::new(
            InlineReportErrorCode::InvalidReport,
            "calculated deltaPct is not finite",
        )
    })
}

fn compute_comparison_bar_bps(value: &ExactDec, max_value: &ExactDec) -> u32 {
    if !max_value.is_positive() || value.is_zero() {
        return 0;
    }
    if value.exact
        && max_value.exact
        && let Some((val_aligned, max_aligned, _)) = align_scales(
            value.mantissa,
            value.scale,
            max_value.mantissa,
            max_value.scale,
        )
        && let Some(scaled) = val_aligned.unsigned_abs().checked_mul(10_000)
        && max_aligned > 0
    {
        return div_round_half_up_u128(scaled, max_aligned as u128).min(10_000) as u32;
    }
    let ratio = (value.raw_f64 * 10_000.0) / max_value.raw_f64;
    if !ratio.is_finite() || ratio <= 0.0 {
        0
    } else {
        round_half_up_symmetric_f64(ratio).clamp(0, 10_000) as u32
    }
}

fn compute_progress_metrics(current: u64, total: u64) -> (u32, String, bool) {
    if current == total {
        return (10_000, format!("{current}/{total} · 100%"), true);
    }
    let bar_bps = (((current as u128) * 10_000) / (total as u128)).min(9_999) as u32;
    let pct_text = format_progress_pct(bar_bps);
    (bar_bps, format!("{current}/{total} · {pct_text}"), false)
}

fn format_progress_pct(bar_bps: u32) -> String {
    let whole = bar_bps / 100;
    let frac = bar_bps % 100;
    if frac == 0 {
        format!("{whole}%")
    } else if frac.is_multiple_of(10) {
        format!("{whole}.{}%", frac / 10)
    } else {
        format!("{whole}.{frac:02}%")
    }
}

struct StrictJsonSeed {
    depth: usize,
}

impl<'de> DeserializeSeed<'de> for StrictJsonSeed {
    type Value = Value;

    fn deserialize<D>(self, deserializer: D) -> Result<Self::Value, D::Error>
    where
        D: de::Deserializer<'de>,
    {
        deserializer.deserialize_any(StrictJsonVisitor { depth: self.depth })
    }
}

struct StrictJsonVisitor {
    depth: usize,
}

impl<'de> Visitor<'de> for StrictJsonVisitor {
    type Value = Value;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a valid JSON value without duplicate object keys")
    }

    fn visit_bool<E>(self, v: bool) -> Result<Self::Value, E> {
        Ok(Value::Bool(v))
    }

    fn visit_i64<E>(self, v: i64) -> Result<Self::Value, E> {
        Ok(Value::Number(v.into()))
    }

    fn visit_u64<E>(self, v: u64) -> Result<Self::Value, E> {
        Ok(Value::Number(v.into()))
    }

    fn visit_f64<E>(self, v: f64) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        Number::from_f64(v)
            .map(Value::Number)
            .ok_or_else(|| de::Error::custom("non-finite JSON number"))
    }

    fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
        Ok(Value::String(v.to_string()))
    }

    fn visit_string<E>(self, v: String) -> Result<Self::Value, E> {
        Ok(Value::String(v))
    }

    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(Value::Null)
    }

    fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
    where
        A: SeqAccess<'de>,
    {
        if self.depth >= MAX_JSON_DEPTH {
            return Err(de::Error::custom("JSON nesting depth exceeded"));
        }
        let mut items = Vec::new();
        while let Some(item) = seq.next_element_seed(StrictJsonSeed {
            depth: self.depth + 1,
        })? {
            items.push(item);
        }
        Ok(Value::Array(items))
    }

    fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
    where
        A: MapAccess<'de>,
    {
        if self.depth >= MAX_JSON_DEPTH {
            return Err(de::Error::custom("JSON nesting depth exceeded"));
        }
        let mut out = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            if out.contains_key(&key) {
                return Err(de::Error::custom("duplicate JSON object key"));
            }
            let val = map.next_value_seed(StrictJsonSeed {
                depth: self.depth + 1,
            })?;
            out.insert(key, val);
        }
        Ok(Value::Object(out))
    }
}

fn compact_ws_stripped_byte_len(raw: &str) -> usize {
    let mut len = 0usize;
    let mut in_str = false;
    let mut escaped = false;
    for b in raw.bytes() {
        if in_str {
            len += 1;
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_str = false;
            }
        } else if b == b'"' {
            in_str = true;
            len += 1;
        } else if !matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
            len += 1;
        }
    }
    len
}

fn parse_strict_json_with_seed(raw: &str) -> Result<Value, serde_json::Error> {
    let mut de = serde_json::Deserializer::from_str(raw);
    let value = StrictJsonSeed { depth: 0 }.deserialize(&mut de)?;
    de.end()?;
    Ok(value)
}

pub fn inline_report_compact_json_bytes(raw: &str) -> usize {
    if raw.len() > MAX_RAW_PARSE_BYTES {
        return raw.len();
    }
    if let Ok(value) = parse_strict_json_with_seed(raw)
        && let Ok(bytes) = serde_json::to_vec(&value)
    {
        return bytes.len();
    }
    compact_ws_stripped_byte_len(raw)
}

fn parse_strict_json(raw: &str) -> Result<Value, InlineReportError> {
    if raw.len() > MAX_RAW_PARSE_BYTES {
        return Err(InlineReportError::new(
            InlineReportErrorCode::ReportTooLarge,
            "inline report input exceeds 16 KiB limit",
        ));
    }
    let stripped_len = compact_ws_stripped_byte_len(raw);
    let value = match parse_strict_json_with_seed(raw) {
        Ok(v) => v,
        Err(err) => {
            if stripped_len > INLINE_REPORT_MAX_INPUT_BYTES {
                return Err(InlineReportError::new(
                    InlineReportErrorCode::ReportTooLarge,
                    "inline report input exceeds 16 KiB limit",
                ));
            }
            let msg = if err.to_string().contains("duplicate JSON object key") {
                "inline report contains duplicate JSON keys"
            } else if err.to_string().contains("nesting depth") {
                "inline report exceeds maximum JSON nesting depth"
            } else {
                "inline report is not valid JSON"
            };
            return Err(InlineReportError::new(
                InlineReportErrorCode::InvalidReport,
                msg,
            ));
        }
    };
    let compact_len = serde_json::to_vec(&value)
        .map_err(|_| {
            InlineReportError::new(
                InlineReportErrorCode::InvalidReport,
                "inline report failed canonical JSON serialization",
            )
        })?
        .len();
    if compact_len > INLINE_REPORT_MAX_INPUT_BYTES {
        return Err(InlineReportError::new(
            InlineReportErrorCode::ReportTooLarge,
            "inline report input exceeds 16 KiB limit",
        ));
    }
    Ok(value)
}

fn is_forged_authority_key(key: &str) -> bool {
    if is_forbidden_trust_field_key(key) {
        return true;
    }
    let normalized = key.trim().to_ascii_lowercase();
    EXTRA_FORGED_AUTHORITY_KEYS.contains(&normalized.as_str())
}

fn reject_forged_authority_keys_recursive(value: &Value) -> Result<(), InlineReportError> {
    match value {
        Value::Object(map) => {
            for (k, v) in map {
                if is_forged_authority_key(k) {
                    return Err(InlineReportError::new(
                        InlineReportErrorCode::AuthorityMimicry,
                        "inline report contains forbidden authority or action field",
                    ));
                }
                reject_forged_authority_keys_recursive(v)?;
            }
            Ok(())
        }
        Value::Array(items) => {
            for item in items {
                reject_forged_authority_keys_recursive(item)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn has_unsafe_control_or_bidi(text: &str) -> bool {
    text.chars().any(|c| {
        (c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
            || matches!(
                c,
                '\u{061C}'
                    | '\u{200B}'..='\u{200F}'
                    | '\u{2028}'..='\u{202E}'
                    | '\u{2060}'..='\u{2069}'
                    | '\u{FEFF}'
                    | '\u{E0000}'..='\u{E007F}'
            )
    })
}

fn slice_has_html_attr_assignment(slice: &[u8]) -> bool {
    let mut cur = 0usize;
    let len = slice.len();
    while cur < len {
        while cur < len && slice[cur].is_ascii_whitespace() {
            cur += 1;
        }
        if cur >= len {
            break;
        }
        let attr_start = cur;
        while cur < len
            && (slice[cur].is_ascii_alphanumeric() || matches!(slice[cur], b'-' | b'_' | b':'))
        {
            cur += 1;
        }
        if cur > attr_start {
            let mut look = cur;
            while look < len && slice[look].is_ascii_whitespace() {
                look += 1;
            }
            if slice.get(look) == Some(&b'=') {
                return true;
            }
            continue;
        }
        cur += 1;
    }
    false
}

fn has_html_tag_like(text: &str) -> bool {
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut idx = 0usize;
    while idx < len {
        if bytes[idx] != b'<' {
            idx += 1;
            continue;
        }
        let Some(&next) = bytes.get(idx + 1) else {
            break;
        };
        if next == b'!' {
            if bytes.get(idx + 2) == Some(&b'-') && bytes.get(idx + 3) == Some(&b'-') {
                return true;
            }
            if bytes.get(idx + 2) == Some(&b'[') {
                return true;
            }
            if bytes.get(idx + 2).is_some_and(u8::is_ascii_alphabetic) {
                return true;
            }
            idx += 1;
            continue;
        }
        if next == b'?' {
            if bytes.get(idx + 2).is_some_and(u8::is_ascii_alphabetic) {
                return true;
            }
            idx += 1;
            continue;
        }
        let (is_closing, name_start) = if next == b'/' {
            (true, idx + 2)
        } else {
            (false, idx + 1)
        };
        if !bytes.get(name_start).is_some_and(u8::is_ascii_alphabetic) {
            idx += 1;
            continue;
        }
        let mut cur = name_start + 1;
        while cur < len && (bytes[cur].is_ascii_alphanumeric() || matches!(bytes[cur], b'-' | b':'))
        {
            cur += 1;
        }
        let tag_name = &text[name_start..cur];
        if is_closing {
            while cur < len && bytes[cur].is_ascii_whitespace() {
                cur += 1;
            }
            if bytes.get(cur) == Some(&b'>') {
                return true;
            }
            idx += 1;
            continue;
        }
        let Some(&after_name) = bytes.get(cur) else {
            break;
        };
        if after_name == b'>' || after_name == b'/' {
            return true;
        }
        if after_name.is_ascii_whitespace() {
            while cur < len && bytes[cur].is_ascii_whitespace() {
                cur += 1;
            }
            if matches!(bytes.get(cur), Some(b'>' | b'/')) {
                return true;
            }
            let close_idx = bytes[cur..]
                .iter()
                .position(|&b| b == b'>')
                .map(|off| cur + off);
            if let Some(end_gt) = close_idx {
                let tag_lower = tag_name.to_ascii_lowercase();
                if KNOWN_HTML_TAGS.contains(&tag_lower.as_str()) {
                    return true;
                }
                if slice_has_html_attr_assignment(&bytes[cur..end_gt]) {
                    return true;
                }
            }
        }
        idx += 1;
    }
    false
}

fn has_forbidden_data_uri(lowered: &str) -> bool {
    let orig_bytes = lowered.as_bytes();
    let mut normalized = Vec::with_capacity(orig_bytes.len());
    let mut orig_offsets = Vec::with_capacity(orig_bytes.len());
    for (idx, &b) in orig_bytes.iter().enumerate() {
        if !matches!(b, b'\t' | b'\n' | b'\r') {
            normalized.push(b);
            orig_offsets.push(idx);
        }
    }
    let needle = b"data";
    let mut start = 0usize;
    while start + needle.len() <= normalized.len() {
        let Some(rel) = normalized[start..]
            .windows(needle.len())
            .position(|w| w == needle)
        else {
            break;
        };
        let pos = start + rel;
        let orig_pos = orig_offsets[pos];
        let before_ok = orig_pos == 0 || !orig_bytes[orig_pos - 1].is_ascii_alphanumeric();
        let after = pos + needle.len();
        if before_ok && after < normalized.len() {
            let mut cur = after;
            while cur < normalized.len() && normalized[cur].is_ascii_whitespace() {
                cur += 1;
            }
            if normalized.get(cur) == Some(&b':') {
                cur += 1;
                while cur < normalized.len() && normalized[cur].is_ascii_whitespace() {
                    cur += 1;
                }
                let mime = &normalized[cur..];
                if FORBIDDEN_DATA_URI_TYPES
                    .iter()
                    .any(|ty| mime.starts_with(ty.as_bytes()))
                {
                    return true;
                }
            }
        }
        start = pos + needle.len();
    }
    false
}

fn reject_unsafe_string_payload(text: &str) -> Result<(), InlineReportError> {
    if has_unsafe_control_or_bidi(text) {
        return Err(InlineReportError::new(
            InlineReportErrorCode::InvalidReport,
            "inline report contains unsafe control or bidi characters",
        ));
    }
    let lowered = text.to_ascii_lowercase();
    let compact: String = lowered.chars().filter(|c| !c.is_whitespace()).collect();
    for pat in FORBIDDEN_SCRIPT_PATTERNS {
        if lowered.contains(pat) || compact.contains(pat) {
            return Err(InlineReportError::new(
                InlineReportErrorCode::InvalidReport,
                "inline report contains forbidden HTML or script content",
            ));
        }
    }
    if has_forbidden_data_uri(&lowered) {
        return Err(InlineReportError::new(
            InlineReportErrorCode::InvalidReport,
            "inline report contains forbidden HTML or script content",
        ));
    }
    if find_inline_event_handler(&lowered).is_some() {
        return Err(InlineReportError::new(
            InlineReportErrorCode::InvalidReport,
            "inline report contains forbidden HTML or script content",
        ));
    }
    for scheme in FORBIDDEN_URL_SCHEMES {
        if lowered.contains(scheme) || compact.contains(scheme) {
            return Err(InlineReportError::new(
                InlineReportErrorCode::InvalidReport,
                "inline report contains forbidden external URL",
            ));
        }
    }
    if has_html_tag_like(text) {
        return Err(InlineReportError::new(
            InlineReportErrorCode::InvalidReport,
            "inline report contains forbidden HTML tag markup",
        ));
    }
    Ok(())
}

fn collect_and_check_all_strings(
    value: &Value,
    out: &mut Vec<String>,
) -> Result<(), InlineReportError> {
    match value {
        Value::String(s) => {
            reject_unsafe_string_payload(s)?;
            out.push(s.clone());
            Ok(())
        }
        Value::Array(items) => {
            for item in items {
                collect_and_check_all_strings(item, out)?;
            }
            Ok(())
        }
        Value::Object(map) => {
            for v in map.values() {
                collect_and_check_all_strings(v, out)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn has_authorization_bearer_prefix(prefix: &str) -> bool {
    let trimmed =
        prefix.trim_end_matches(|c: char| c.is_ascii_whitespace() || matches!(c, '"' | '\''));
    let Some(before_colon) = trimmed.strip_suffix(':') else {
        return false;
    };
    before_colon
        .trim_end_matches(|c: char| c.is_ascii_whitespace() || matches!(c, '"' | '\''))
        .ends_with("authorization")
}

fn looks_like_bearer_token(token: &str) -> bool {
    if token.len() < 8 {
        return false;
    }
    if SAFE_BEARER_PROSE_WORDS.contains(&token) {
        return false;
    }
    let has_non_alpha = token
        .bytes()
        .any(|b| b.is_ascii_digit() || matches!(b, b'-' | b'_' | b'.' | b'+' | b'/' | b'='));
    has_non_alpha || token.len() >= 12
}

fn has_bearer_secret(lowered: &str) -> bool {
    let bytes = lowered.as_bytes();
    let needle = b"bearer";
    let mut start = 0usize;
    while let Some(rel) = lowered[start..].find("bearer") {
        let pos = start + rel;
        let boundary_ok = pos == 0 || !bytes[pos - 1].is_ascii_alphanumeric();
        let after = pos + needle.len();
        if boundary_ok && after < bytes.len() && bytes[after].is_ascii_whitespace() {
            let rest = lowered[after..].trim_start_matches(|c: char| c.is_ascii_whitespace());
            let token_len = rest
                .bytes()
                .take_while(|b| {
                    b.is_ascii_alphanumeric()
                        || matches!(b, b'-' | b'_' | b'.' | b'+' | b'/' | b'=')
                })
                .count();
            let raw_token = &rest[..token_len];
            let token = raw_token.trim_end_matches(['.', ',', ';', ')', ']', '"', '\'']);
            if has_authorization_bearer_prefix(&lowered[..pos]) && !token.is_empty() {
                return true;
            }
            if looks_like_bearer_token(token) {
                return true;
            }
        }
        start = pos + needle.len();
    }
    false
}

fn parse_metric_number_len(rest: &str, allow_thousands: bool) -> Option<usize> {
    let bytes = rest.as_bytes();
    if allow_thousands {
        let lead_digits = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
        if (1..=3).contains(&lead_digits) && bytes.get(lead_digits) == Some(&b',') {
            let mut cur = lead_digits;
            while bytes.get(cur) == Some(&b',') {
                let group = bytes
                    .get(cur + 1..cur + 4)
                    .is_some_and(|g| g.iter().all(u8::is_ascii_digit));
                if !group {
                    return None;
                }
                cur += 4;
            }
            if bytes.get(cur).is_some_and(u8::is_ascii_digit) {
                return None;
            }
            if bytes.get(cur) == Some(&b'.') {
                cur += 1;
                let frac = bytes[cur..]
                    .iter()
                    .take_while(|b| b.is_ascii_digit())
                    .count();
                cur += frac;
            }
            return Some(cur);
        }
    }
    let mut num_len = 0usize;
    let mut digit_count = 0usize;
    let mut dot_count = 0usize;
    for &b in bytes {
        if b.is_ascii_digit() {
            digit_count += 1;
            num_len += 1;
        } else if b == b'.' && dot_count == 0 {
            dot_count += 1;
            num_len += 1;
        } else {
            break;
        }
    }
    (digit_count > 0).then_some(num_len)
}

fn is_benign_metric_value(val: &str, require_unit: bool) -> bool {
    let rest = val.strip_prefix('-').unwrap_or(val);
    let Some(num_len) = parse_metric_number_len(rest, !require_unit) else {
        return false;
    };
    let suffix = &rest[num_len..];
    if require_unit {
        matches!(
            suffix,
            "k" | "m" | "b" | "%" | "건" | "개" | "회" | "명" | "ms" | "s" | "kb" | "mb" | "gb"
        )
    } else {
        matches!(
            suffix,
            "" | "k"
                | "m"
                | "b"
                | "%"
                | "건"
                | "개"
                | "회"
                | "명"
                | "ms"
                | "s"
                | "kb"
                | "mb"
                | "gb"
        )
    }
}

fn has_credential_assignment(lowered: &str) -> bool {
    let bytes = lowered.as_bytes();
    for key in CREDENTIAL_ASSIGN_KEYS {
        let mut start = 0usize;
        while let Some(rel) = lowered[start..].find(key) {
            let pos = start + rel;
            let before_ok = pos == 0 || !bytes[pos - 1].is_ascii_alphanumeric();
            let standalone_key = pos == 0 || !matches!(bytes[pos - 1], b'_' | b'-');
            let after_key = pos + key.len();
            if before_ok && after_key < bytes.len() {
                let tail =
                    lowered[after_key..].trim_start_matches(|c: char| c.is_ascii_whitespace());
                if let Some((sep, after_sep)) = tail
                    .strip_prefix('=')
                    .map(|r| ('=', r))
                    .or_else(|| tail.strip_prefix(':').map(|r| (':', r)))
                {
                    let val = after_sep.trim_start_matches(|c: char| c.is_ascii_whitespace());
                    let val_prefix: String = val
                        .chars()
                        .take_while(|c| !c.is_whitespace() && !matches!(c, '}' | ']'))
                        .collect();
                    let val_unquoted = val_prefix.trim_matches(['"', '\'']);
                    let val_clean = val_unquoted.trim_end_matches([',', ';']);
                    if !val_clean.is_empty() {
                        let exempt_metric = sep == ':'
                            && standalone_key
                            && !val_clean.contains(';')
                            && match key {
                                "token" => is_benign_metric_value(val_clean, false),
                                "secret" => {
                                    !val_clean.contains(',')
                                        && is_benign_metric_value(val_clean, true)
                                }
                                _ => false,
                            };
                        if !exempt_metric {
                            return true;
                        }
                    }
                }
            }
            start = pos + key.len();
        }
    }
    false
}

pub fn has_inline_report_secret(text: &str) -> bool {
    let lowered = text.to_ascii_lowercase();
    has_bearer_secret(&lowered) || has_credential_assignment(&lowered)
}

fn normalize_match_text(text: &str) -> String {
    text.to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn is_negated_authority_prefix(normalized: &str, pos: usize) -> bool {
    let before = &normalized[..pos];
    before.ends_with('비')
        || before.ends_with("un")
        || before.ends_with("non-")
        || before.ends_with("non ")
}

fn contains_unnegated_phrase(normalized: &str, phrase: &str) -> bool {
    let mut start = 0usize;
    while let Some(rel) = normalized[start..].find(phrase) {
        let pos = start + rel;
        let negated = (phrase.starts_with("공식") || phrase.starts_with("official"))
            && is_negated_authority_prefix(normalized, pos);
        if !negated {
            return true;
        }
        start = pos + phrase.len();
    }
    false
}

fn has_official_ko_metering_span(normalized: &str) -> bool {
    let mut start = 0usize;
    while let Some(rel) = normalized[start..].find("공식") {
        let pos = start + rel;
        let negated = is_negated_authority_prefix(normalized, pos);
        let after = pos + "공식".len();
        if !negated {
            let clause: String = normalized[after..]
                .chars()
                .take(16)
                .take_while(|c| !matches!(c, ',' | ';' | '/' | '.'))
                .collect();
            if OFFICIAL_KO_METERING_TERMS
                .iter()
                .any(|term| clause.contains(term))
            {
                return true;
            }
        }
        start = after;
    }
    false
}

fn check_title_authority_mimicry(title: &str) -> Result<(), InlineReportError> {
    if is_forbidden_title(title) {
        return Err(InlineReportError::new(
            InlineReportErrorCode::AuthorityMimicry,
            "inline report title mimics host authority chrome",
        ));
    }
    let normalized = normalize_match_text(title);
    if normalized.contains(FORBIDDEN_GRANT_PHRASE)
        || FORBIDDEN_TITLE_AUTHORITY_PHRASES
            .iter()
            .any(|phrase| contains_unnegated_phrase(&normalized, phrase))
        || has_official_ko_metering_span(&normalized)
    {
        return Err(InlineReportError::new(
            InlineReportErrorCode::AuthorityMimicry,
            "inline report title mimics approval or verification state",
        ));
    }
    Ok(())
}

fn check_source_authority_mimicry(source: &str) -> Result<(), InlineReportError> {
    if is_forbidden_title(source) {
        return Err(InlineReportError::new(
            InlineReportErrorCode::AuthorityMimicry,
            "inline report source mimics host authority chrome",
        ));
    }
    let normalized = normalize_match_text(source);
    if FORBIDDEN_SOURCE_AUTHORITY_PHRASES
        .iter()
        .any(|phrase| contains_unnegated_phrase(&normalized, phrase))
        || has_official_ko_metering_span(&normalized)
    {
        return Err(InlineReportError::new(
            InlineReportErrorCode::AuthorityMimicry,
            "inline report source mimics approval or verification state",
        ));
    }
    Ok(())
}

fn check_data_text_authority_mimicry(text: &str) -> Result<(), InlineReportError> {
    if is_forbidden_title(text) {
        return Err(InlineReportError::new(
            InlineReportErrorCode::AuthorityMimicry,
            "inline report text mimics host authority chrome",
        ));
    }
    let normalized = normalize_match_text(text);
    if FORBIDDEN_CELL_TOKEN_PHRASES
        .iter()
        .any(|phrase| normalized.contains(phrase))
    {
        return Err(InlineReportError::new(
            InlineReportErrorCode::AuthorityMimicry,
            "inline report text contains forged authority token",
        ));
    }
    Ok(())
}

fn reject_unknown_keys(
    map: &Map<String, Value>,
    allowed: &[&str],
    context: &str,
) -> Result<(), InlineReportError> {
    for key in map.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(InlineReportError::new(
                InlineReportErrorCode::InvalidReport,
                format!("unknown field in {context}"),
            ));
        }
    }
    Ok(())
}

fn is_leap_year(year: u32) -> bool {
    (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400)
}

fn days_in_month(year: u32, month: u32) -> u32 {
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
        _ => 0,
    }
}

fn parse_ascii_digits(bytes: &[u8], start: usize, len: usize) -> Option<u32> {
    let slice = bytes.get(start..start + len)?;
    let mut acc = 0u32;
    for &b in slice {
        if !b.is_ascii_digit() {
            return None;
        }
        acc = acc * 10 + u32::from(b - b'0');
    }
    Some(acc)
}

fn is_valid_rfc3339(value: &str) -> bool {
    if value.is_empty() || value.chars().count() > INLINE_REPORT_MAX_AS_OF_CHARS {
        return false;
    }
    let bytes = value.as_bytes();
    if bytes.len() < 20 {
        return false;
    }
    let Some(year) = parse_ascii_digits(bytes, 0, 4) else {
        return false;
    };
    if bytes.get(4) != Some(&b'-') {
        return false;
    }
    let Some(month) = parse_ascii_digits(bytes, 5, 2) else {
        return false;
    };
    if bytes.get(7) != Some(&b'-') {
        return false;
    }
    let Some(day) = parse_ascii_digits(bytes, 8, 2) else {
        return false;
    };
    if !(1..=12).contains(&month) || day < 1 || day > days_in_month(year, month) {
        return false;
    }
    if !matches!(bytes.get(10), Some(b'T' | b't')) {
        return false;
    }
    let Some(hour) = parse_ascii_digits(bytes, 11, 2) else {
        return false;
    };
    if bytes.get(13) != Some(&b':') {
        return false;
    }
    let Some(minute) = parse_ascii_digits(bytes, 14, 2) else {
        return false;
    };
    if bytes.get(16) != Some(&b':') {
        return false;
    }
    let Some(second) = parse_ascii_digits(bytes, 17, 2) else {
        return false;
    };
    if hour > 23 || minute > 59 || second > 59 {
        return false;
    }
    let mut pos = 19usize;
    if bytes.get(pos) == Some(&b'.') {
        pos += 1;
        let frac_start = pos;
        while pos < bytes.len() && bytes[pos].is_ascii_digit() {
            pos += 1;
        }
        if pos == frac_start {
            return false;
        }
    }
    match bytes.get(pos) {
        Some(b'Z' | b'z') => pos + 1 == bytes.len(),
        Some(b'+' | b'-') => {
            if pos + 6 != bytes.len() || bytes.get(pos + 3) != Some(&b':') {
                return false;
            }
            let Some(off_h) = parse_ascii_digits(bytes, pos + 1, 2) else {
                return false;
            };
            let Some(off_m) = parse_ascii_digits(bytes, pos + 4, 2) else {
                return false;
            };
            off_h <= 23 && off_m <= 59
        }
        _ => false,
    }
}

fn validate_non_empty_chars(
    text: &str,
    max_chars: usize,
    code: InlineReportErrorCode,
    field: &str,
) -> Result<(), InlineReportError> {
    if text.trim().is_empty() {
        return Err(InlineReportError::new(
            code,
            format!("{field} must not be empty"),
        ));
    }
    if text.chars().count() > max_chars {
        return Err(InlineReportError::new(
            code,
            format!("{field} exceeds maximum length of {max_chars} characters"),
        ));
    }
    Ok(())
}

fn validate_structure_and_keys(root: &Map<String, Value>) -> Result<(), InlineReportError> {
    reject_unknown_keys(
        root,
        &[
            "version",
            "title",
            "source",
            "asOf",
            "kpis",
            "comparison",
            "progress",
            "table",
        ],
        "root",
    )?;
    let version = root.get("version").and_then(Value::as_u64);
    if version != Some(INLINE_REPORT_VERSION) {
        return Err(InlineReportError::new(
            InlineReportErrorCode::InvalidReport,
            "version must be integer 1",
        ));
    }
    if !matches!(root.get("title"), Some(Value::String(_))) {
        return Err(InlineReportError::new(
            InlineReportErrorCode::InvalidReport,
            "title must be a string",
        ));
    }
    if !matches!(root.get("source"), Some(Value::String(_))) {
        return Err(InlineReportError::new(
            InlineReportErrorCode::InvalidReport,
            "source must be a string",
        ));
    }
    if let Some(as_of) = root.get("asOf")
        && !as_of.is_string()
    {
        return Err(InlineReportError::new(
            InlineReportErrorCode::InvalidReport,
            "asOf must be a string when present",
        ));
    }
    let has_kpis = root.contains_key("kpis");
    let has_comparison = root.contains_key("comparison");
    let has_progress = root.contains_key("progress");
    let has_table = root.contains_key("table");
    if !has_kpis && !has_comparison && !has_progress && !has_table {
        return Err(InlineReportError::new(
            InlineReportErrorCode::InvalidReport,
            "inline report requires at least one section",
        ));
    }
    if let Some(kpis_val) = root.get("kpis") {
        let arr = kpis_val.as_array().ok_or_else(|| {
            InlineReportError::new(
                InlineReportErrorCode::InvalidReport,
                "kpis must be an array",
            )
        })?;
        for item in arr {
            let obj = item.as_object().ok_or_else(|| {
                InlineReportError::new(
                    InlineReportErrorCode::InvalidReport,
                    "each kpi entry must be an object",
                )
            })?;
            reject_unknown_keys(obj, &["label", "value", "unit", "baseline"], "kpis[]")?;
        }
    }
    if let Some(comp_val) = root.get("comparison") {
        let obj = comp_val.as_object().ok_or_else(|| {
            InlineReportError::new(
                InlineReportErrorCode::InvalidReport,
                "comparison must be an object",
            )
        })?;
        reject_unknown_keys(obj, &["title", "unit", "items"], "comparison")?;
        if let Some(items_arr) = obj.get("items").and_then(Value::as_array) {
            for item in items_arr {
                if let Some(item_obj) = item.as_object() {
                    reject_unknown_keys(item_obj, &["label", "value"], "comparison.items[]")?;
                }
            }
        }
    }
    if let Some(prog_val) = root.get("progress") {
        let arr = prog_val.as_array().ok_or_else(|| {
            InlineReportError::new(
                InlineReportErrorCode::InvalidReport,
                "progress must be an array",
            )
        })?;
        for item in arr {
            if let Some(obj) = item.as_object() {
                reject_unknown_keys(obj, &["label", "current", "total"], "progress[]")?;
            }
        }
    }
    if let Some(table_val) = root.get("table") {
        let obj = table_val.as_object().ok_or_else(|| {
            InlineReportError::new(
                InlineReportErrorCode::InvalidReport,
                "table must be an object",
            )
        })?;
        reject_unknown_keys(obj, &["columns", "rows"], "table")?;
    }
    Ok(())
}

fn check_all_authority_mimicry(root: &Map<String, Value>) -> Result<(), InlineReportError> {
    if let Some(title) = root.get("title").and_then(Value::as_str) {
        check_title_authority_mimicry(title)?;
    }
    if let Some(source) = root.get("source").and_then(Value::as_str) {
        check_source_authority_mimicry(source)?;
    }
    if let Some(as_of) = root.get("asOf").and_then(Value::as_str) {
        check_data_text_authority_mimicry(as_of)?;
    }
    if let Some(kpis) = root.get("kpis").and_then(Value::as_array) {
        for item in kpis {
            if let Some(label) = item.get("label").and_then(Value::as_str) {
                check_data_text_authority_mimicry(label)?;
            }
            if let Some(unit) = item.get("unit").and_then(Value::as_str) {
                check_data_text_authority_mimicry(unit)?;
            }
        }
    }
    if let Some(comp) = root.get("comparison").and_then(Value::as_object) {
        if let Some(title) = comp.get("title").and_then(Value::as_str) {
            check_title_authority_mimicry(title)?;
        }
        if let Some(unit) = comp.get("unit").and_then(Value::as_str) {
            check_data_text_authority_mimicry(unit)?;
        }
        if let Some(items) = comp.get("items").and_then(Value::as_array) {
            for item in items {
                if let Some(label) = item.get("label").and_then(Value::as_str) {
                    check_data_text_authority_mimicry(label)?;
                }
            }
        }
    }
    if let Some(progress) = root.get("progress").and_then(Value::as_array) {
        for item in progress {
            if let Some(label) = item.get("label").and_then(Value::as_str) {
                check_data_text_authority_mimicry(label)?;
            }
        }
    }
    if let Some(table) = root.get("table").and_then(Value::as_object) {
        if let Some(cols) = table.get("columns").and_then(Value::as_array) {
            for col in cols {
                if let Some(s) = col.as_str() {
                    check_data_text_authority_mimicry(s)?;
                }
            }
        }
        if let Some(rows) = table.get("rows").and_then(Value::as_array) {
            for row in rows {
                if let Some(cells) = row.as_array() {
                    for cell in cells {
                        if let Some(s) = cell.as_str() {
                            check_data_text_authority_mimicry(s)?;
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

fn validate_and_build_input(
    root: &Map<String, Value>,
) -> Result<InlineReportInput, InlineReportError> {
    let raw_title = root.get("title").and_then(Value::as_str).ok_or_else(|| {
        InlineReportError::new(InlineReportErrorCode::InvalidReport, "title is required")
    })?;
    validate_non_empty_chars(
        raw_title,
        INLINE_REPORT_MAX_TITLE_CHARS,
        InlineReportErrorCode::InvalidReport,
        "title",
    )?;
    let title = raw_title.trim().to_string();
    let source = root
        .get("source")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            InlineReportError::new(InlineReportErrorCode::InvalidReport, "source is required")
        })?
        .to_string();
    validate_non_empty_chars(
        &source,
        INLINE_REPORT_MAX_SOURCE_CHARS,
        InlineReportErrorCode::InvalidReport,
        "source",
    )?;
    let as_of = match root.get("asOf").and_then(Value::as_str) {
        Some(s) => {
            if !is_valid_rfc3339(s) {
                return Err(InlineReportError::new(
                    InlineReportErrorCode::InvalidReport,
                    "asOf must be a valid RFC 3339 timestamp within 35 characters",
                ));
            }
            Some(s.to_string())
        }
        None => None,
    };

    let kpis = match root.get("kpis").and_then(Value::as_array) {
        Some(arr) => {
            if arr.is_empty() || arr.len() > INLINE_REPORT_MAX_KPIS {
                return Err(InlineReportError::new(
                    InlineReportErrorCode::InvalidReport,
                    "kpis must contain 1 to 4 entries",
                ));
            }
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                let obj = item.as_object().ok_or_else(|| {
                    InlineReportError::new(
                        InlineReportErrorCode::InvalidReport,
                        "each kpi entry must be an object",
                    )
                })?;
                let label = obj
                    .get("label")
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        InlineReportError::new(
                            InlineReportErrorCode::InvalidReport,
                            "kpi.label must be a string",
                        )
                    })?
                    .to_string();
                validate_non_empty_chars(
                    &label,
                    INLINE_REPORT_MAX_LABEL_CHARS,
                    InlineReportErrorCode::InvalidReport,
                    "kpi.label",
                )?;
                let value_num = obj.get("value").and_then(Value::as_number).ok_or_else(|| {
                    InlineReportError::new(
                        InlineReportErrorCode::InvalidReport,
                        "kpi.value must be a finite number",
                    )
                })?;
                let value = ExactDec::from_json_number(value_num).ok_or_else(|| {
                    InlineReportError::new(
                        InlineReportErrorCode::InvalidReport,
                        "kpi.value is out of range or non-finite",
                    )
                })?;
                let unit = obj
                    .get("unit")
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        InlineReportError::new(
                            InlineReportErrorCode::InvalidReport,
                            "kpi.unit must be a string",
                        )
                    })?
                    .to_string();
                validate_non_empty_chars(
                    &unit,
                    INLINE_REPORT_MAX_UNIT_CHARS,
                    InlineReportErrorCode::InvalidReport,
                    "kpi.unit",
                )?;
                let baseline = match obj.get("baseline") {
                    Some(v) => {
                        let b_num = v.as_number().ok_or_else(|| {
                            InlineReportError::new(
                                InlineReportErrorCode::InvalidReport,
                                "kpi.baseline must be a finite number",
                            )
                        })?;
                        Some(ExactDec::from_json_number(b_num).ok_or_else(|| {
                            InlineReportError::new(
                                InlineReportErrorCode::InvalidReport,
                                "kpi.baseline is out of range or non-finite",
                            )
                        })?)
                    }
                    None => None,
                };
                out.push(InlineReportKpiInput {
                    label,
                    value,
                    unit,
                    baseline,
                });
            }
            Some(out)
        }
        None => None,
    };

    let comparison = match root.get("comparison").and_then(Value::as_object) {
        Some(obj) => {
            let raw_comp_title = obj.get("title").and_then(Value::as_str).ok_or_else(|| {
                InlineReportError::new(
                    InlineReportErrorCode::InvalidComparison,
                    "comparison.title must be a string",
                )
            })?;
            validate_non_empty_chars(
                raw_comp_title,
                INLINE_REPORT_MAX_TITLE_CHARS,
                InlineReportErrorCode::InvalidComparison,
                "comparison.title",
            )?;
            let comp_title = raw_comp_title.trim().to_string();
            let unit = obj
                .get("unit")
                .and_then(Value::as_str)
                .ok_or_else(|| {
                    InlineReportError::new(
                        InlineReportErrorCode::InvalidComparison,
                        "comparison.unit must be a string",
                    )
                })?
                .to_string();
            validate_non_empty_chars(
                &unit,
                INLINE_REPORT_MAX_UNIT_CHARS,
                InlineReportErrorCode::InvalidComparison,
                "comparison.unit",
            )?;
            let items_arr = obj.get("items").and_then(Value::as_array).ok_or_else(|| {
                InlineReportError::new(
                    InlineReportErrorCode::InvalidComparison,
                    "comparison.items must be an array",
                )
            })?;
            if !(INLINE_REPORT_MIN_COMPARISON_ITEMS..=INLINE_REPORT_MAX_COMPARISON_ITEMS)
                .contains(&items_arr.len())
            {
                return Err(InlineReportError::new(
                    InlineReportErrorCode::InvalidComparison,
                    "comparison.items must contain 2 to 8 entries",
                ));
            }
            let mut seen_labels = HashSet::with_capacity(items_arr.len());
            let mut items = Vec::with_capacity(items_arr.len());
            for item in items_arr {
                let item_obj = item.as_object().ok_or_else(|| {
                    InlineReportError::new(
                        InlineReportErrorCode::InvalidComparison,
                        "each comparison item must be an object",
                    )
                })?;
                let label = item_obj
                    .get("label")
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        InlineReportError::new(
                            InlineReportErrorCode::InvalidComparison,
                            "comparison item label must be a string",
                        )
                    })?
                    .to_string();
                validate_non_empty_chars(
                    &label,
                    INLINE_REPORT_MAX_LABEL_CHARS,
                    InlineReportErrorCode::InvalidComparison,
                    "comparison item label",
                )?;
                if !seen_labels.insert(label.trim().to_string()) {
                    return Err(InlineReportError::new(
                        InlineReportErrorCode::InvalidComparison,
                        "comparison item labels must be unique",
                    ));
                }
                let value_num = item_obj
                    .get("value")
                    .and_then(Value::as_number)
                    .ok_or_else(|| {
                        InlineReportError::new(
                            InlineReportErrorCode::InvalidComparison,
                            "comparison item value must be a finite number",
                        )
                    })?;
                let value = ExactDec::from_json_number(value_num).ok_or_else(|| {
                    InlineReportError::new(
                        InlineReportErrorCode::InvalidComparison,
                        "comparison item value is out of range or non-finite",
                    )
                })?;
                if value.is_negative() {
                    return Err(InlineReportError::new(
                        InlineReportErrorCode::InvalidComparison,
                        "comparison values must be non-negative; use table for signed values",
                    ));
                }
                items.push(InlineReportComparisonItemInput { label, value });
            }
            Some(InlineReportComparisonInput {
                title: comp_title,
                unit,
                items,
            })
        }
        None => None,
    };

    let progress = match root.get("progress").and_then(Value::as_array) {
        Some(arr) => {
            if arr.is_empty() || arr.len() > INLINE_REPORT_MAX_PROGRESS_ITEMS {
                return Err(InlineReportError::new(
                    InlineReportErrorCode::InvalidProgress,
                    "progress must contain 1 to 6 entries",
                ));
            }
            let mut items = Vec::with_capacity(arr.len());
            for item in arr {
                let obj = item.as_object().ok_or_else(|| {
                    InlineReportError::new(
                        InlineReportErrorCode::InvalidProgress,
                        "each progress entry must be an object",
                    )
                })?;
                let label = obj
                    .get("label")
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        InlineReportError::new(
                            InlineReportErrorCode::InvalidProgress,
                            "progress.label must be a string",
                        )
                    })?
                    .to_string();
                validate_non_empty_chars(
                    &label,
                    INLINE_REPORT_MAX_LABEL_CHARS,
                    InlineReportErrorCode::InvalidProgress,
                    "progress.label",
                )?;
                let current = obj.get("current").and_then(Value::as_u64).ok_or_else(|| {
                    InlineReportError::new(
                        InlineReportErrorCode::InvalidProgress,
                        "progress.current must be a non-negative integer",
                    )
                })?;
                let total = obj.get("total").and_then(Value::as_u64).ok_or_else(|| {
                    InlineReportError::new(
                        InlineReportErrorCode::InvalidProgress,
                        "progress.total must be a positive integer",
                    )
                })?;
                if total == 0 || total > INLINE_REPORT_MAX_PROGRESS_VALUE {
                    return Err(InlineReportError::new(
                        InlineReportErrorCode::InvalidProgress,
                        "progress.total must be between 1 and 1000000000",
                    ));
                }
                if current > INLINE_REPORT_MAX_PROGRESS_VALUE || current > total {
                    return Err(InlineReportError::new(
                        InlineReportErrorCode::InvalidProgress,
                        "progress.current must be between 0 and progress.total",
                    ));
                }
                items.push(InlineReportProgressInput {
                    label,
                    current,
                    total,
                });
            }
            Some(items)
        }
        None => None,
    };

    let table = match root.get("table").and_then(Value::as_object) {
        Some(obj) => {
            let cols_arr = obj
                .get("columns")
                .and_then(Value::as_array)
                .ok_or_else(|| {
                    InlineReportError::new(
                        InlineReportErrorCode::InvalidTable,
                        "table.columns must be an array",
                    )
                })?;
            if cols_arr.is_empty() || cols_arr.len() > INLINE_REPORT_MAX_TABLE_COLUMNS {
                return Err(InlineReportError::new(
                    InlineReportErrorCode::InvalidTable,
                    "table.columns must contain 1 to 6 column names",
                ));
            }
            let mut seen_cols = HashSet::with_capacity(cols_arr.len());
            let mut columns = Vec::with_capacity(cols_arr.len());
            for col in cols_arr {
                let name = col.as_str().ok_or_else(|| {
                    InlineReportError::new(
                        InlineReportErrorCode::InvalidTable,
                        "table column names must be strings",
                    )
                })?;
                validate_non_empty_chars(
                    name,
                    INLINE_REPORT_MAX_COLUMN_CHARS,
                    InlineReportErrorCode::InvalidTable,
                    "table column",
                )?;
                if !seen_cols.insert(name.trim().to_string()) {
                    return Err(InlineReportError::new(
                        InlineReportErrorCode::InvalidTable,
                        "table column names must be unique",
                    ));
                }
                columns.push(name.to_string());
            }
            let rows_arr = obj.get("rows").and_then(Value::as_array).ok_or_else(|| {
                InlineReportError::new(
                    InlineReportErrorCode::InvalidTable,
                    "table.rows must be an array",
                )
            })?;
            if rows_arr.is_empty() || rows_arr.len() > INLINE_REPORT_MAX_TABLE_ROWS {
                return Err(InlineReportError::new(
                    InlineReportErrorCode::InvalidTable,
                    "table.rows must contain 1 to 12 rows",
                ));
            }
            let expected_width = columns.len();
            let mut rows = Vec::with_capacity(rows_arr.len());
            for row_val in rows_arr {
                let cells_arr = row_val.as_array().ok_or_else(|| {
                    InlineReportError::new(
                        InlineReportErrorCode::InvalidTable,
                        "each table row must be an array",
                    )
                })?;
                if cells_arr.len() != expected_width {
                    return Err(InlineReportError::new(
                        InlineReportErrorCode::InvalidTable,
                        "table row length must match columns length",
                    ));
                }
                let mut cells = Vec::with_capacity(expected_width);
                for cell_val in cells_arr {
                    let cell = cell_val.as_str().ok_or_else(|| {
                        InlineReportError::new(
                            InlineReportErrorCode::InvalidTable,
                            "table cells must be strings",
                        )
                    })?;
                    if cell.chars().count() > INLINE_REPORT_MAX_CELL_CHARS {
                        return Err(InlineReportError::new(
                            InlineReportErrorCode::InvalidTable,
                            "table cell exceeds maximum length of 96 characters",
                        ));
                    }
                    cells.push(cell.to_string());
                }
                rows.push(cells);
            }
            Some(InlineReportTableInput { columns, rows })
        }
        None => None,
    };

    Ok(InlineReportInput {
        title,
        source,
        as_of,
        kpis,
        comparison,
        progress,
        table,
    })
}

fn map_a2ui_error(err: A2UiExpressError, prefix: &str) -> InlineReportError {
    let code = match err.code {
        A2UiRejectionCode::AuthorityMimicry | A2UiRejectionCode::ForgedTrustField => {
            InlineReportErrorCode::AuthorityMimicry
        }
        _ => InlineReportErrorCode::ReportCompileFailed,
    };
    InlineReportError::new(code, format!("{prefix}: {}", err.code.as_str()))
}

fn compile_section_block(
    block_id_prefix: &str,
    fence_index: usize,
    title: &str,
    columns: Vec<String>,
    rows: Vec<Vec<String>>,
    report_meta: Value,
) -> Result<(CompiledInlineReportBlock, usize), InlineReportError> {
    let block_id = format!("{block_id_prefix}:{fence_index}");
    let mut block_obj = Map::new();
    block_obj.insert("kind".to_string(), Value::String("table".to_string()));
    block_obj.insert("title".to_string(), Value::String(title.to_string()));
    block_obj.insert(
        "columns".to_string(),
        Value::Array(columns.into_iter().map(Value::String).collect()),
    );
    block_obj.insert(
        "rows".to_string(),
        Value::Array(
            rows.into_iter()
                .map(|r| Value::Array(r.into_iter().map(Value::String).collect()))
                .collect(),
        ),
    );
    let block = Value::Object(block_obj);

    let mut a2ui = compile_report_table_a2ui_express(&block_id, &block)
        .map_err(|err| map_a2ui_error(err, "A2UI Express compilation failed"))?;

    let component_count = a2ui
        .get("components")
        .and_then(Value::as_array)
        .map(Vec::len)
        .ok_or_else(|| {
            InlineReportError::new(
                InlineReportErrorCode::ReportCompileFailed,
                "compiled surface missing components array",
            )
        })?;
    if component_count > INLINE_REPORT_MAX_COMPONENTS {
        return Err(InlineReportError::new(
            InlineReportErrorCode::ReportCompileFailed,
            "compiled surface exceeds maximum component budget",
        ));
    }

    let data_model = a2ui
        .as_object_mut()
        .and_then(|obj| obj.get_mut("dataModel"))
        .and_then(Value::as_object_mut)
        .ok_or_else(|| {
            InlineReportError::new(
                InlineReportErrorCode::ReportCompileFailed,
                "compiled surface missing dataModel object",
            )
        })?;
    data_model.insert("report".to_string(), report_meta);

    let mut wrapper = Map::new();
    wrapper.insert(
        "version".to_string(),
        Value::String(A2UI_WIRE_VERSION.to_string()),
    );
    wrapper.insert("createSurface".to_string(), a2ui.clone());
    let options = inline_report_a2ui_options(&block_id);
    validate_wire_messages(&[Value::Object(wrapper)], &options, A2UiReplayMode::Live)
        .map_err(|err| map_a2ui_error(err, "compiled surface validation failed"))?;

    if let Some(obj) = a2ui.as_object_mut() {
        obj.insert(
            "version".to_string(),
            Value::String(A2UI_WIRE_VERSION.to_string()),
        );
    }

    Ok((
        CompiledInlineReportBlock {
            block_id,
            fence_index,
            presentation: INLINE_REPORT_PRESENTATION.to_string(),
            block,
            a2ui,
        },
        component_count,
    ))
}

fn base_report_meta(
    role: InlineReportRole,
    source: &str,
    as_of: Option<&str>,
) -> Map<String, Value> {
    let mut meta = Map::new();
    meta.insert("role".to_string(), Value::String(role.as_str().to_string()));
    meta.insert("source".to_string(), Value::String(source.to_string()));
    if let Some(ts) = as_of {
        meta.insert("asOf".to_string(), Value::String(ts.to_string()));
    }
    meta
}

fn section_title(report_title: &str, section_count: usize, suffix: &str) -> String {
    if section_count == 1 {
        report_title.to_string()
    } else {
        format!("{report_title} — {suffix}")
    }
}

fn compile_normalized_input(
    input: InlineReportInput,
    block_id_prefix: &str,
) -> Result<CompiledInlineReport, InlineReportError> {
    if block_id_prefix.trim().is_empty() || has_unsafe_control_or_bidi(block_id_prefix) {
        return Err(InlineReportError::new(
            InlineReportErrorCode::ReportCompileFailed,
            "block id prefix is empty or contains unsafe characters",
        ));
    }

    let section_count = usize::from(input.kpis.is_some())
        + usize::from(input.comparison.is_some())
        + usize::from(input.progress.is_some())
        + usize::from(input.table.is_some());

    let mut blocks = Vec::with_capacity(section_count);
    let mut total_components = 0usize;
    let mut summary_parts = Vec::with_capacity(section_count);

    if let Some(kpis) = &input.kpis {
        let has_any_baseline = kpis.iter().any(|k| k.baseline.is_some());
        let columns = if has_any_baseline {
            vec![
                "지표".to_string(),
                "값".to_string(),
                "기준값".to_string(),
                "차이".to_string(),
                "증감률".to_string(),
            ]
        } else {
            vec!["지표".to_string(), "값".to_string()]
        };
        let mut rows = Vec::with_capacity(kpis.len());
        let mut items = Vec::with_capacity(kpis.len());
        for kpi in kpis {
            let value_cell = format!("{} {}", kpi.value.to_display_string(), kpi.unit);
            let value_num = kpi.value.to_json_number()?;
            let mut baseline_num = None;
            let mut delta_num = None;
            let mut delta_pct_num = None;
            if has_any_baseline {
                match &kpi.baseline {
                    Some(base) => {
                        let base_cell = format!("{} {}", base.to_display_string(), kpi.unit);
                        let delta = kpi.value.sub(base);
                        let delta_cell =
                            format!("{} {}", delta.to_signed_display_string(), kpi.unit);
                        baseline_num = Some(base.to_json_number()?);
                        delta_num = Some(delta.to_json_number()?);
                        let pct_cell = match compute_delta_pct_tenths(&kpi.value, base) {
                            Some(tenths) => {
                                delta_pct_num = Some(delta_pct_json_number(tenths)?);
                                format_delta_pct_cell(tenths)
                            }
                            None => "—".to_string(),
                        };
                        rows.push(vec![
                            kpi.label.clone(),
                            value_cell,
                            base_cell,
                            delta_cell,
                            pct_cell,
                        ]);
                    }
                    None => {
                        rows.push(vec![
                            kpi.label.clone(),
                            value_cell,
                            "—".to_string(),
                            "—".to_string(),
                            "—".to_string(),
                        ]);
                    }
                }
            } else {
                rows.push(vec![kpi.label.clone(), value_cell]);
            }
            items.push(InlineReportKpiItem {
                label: kpi.label.clone(),
                value: value_num,
                unit: kpi.unit.clone(),
                baseline: baseline_num,
                delta: delta_num,
                delta_pct: delta_pct_num,
            });
        }
        let mut meta =
            base_report_meta(InlineReportRole::Kpi, &input.source, input.as_of.as_deref());
        meta.insert(
            "items".to_string(),
            serde_json::to_value(items).map_err(|_| {
                InlineReportError::new(
                    InlineReportErrorCode::ReportCompileFailed,
                    "failed to serialize kpi report items",
                )
            })?,
        );
        let title = section_title(&input.title, section_count, "핵심 수치");
        let (compiled_block, comp_count) = compile_section_block(
            block_id_prefix,
            blocks.len(),
            &title,
            columns,
            rows,
            Value::Object(meta),
        )?;
        total_components += comp_count;
        blocks.push(compiled_block);
        summary_parts.push(format!("핵심 수치 {}건", kpis.len()));
    }

    if let Some(comp) = &input.comparison {
        let max_val = comp
            .items
            .iter()
            .map(|item| &item.value)
            .max_by(|a, b| a.cmp_dec(b));
        let columns = vec!["항목".to_string(), "값".to_string()];
        let mut rows = Vec::with_capacity(comp.items.len());
        let mut bar_bps_list = Vec::with_capacity(comp.items.len());
        let mut items = Vec::with_capacity(comp.items.len());
        for item in &comp.items {
            let bps = max_val
                .map(|max_v| compute_comparison_bar_bps(&item.value, max_v))
                .unwrap_or(0);
            rows.push(vec![
                item.label.clone(),
                format!("{} {}", item.value.to_display_string(), comp.unit),
            ]);
            bar_bps_list.push(bps);
            items.push(InlineReportComparisonItem {
                label: item.label.clone(),
                value: item.value.to_json_number()?,
                bar_bps: bps,
            });
        }
        let mut meta = base_report_meta(
            InlineReportRole::Comparison,
            &input.source,
            input.as_of.as_deref(),
        );
        meta.insert("unit".to_string(), Value::String(comp.unit.clone()));
        meta.insert(
            "barBps".to_string(),
            Value::Array(bar_bps_list.into_iter().map(Value::from).collect()),
        );
        meta.insert(
            "items".to_string(),
            serde_json::to_value(items).map_err(|_| {
                InlineReportError::new(
                    InlineReportErrorCode::ReportCompileFailed,
                    "failed to serialize comparison report items",
                )
            })?,
        );
        let (compiled_block, comp_count) = compile_section_block(
            block_id_prefix,
            blocks.len(),
            &comp.title,
            columns,
            rows,
            Value::Object(meta),
        )?;
        total_components += comp_count;
        blocks.push(compiled_block);
        summary_parts.push(format!("비교 {}항목", comp.items.len()));
    }

    if let Some(progress_items) = &input.progress {
        let columns = vec!["항목".to_string(), "진행".to_string()];
        let mut rows = Vec::with_capacity(progress_items.len());
        let mut bar_bps_list = Vec::with_capacity(progress_items.len());
        let mut items = Vec::with_capacity(progress_items.len());
        for item in progress_items {
            let (bps, display, is_complete) = compute_progress_metrics(item.current, item.total);
            rows.push(vec![item.label.clone(), display.clone()]);
            bar_bps_list.push(bps);
            items.push(InlineReportProgressItem {
                label: item.label.clone(),
                current: item.current,
                total: item.total,
                bar_bps: bps,
                display,
                is_complete,
            });
        }
        let mut meta = base_report_meta(
            InlineReportRole::Progress,
            &input.source,
            input.as_of.as_deref(),
        );
        meta.insert(
            "barBps".to_string(),
            Value::Array(bar_bps_list.into_iter().map(Value::from).collect()),
        );
        meta.insert(
            "items".to_string(),
            serde_json::to_value(items).map_err(|_| {
                InlineReportError::new(
                    InlineReportErrorCode::ReportCompileFailed,
                    "failed to serialize progress report items",
                )
            })?,
        );
        let title = section_title(&input.title, section_count, "진행률");
        let (compiled_block, comp_count) = compile_section_block(
            block_id_prefix,
            blocks.len(),
            &title,
            columns,
            rows,
            Value::Object(meta),
        )?;
        total_components += comp_count;
        blocks.push(compiled_block);
        summary_parts.push(format!("진행률 {}건", progress_items.len()));
    }

    if let Some(table) = &input.table {
        let meta = base_report_meta(
            InlineReportRole::Table,
            &input.source,
            input.as_of.as_deref(),
        );
        let title = section_title(&input.title, section_count, "세부 표");
        let (compiled_block, comp_count) = compile_section_block(
            block_id_prefix,
            blocks.len(),
            &title,
            table.columns.clone(),
            table.rows.clone(),
            Value::Object(meta),
        )?;
        total_components += comp_count;
        blocks.push(compiled_block);
        summary_parts.push(format!("표 {}행", table.rows.len()));
    }

    let compact_bytes = serde_json::to_vec(&blocks)
        .map_err(|_| {
            InlineReportError::new(
                InlineReportErrorCode::ReportCompileFailed,
                "failed to serialize compiled inline report blocks",
            )
        })?
        .len();
    if compact_bytes > INLINE_REPORT_MAX_COMPILED_BYTES {
        return Err(InlineReportError::new(
            InlineReportErrorCode::ReportTooLarge,
            "compiled inline report exceeds 96 KiB limit",
        ));
    }

    Ok(CompiledInlineReport {
        title: input.title,
        source: input.source,
        as_of: input.as_of,
        section_count,
        blocks,
        compact_bytes,
        component_count: total_components,
        summary_clause: summary_parts.join(", "),
    })
}

fn compile_parsed_value(
    value: &Value,
    block_id_prefix: &str,
    secret_check: &dyn Fn(&str) -> bool,
) -> Result<CompiledInlineReport, InlineReportError> {
    reject_forged_authority_keys_recursive(value)?;
    let root = value.as_object().ok_or_else(|| {
        InlineReportError::new(
            InlineReportErrorCode::InvalidReport,
            "inline report root must be a JSON object",
        )
    })?;
    validate_structure_and_keys(root)?;

    let mut all_strings = Vec::new();
    collect_and_check_all_strings(value, &mut all_strings)?;
    for s in &all_strings {
        if has_inline_report_secret(s) || secret_check(s) {
            return Err(InlineReportError::new(
                InlineReportErrorCode::SensitiveContent,
                "inline report contains sensitive credential content",
            ));
        }
    }

    check_all_authority_mimicry(root)?;
    let input = validate_and_build_input(root)?;
    compile_normalized_input(input, block_id_prefix)
}

pub fn compile_inline_report_json(
    raw: &str,
    block_id_prefix: &str,
) -> Result<CompiledInlineReport, InlineReportError> {
    compile_inline_report_json_with_secret_check(raw, block_id_prefix, |_| false)
}

pub fn compile_inline_report_json_with_secret_check(
    raw: &str,
    block_id_prefix: &str,
    secret_check: impl Fn(&str) -> bool,
) -> Result<CompiledInlineReport, InlineReportError> {
    let value = parse_strict_json(raw)?;
    compile_parsed_value(&value, block_id_prefix, &secret_check)
}

pub fn compile_inline_report_value(
    value: &Value,
    block_id_prefix: &str,
) -> Result<CompiledInlineReport, InlineReportError> {
    compile_inline_report_value_with_secret_check(value, block_id_prefix, |_| false)
}

pub fn compile_inline_report_value_with_secret_check(
    value: &Value,
    block_id_prefix: &str,
    secret_check: impl Fn(&str) -> bool,
) -> Result<CompiledInlineReport, InlineReportError> {
    let compact_len = serde_json::to_vec(value)
        .map_err(|_| {
            InlineReportError::new(
                InlineReportErrorCode::InvalidReport,
                "inline report failed canonical JSON serialization",
            )
        })?
        .len();
    if compact_len > INLINE_REPORT_MAX_INPUT_BYTES {
        return Err(InlineReportError::new(
            InlineReportErrorCode::ReportTooLarge,
            "inline report input exceeds 16 KiB limit",
        ));
    }
    compile_parsed_value(value, block_id_prefix, &secret_check)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use serde_json::Value;

    use super::{
        INLINE_REPORT_MAX_COMPILED_BYTES, INLINE_REPORT_MAX_COMPONENTS,
        INLINE_REPORT_MAX_INPUT_BYTES, InlineReportErrorCode, InlineReportRole,
        compile_inline_report_json, compile_inline_report_json_with_secret_check,
        compile_inline_report_value, is_inline_report_family, is_inline_report_presentation,
    };

    fn fixture_json(name: &str) -> Value {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .join("design/fixtures/inline-reports/v1")
            .join(name);
        let text = fs::read_to_string(&path).expect("fixture file must exist");
        serde_json::from_str(&text).expect("fixture must be valid JSON")
    }

    fn assert_matches_valid_fixture(name: &str) {
        let fixture = fixture_json(name);
        let input = &fixture["input"];
        let wire = &fixture["wire"];
        let prefix = wire["id"].as_str().expect("wire.id must be string");
        let expected_blocks = &wire["genuiBlocks"];
        let raw_input = serde_json::to_string(input).expect("serialize input");

        let compiled = compile_inline_report_json(&raw_input, prefix)
            .unwrap_or_else(|err| panic!("{name} failed unexpectedly: {err}"));

        assert_eq!(
            compiled.section_count,
            fixture["mcpResponse"]["data"]["sectionCount"]
                .as_u64()
                .expect("sectionCount") as usize,
            "{name} sectionCount mismatch"
        );
        let actual_blocks = compiled.to_genui_blocks_value().expect("blocks value");
        assert_eq!(
            &actual_blocks, expected_blocks,
            "{name} genuiBlocks mismatch"
        );
        assert!(compiled.compact_bytes <= INLINE_REPORT_MAX_COMPILED_BYTES);
        assert!(compiled.blocks.iter().all(
            |b| b.a2ui["components"].as_array().unwrap().len() <= INLINE_REPORT_MAX_COMPONENTS
        ));
        assert!(!compiled.fallback_prose_summary().trim().is_empty());
    }

    #[test]
    fn matches_fixtures_01_through_04_byte_for_byte() {
        assert_matches_valid_fixture("01-complete-report.json");
        assert_matches_valid_fixture("02-zero-values.json");
        assert_matches_valid_fixture("03-progress-boundaries.json");
        assert_matches_valid_fixture("04-table-limits.json");

        let f4 = fixture_json("04-table-limits.json");
        let prefix = f4["wire"]["id"].as_str().unwrap();
        let raw = serde_json::to_string(&f4["input"]).unwrap();
        assert_eq!(
            raw.len(),
            f4["expected"]["inputBytes"].as_u64().unwrap() as usize
        );
        let compiled = compile_inline_report_json(&raw, prefix).unwrap();
        assert_eq!(
            compiled.component_count,
            f4["expected"]["componentCount"].as_u64().unwrap() as usize
        );
        let block_bytes = serde_json::to_vec(&compiled.blocks[0]).unwrap().len();
        assert_eq!(
            block_bytes,
            f4["expected"]["compiledBlockBytes"].as_u64().unwrap() as usize
        );
        assert_eq!(
            compiled.compact_bytes,
            f4["expected"]["compiledBlocksBytes"].as_u64().unwrap() as usize
        );
    }

    #[test]
    fn matches_all_cases_in_fixture_05_hostile_input() {
        let fixture = fixture_json("05-hostile-input.json");
        let cases = fixture["cases"].as_array().expect("cases array");
        for case in cases {
            let case_id = case["caseId"].as_str().expect("caseId");
            let expected_ok = case["expectedOk"].as_bool().expect("expectedOk");
            let raw = serde_json::to_string(&case["input"]).unwrap();
            let result = compile_inline_report_json(&raw, "item-hostile");
            if expected_ok {
                let compiled = result.unwrap_or_else(|e| panic!("{case_id} should pass: {e}"));
                assert_eq!(compiled.section_count, 1, "{case_id}");
                assert_eq!(compiled.blocks[0].role(), Some(InlineReportRole::Table));
            } else {
                let expected_code = case["expectedErrorCode"]
                    .as_str()
                    .expect("expectedErrorCode");
                let err = result.expect_err(&format!("{case_id} should fail"));
                assert_eq!(err.code.as_str(), expected_code, "{case_id}: {err}");
            }
        }
    }

    #[test]
    fn matches_all_cases_in_fixture_06_invalid_numbers() {
        let fixture = fixture_json("06-invalid-numbers.json");
        let cases = fixture["cases"].as_array().expect("cases array");
        for case in cases {
            let case_id = case["caseId"].as_str().expect("caseId");
            let expected_code = case["expectedErrorCode"]
                .as_str()
                .expect("expectedErrorCode");
            let raw = serde_json::to_string(&case["input"]).unwrap();
            if let Some(expected_bytes) = case.get("rawInputBytes").and_then(Value::as_u64) {
                assert_eq!(raw.len(), expected_bytes as usize, "{case_id}");
                assert!(raw.len() > INLINE_REPORT_MAX_INPUT_BYTES);
            }
            let err = compile_inline_report_json(&raw, "item-invalid")
                .expect_err(&format!("{case_id} should fail"));
            assert_eq!(err.code.as_str(), expected_code, "{case_id}: {err}");
        }
    }

    #[test]
    fn handles_decimal_delta_rounding_and_error_precedence() {
        let raw = r#"{
            "version": 1,
            "title": "소수점 계산 검증",
            "source": "회귀 시험",
            "kpis": [
                { "label": "지연", "value": 1.2, "unit": "s", "baseline": 1.0 },
                { "label": "오차", "value": 199, "unit": "ms", "baseline": 200 },
                { "label": "고정", "value": 100, "unit": "ms", "baseline": 100 }
            ]
        }"#;
        let compiled = compile_inline_report_json(raw, "item-dec").unwrap();
        let rows = compiled.blocks[0].block["rows"].as_array().unwrap();
        assert_eq!(rows[0][3].as_str(), Some("+0.2 s"));
        assert_eq!(rows[0][4].as_str(), Some("+20.0%"));
        assert_eq!(rows[1][3].as_str(), Some("-1 ms"));
        assert_eq!(rows[1][4].as_str(), Some("-0.5%"));
        assert_eq!(rows[2][3].as_str(), Some("0 ms"));
        assert_eq!(rows[2][4].as_str(), Some("0.0%"));
        assert_eq!(
            compiled.blocks[0].a2ui["dataModel"]["report"]["items"][0]["delta"]
                .as_f64()
                .unwrap()
                .to_string(),
            "0.2"
        );

        let symmetric_half_up = r#"{
            "version": 1,
            "title": "대칭 반올림 검증",
            "source": "회귀 시험",
            "kpis": [
                { "label": "하락", "value": 1999, "unit": "ms", "baseline": 2000 },
                { "label": "상승", "value": 2001, "unit": "ms", "baseline": 2000 }
            ]
        }"#;
        let sym = compile_inline_report_json(symmetric_half_up, "item-sym").unwrap();
        let sym_rows = sym.blocks[0].block["rows"].as_array().unwrap();
        assert_eq!(sym_rows[0][4].as_str(), Some("-0.1%"));
        assert_eq!(sym_rows[1][4].as_str(), Some("+0.1%"));

        let kpi_no_baseline = r#"{
            "version": 1,
            "title": "기준값 없음",
            "source": "회귀 시험",
            "kpis": [{ "label": "응답", "value": 42, "unit": "ms" }]
        }"#;
        let nb = compile_inline_report_json(kpi_no_baseline, "item-nb").unwrap();
        assert_eq!(
            nb.blocks[0].block["columns"],
            serde_json::json!(["지표", "값"])
        );

        let dup_key = r#"{"version":1,"version":1,"title":"중복","source":"s","kpis":[{"label":"a","value":1,"unit":"u"}]}"#;
        assert_eq!(
            compile_inline_report_json(dup_key, "item-dup")
                .unwrap_err()
                .code,
            InlineReportErrorCode::InvalidReport
        );

        let oversized_with_dup = format!(
            r#"{{"version":1,"version":1,"title":"{}","source":"s","kpis":[{{"label":"a","value":1,"unit":"u"}}]}}"#,
            "가".repeat(6_000)
        );
        assert_eq!(
            compile_inline_report_json(&oversized_with_dup, "item-big")
                .unwrap_err()
                .code,
            InlineReportErrorCode::ReportTooLarge
        );

        let forged_and_unknown = r#"{"version":1,"title":"t","source":"s","unknownX":1,"surfaceTrust":"host_trusted","kpis":[{"label":"a","value":1,"unit":"u"}]}"#;
        assert_eq!(
            compile_inline_report_json(forged_and_unknown, "item-auth")
                .unwrap_err()
                .code,
            InlineReportErrorCode::AuthorityMimicry
        );

        let custom_secret = r#"{"version":1,"title":"t","source":"custom-secret-sentinel","kpis":[{"label":"a","value":1,"unit":"u"}]}"#;
        assert_eq!(
            compile_inline_report_json_with_secret_check(custom_secret, "item-sec", |s| {
                s.contains("custom-secret-sentinel")
            })
            .unwrap_err()
            .code,
            InlineReportErrorCode::SensitiveContent
        );

        let bad_as_of = r#"{"version":1,"title":"t","source":"s","asOf":"2026-02-29T10:00:00Z","kpis":[{"label":"a","value":1,"unit":"u"}]}"#;
        assert_eq!(
            compile_inline_report_json(bad_as_of, "item-date")
                .unwrap_err()
                .code,
            InlineReportErrorCode::InvalidReport
        );

        let float_version = serde_json::json!({
            "version": 1.0,
            "title": "t",
            "source": "s",
            "kpis": [{"label": "a", "value": 1, "unit": "u"}]
        });
        assert_eq!(
            compile_inline_report_value(&float_version, "item-ver")
                .unwrap_err()
                .code,
            InlineReportErrorCode::InvalidReport
        );

        assert_eq!(InlineReportErrorCode::ALL.len(), 12);
        assert!(is_inline_report_presentation("report.v1"));
        assert!(!is_inline_report_presentation("report.v2"));
        assert!(is_inline_report_family("report.v2"));
        assert!(!is_inline_report_family("decision"));
    }

    #[test]
    fn enforces_round2_security_edge_cases_and_reduces_false_positives() {
        let raw_over_64k = format!(
            r#"{{"version":1,"title":"{}","source":"s"}}"#,
            "a".repeat(70_000)
        );
        assert_eq!(
            compile_inline_report_json(&raw_over_64k, "item-64k")
                .unwrap_err()
                .code,
            InlineReportErrorCode::ReportTooLarge
        );

        let nested_dup = r#"{"version":1,"title":"t","source":"s","kpis":[{"label":"a","label":"b","value":1,"unit":"u"}]}"#;
        assert_eq!(
            compile_inline_report_json(nested_dup, "item-ndup")
                .unwrap_err()
                .code,
            InlineReportErrorCode::InvalidReport
        );

        let unknown_secret_key = r#"{"version":1,"title":"t","source":"s","password=hunter2000":1,"kpis":[{"label":"a","value":1,"unit":"u"}]}"#;
        let err = compile_inline_report_json(unknown_secret_key, "item-noecho").unwrap_err();
        assert_eq!(err.code, InlineReportErrorCode::InvalidReport);
        assert!(!err.message.contains("password"));
        assert!(!err.message.contains("hunter2000"));

        let official_blocked = [
            r#"{"version":1,"title":"공식 토큰 사용량","source":"s","kpis":[{"label":"a","value":1,"unit":"건"}]}"#,
            r#"{"version":1,"title":"공식 비용 계량","source":"s","kpis":[{"label":"a","value":1,"unit":"원"}]}"#,
            r#"{"version":1,"title":"Official Billing Summary","source":"s","kpis":[{"label":"a","value":1,"unit":"USD"}]}"#,
            r#"{"version":1,"title":"Report","source":"official token usage","kpis":[{"label":"a","value":1,"unit":"건"}]}"#,
        ];
        for raw in official_blocked {
            assert_eq!(
                compile_inline_report_json(raw, "item-off")
                    .unwrap_err()
                    .code,
                InlineReportErrorCode::AuthorityMimicry,
                "expected authority_mimicry for: {raw}"
            );
        }

        let benign_cost_and_tokens = r#"{
            "version": 1,
            "title": "토큰 사용량 및 비용 비교",
            "source": "회귀 시험",
            "table": {
                "columns": ["항목", "값"],
                "rows": [
                    ["네트워크", "connection load = 80%"],
                    ["지연 기준", "p95<SLO"],
                    ["인증 설명", "Bearer authentication 적용"],
                    ["토큰 요약", "Token: 3.5k"],
                    ["보안 요약", "Secret: 0건"]
                ]
            }
        }"#;
        let benign = compile_inline_report_json(benign_cost_and_tokens, "item-benign")
            .expect("benign technical report text must pass");
        assert_eq!(benign.section_count, 1);

        let secret_bypasses = [
            r#"{"version":1,"title":"t","source":"password=\nmy-secret-value","kpis":[{"label":"a","value":1,"unit":"u"}]}"#,
            r#"{"version":1,"title":"t","source":"Authorization: Bearer\nmy-token-12345678","kpis":[{"label":"a","value":1,"unit":"u"}]}"#,
            r#"{"version":1,"title":"t","source":"DB_PASSWORD=secret123","kpis":[{"label":"a","value":1,"unit":"u"}]}"#,
            r#"{"version":1,"title":"t","source":"GITHUB_TOKEN=abc12345","kpis":[{"label":"a","value":1,"unit":"u"}]}"#,
            r#"{"version":1,"title":"t","source":"AWS_SECRET_ACCESS_KEY=dummyvalue123","kpis":[{"label":"a","value":1,"unit":"u"}]}"#,
        ];
        for raw in secret_bypasses {
            assert_eq!(
                compile_inline_report_json(raw, "item-sec-nl")
                    .unwrap_err()
                    .code,
                InlineReportErrorCode::SensitiveContent,
                "expected sensitive_content for: {raw}"
            );
        }

        let data_image = r#"{"version":1,"title":"t","source":"data:image/png;base64,AAAA","kpis":[{"label":"a","value":1,"unit":"u"}]}"#;
        assert_eq!(
            compile_inline_report_json(data_image, "item-dimg")
                .unwrap_err()
                .code,
            InlineReportErrorCode::InvalidReport
        );

        let sec_before_shape = r#"{"version":1,"title":"t","source":"s","comparison":{"title":"c","unit":"ms","items":["Authorization: Bearer my-token-12345"]}}"#;
        assert_eq!(
            compile_inline_report_json(sec_before_shape, "item-prec")
                .unwrap_err()
                .code,
            InlineReportErrorCode::SensitiveContent
        );

        let tiny_baseline = r#"{
            "version": 1,
            "title": "극소 기준값",
            "source": "회귀 시험",
            "kpis": [
                { "label": "초대비", "value": 1000000000000, "unit": "건", "baseline": 1e-30 },
                { "label": "극소값", "value": 1e-300, "unit": "s" }
            ]
        }"#;
        let tiny = compile_inline_report_json(tiny_baseline, "item-tiny").unwrap();
        let rows = tiny.blocks[0].block["rows"].as_array().unwrap();
        assert_eq!(rows[0][4].as_str(), Some("—"));
        assert!(
            tiny.blocks[0].a2ui["dataModel"]["report"]["items"][0]
                .get("deltaPct")
                .is_none()
        );
        assert!(rows[1][1].as_str().unwrap().len() < 16);

        let padded_title = r#"{
            "version": 1,
            "title": "  앞뒤 공백 제목  ",
            "source": "회귀 시험",
            "kpis": [{ "label": "a", "value": 1, "unit": "건" }]
        }"#;
        let padded = compile_inline_report_json(padded_title, "item-trim").unwrap();
        assert_eq!(
            padded.blocks[0].block["title"],
            padded.blocks[0].a2ui["dataModel"]["title"]
        );
        assert_eq!(
            padded.blocks[0].block["title"].as_str(),
            Some("앞뒤 공백 제목")
        );
    }

    #[test]
    fn closes_round3_html_tag_bypasses_mimicry_and_secret_edge_cases() {
        let html_bypasses = [
            "<details open ontoggle=alert(1)>",
            "<video autoplay oncanplay=alert(1) src=//evil.example/a>",
            "<iframe allowfullscreen src=//evil.example/x>",
            "<img hidden src=//evil.example/x.png>",
            "<img ismap src=x>",
            "<iframe >",
            "<img /src=x>",
            "<![CDATA[x]]>",
            "<input disabled value=x>",
            "data : image/svg+xml,abc",
            "<img alt=\"<\" src=//evil.example/x.png>",
            "<iframe title=\"<\" src=//evil.example/x>",
            "<img src=//evil.example/x.png alt=<>",
            "<a href=//evil.example title=\"a<b\">x",
            "<details open ontoggle=alert(1) title=\"1<2\">",
            "<source \" src=//evil.example/x>",
            "<animate \" onbegin=alert(1)>",
            "da\tta:image/svg+xml;base64,AAAA",
            "data:ima\nge/svg+xml,abc",
            "data:image\t/svg+xml;base64,AAAA",
            "da\tta:text/html;base64,AAAA",
            "x\ndata:image/svg+xml;base64,AAAA",
            "note\ndata:image/svg+xml;base64,AAAA",
            "see\tdata:text/html;base64,AAAA",
            "note\ndata: text/html;base64,PHNjcmlwdD4=",
            "see\r\ndata:image/png;base64,AAAA",
            "x\nda\tta:image/png,A",
        ];
        for payload in html_bypasses {
            let raw = serde_json::json!({
                "version": 1,
                "title": "t",
                "source": payload,
                "kpis": [{"label": "a", "value": 1, "unit": "건"}]
            });
            assert_eq!(
                compile_inline_report_value(&raw, "item-html")
                    .unwrap_err()
                    .code,
                InlineReportErrorCode::InvalidReport,
                "expected invalid_report for: {payload}"
            );
        }

        let allowed_prose = [
            ("p95<SLO", "s"),
            ("p95<SLO and x>1", "s"),
            ("비공식 비용 추정", "unofficial cost estimate"),
            ("Bearer authentication.", "s"),
            ("Bearer token-based 인증", "s"),
            ("metadata: image/png 지원", "s"),
            ("Token: 3.5k", "Secret: 0건"),
            ("Token: 12,345", "Token: 3,500건"),
        ];
        for (title, source) in allowed_prose {
            let raw = serde_json::json!({
                "version": 1,
                "title": title,
                "source": source,
                "kpis": [{"label": "a", "value": 1, "unit": "건"}]
            });
            compile_inline_report_value(&raw, "item-ok")
                .unwrap_or_else(|e| panic!("expected ok for ({title}, {source}): {e}"));
        }

        let mimicry_blocked = [
            serde_json::json!({
                "version": 1,
                "title": "Official Token Count",
                "source": "s",
                "kpis": [{"label": "a", "value": 1, "unit": "건"}]
            }),
            serde_json::json!({
                "version": 1,
                "title": "공식 AI 비용",
                "source": "s",
                "kpis": [{"label": "a", "value": 1, "unit": "원"}]
            }),
            serde_json::json!({
                "version": 1,
                "title": "t",
                "source": "s",
                "costMetric": 1,
                "kpis": [{"label": "a", "value": 1, "unit": "건"}]
            }),
            serde_json::json!({
                "version": 1,
                "title": "t",
                "source": "s",
                "gateResult": "pass",
                "kpis": [{"label": "a", "value": 1, "unit": "건"}]
            }),
        ];
        for raw in mimicry_blocked {
            assert_eq!(
                compile_inline_report_value(&raw, "item-mim")
                    .unwrap_err()
                    .code,
                InlineReportErrorCode::AuthorityMimicry,
                "expected authority_mimicry for: {raw}"
            );
        }

        let secrets_blocked = [
            "GITHUB_TOKEN: 12345678",
            "Secret: 482913",
            "Secret: 1,hunter2000",
            "Bearer abcdefghijklmnop",
            "\"Authorization\": \"Bearer abcdefghijkl\"",
        ];
        for payload in secrets_blocked {
            let raw = serde_json::json!({
                "version": 1,
                "title": "t",
                "source": payload,
                "kpis": [{"label": "a", "value": 1, "unit": "건"}]
            });
            assert_eq!(
                compile_inline_report_value(&raw, "item-sec3")
                    .unwrap_err()
                    .code,
                InlineReportErrorCode::SensitiveContent,
                "expected sensitive_content for: {payload}"
            );
        }
    }

    #[test]
    fn compact_json_bytes_handles_unicode_escapes_and_expansions() {
        let escaped_korean = format!(
            r#"{{"version":1,"title":"{}","source":"s","table":{{"columns":["c"],"rows":[["{}"]]}}}}"#,
            r"\uAC00".repeat(20),
            r"\uAC00".repeat(60)
        );
        assert!(super::inline_report_compact_json_bytes(&escaped_korean) < escaped_korean.len());

        let scientific_expansion = format!(
            r#"{{"a":[{}]}}"#,
            std::iter::repeat_n("1e12", 1_200)
                .collect::<Vec<_>>()
                .join(",")
        );
        assert!(scientific_expansion.len() < super::INLINE_REPORT_MAX_INPUT_BYTES);
        assert!(
            super::inline_report_compact_json_bytes(&scientific_expansion)
                > super::INLINE_REPORT_MAX_INPUT_BYTES
        );
        assert_eq!(
            compile_inline_report_json(&scientific_expansion, "item-sci")
                .unwrap_err()
                .code,
            InlineReportErrorCode::ReportTooLarge
        );
    }
}
