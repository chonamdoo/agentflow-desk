use std::fmt;
use std::ops::Deref;

use af_desk_db::write::sha256_lower_hex;
use chrono::{NaiveDate, SecondsFormat, Utc};
use serde::de::{self, Deserializer};
use serde::ser::Serializer;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use url::{Url, form_urlencoded};

pub(crate) const QA_EVIDENCE_SCHEMA_VERSION: &str = "mobile-qa-evidence/1";
pub(crate) const MAX_QA_ARTIFACTS_PER_RECORD: usize = 32;
pub(crate) const MAX_QA_TRANSITIONS_PER_RECORD: usize = 64;
const MAX_QA_VERDICT_REASONS: usize = 32;
const MAX_PLAY_VERSION_CODES: usize = 32;
const MAX_QA_ARTIFACT_SIZE_BYTES: u64 = 250 * 1024 * 1024;
const MAX_SCREEN_DIMENSION_PX: u64 = 16_384;
const MAX_MORU_FRAME_STRIP_FRAMES: u64 = 16;
const MAX_MORU_FRAME_STRIP_DURATION_SEC: f64 = 10.0;
const MAX_MORU_FRAME_STRIP_FPS: f64 = 4.0;
const JS_MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;
const LEGACY_EVIDENCE_ID_PREFIX: &str = "qa-legacy-";
const INVALID_PATH_ERROR_PREFIX: &str = "invalid_path: ";
const ARTIFACT_UNVERIFIED_ERROR_PREFIX: &str = "artifact_unverified: ";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SubmitParseError {
    pub(crate) code: &'static str,
    pub(crate) message: String,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct QaEvidenceListQueryParams {
    pub(crate) project_id: Option<String>,
    pub(crate) run_id: Option<String>,
    pub(crate) layer: Option<QaEvidenceLayer>,
    pub(crate) current_build_sha: Option<String>,
    pub(crate) current_declaration_version: Option<String>,
}

fn deserialize_non_null_opt<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RequiredNullable<T>(Option<T>);

impl<T> RequiredNullable<T> {
    pub(crate) fn as_ref(&self) -> Option<&T> {
        self.0.as_ref()
    }

    pub(crate) fn is_none(&self) -> bool {
        self.0.is_none()
    }
}

impl<T: Serialize> Serialize for RequiredNullable<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl<'de, T: de::DeserializeOwned> Deserialize<'de> for RequiredNullable<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        if value.is_null() {
            Ok(Self(None))
        } else {
            T::deserialize(value)
                .map(|v| Self(Some(v)))
                .map_err(de::Error::custom)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SchemaVersion;

impl Serialize for SchemaVersion {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(QA_EVIDENCE_SCHEMA_VERSION)
    }
}

impl<'de> Deserialize<'de> for SchemaVersion {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        if s == QA_EVIDENCE_SCHEMA_VERSION {
            Ok(Self)
        } else {
            Err(de::Error::custom(format!(
                "schema must equal {QA_EVIDENCE_SCHEMA_VERSION}"
            )))
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TrueLiteral;

impl Serialize for TrueLiteral {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_bool(true)
    }
}

impl<'de> Deserialize<'de> for TrueLiteral {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        if bool::deserialize(deserializer)? {
            Ok(Self)
        } else {
            Err(de::Error::custom("expected literal true"))
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FalseLiteral;

impl Serialize for FalseLiteral {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_bool(false)
    }
}

impl<'de> Deserialize<'de> for FalseLiteral {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        if !bool::deserialize(deserializer)? {
            Ok(Self)
        } else {
            Err(de::Error::custom("expected literal false"))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SafeText<const MAX: usize>(String);

impl<const MAX: usize> SafeText<MAX> {
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }

    fn parse(raw: &str) -> Result<Self, String> {
        if is_exact_safe_trimmed_text(raw, MAX) {
            Ok(Self(raw.to_string()))
        } else {
            Err(format!(
                "expected trimmed non-empty text (max {MAX} UTF-16 units) without control or bidi characters"
            ))
        }
    }
}

impl<const MAX: usize> Deref for SafeText<MAX> {
    type Target = str;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<const MAX: usize> Serialize for SafeText<MAX> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de, const MAX: usize> Deserialize<'de> for SafeText<MAX> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Self::parse(&s).map_err(de::Error::custom)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SegmentId(String);

impl SegmentId {
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }

    fn parse(raw: &str) -> Result<Self, String> {
        if is_safe_segment_id(raw) {
            Ok(Self(raw.to_string()))
        } else {
            Err("invalid segment identifier".to_string())
        }
    }
}

impl Serialize for SegmentId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for SegmentId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Self::parse(&s).map_err(de::Error::custom)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EvidenceId(String);

impl EvidenceId {
    #[cfg(test)]
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }

    fn parse_canonical(raw: &str) -> Result<Self, String> {
        if is_canonical_evidence_id(raw) {
            Ok(Self(raw.to_string()))
        } else {
            Err("invalid canonical evidenceId".to_string())
        }
    }

    fn from_legacy_alias(raw_id: &str) -> Self {
        Self(legacy_evidence_alias(raw_id))
    }
}

impl Serialize for EvidenceId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for EvidenceId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Self::parse_canonical(&s).map_err(de::Error::custom)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PackageName(String);

impl Serialize for PackageName {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for PackageName {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        if is_valid_package_name(&s) {
            Ok(Self(s))
        } else {
            Err(de::Error::custom("invalid packageName"))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GitSha40(String);

impl GitSha40 {
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

impl Serialize for GitSha40 {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for GitSha40 {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        if is_lower_hex_len(&s, 40) {
            Ok(Self(s))
        } else {
            Err(de::Error::custom("expected 40-char lowercase hex git SHA"))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Sha256Hex(String);

impl Sha256Hex {
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }

    fn from_hex(raw: &str) -> Result<Self, String> {
        if is_lower_hex_len(raw, 64) {
            Ok(Self(raw.to_string()))
        } else {
            Err("expected 64-char lowercase hex sha256 digest".to_string())
        }
    }
}

impl Serialize for Sha256Hex {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for Sha256Hex {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Self::from_hex(&s).map_err(de::Error::custom)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Viewport(String);

impl Serialize for Viewport {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for Viewport {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        if is_valid_viewport(&s) {
            Ok(Self(s))
        } else {
            Err(de::Error::custom("invalid viewport format"))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct IsoUtcTimestamp(String);

impl IsoUtcTimestamp {
    fn now_millis() -> Self {
        Self(now_iso_utc_millis())
    }

    fn parse(raw: &str) -> Result<Self, String> {
        if is_valid_iso_utc_timestamp(raw) {
            Ok(Self(raw.to_string()))
        } else {
            Err("expected ISO-8601 UTC timestamp ending in Z".to_string())
        }
    }
}

impl Serialize for IsoUtcTimestamp {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for IsoUtcTimestamp {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Self::parse(&s).map_err(de::Error::custom)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HttpUrl(String);

impl Serialize for HttpUrl {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for HttpUrl {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        if is_valid_http_url(&s) {
            Ok(Self(s))
        } else {
            Err(de::Error::custom(
                "expected valid http or https URL (max 512 UTF-16 units)",
            ))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SafeRelativeEvidencePath(String);

impl SafeRelativeEvidencePath {
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

impl Serialize for SafeRelativeEvidencePath {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for SafeRelativeEvidencePath {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        if is_safe_relative_evidence_path(&s) {
            Ok(Self(s))
        } else {
            Err(de::Error::custom(format!(
                "{INVALID_PATH_ERROR_PREFIX}invalid or unsafe relative QA evidence path"
            )))
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct JsSafeNonNegInt(u64);

impl JsSafeNonNegInt {
    pub(crate) fn get(self) -> u64 {
        self.0
    }
}

impl Serialize for JsSafeNonNegInt {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u64(self.0)
    }
}

impl<'de> Deserialize<'de> for JsSafeNonNegInt {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let v = u64::deserialize(deserializer)?;
        if v <= JS_MAX_SAFE_INTEGER {
            Ok(Self(v))
        } else {
            Err(de::Error::custom("integer exceeds JS MAX_SAFE_INTEGER"))
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct JsSafePositiveInt(u64);

impl Serialize for JsSafePositiveInt {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u64(self.0)
    }
}

impl<'de> Deserialize<'de> for JsSafePositiveInt {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let v = u64::deserialize(deserializer)?;
        if (1..=JS_MAX_SAFE_INTEGER).contains(&v) {
            Ok(Self(v))
        } else {
            Err(de::Error::custom(
                "expected positive integer within JS MAX_SAFE_INTEGER",
            ))
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ScreenDimension(u64);

impl Serialize for ScreenDimension {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u64(self.0)
    }
}

impl<'de> Deserialize<'de> for ScreenDimension {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let v = u64::deserialize(deserializer)?;
        if (1..=MAX_SCREEN_DIMENSION_PX).contains(&v) {
            Ok(Self(v))
        } else {
            Err(de::Error::custom("screen dimension out of range"))
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ArtifactSizeBytes(u64);

impl ArtifactSizeBytes {
    pub(crate) fn get(self) -> u64 {
        self.0
    }
}

impl Serialize for ArtifactSizeBytes {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u64(self.0)
    }
}

impl<'de> Deserialize<'de> for ArtifactSizeBytes {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let v = u64::deserialize(deserializer)?;
        if v <= MAX_QA_ARTIFACT_SIZE_BYTES {
            Ok(Self(v))
        } else {
            Err(de::Error::custom("artifact sizeBytes exceeds maximum"))
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MoruFrameCount(u64);

impl Serialize for MoruFrameCount {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u64(self.0)
    }
}

impl<'de> Deserialize<'de> for MoruFrameCount {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let v = u64::deserialize(deserializer)?;
        if (1..=MAX_MORU_FRAME_STRIP_FRAMES).contains(&v) {
            Ok(Self(v))
        } else {
            Err(de::Error::custom("frameCount out of range"))
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct MoruDurationSec(f64);

impl Serialize for MoruDurationSec {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_f64(self.0)
    }
}

impl<'de> Deserialize<'de> for MoruDurationSec {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let v = f64::deserialize(deserializer)?;
        if v.is_finite() && (1.0..=MAX_MORU_FRAME_STRIP_DURATION_SEC).contains(&v) {
            Ok(Self(v))
        } else {
            Err(de::Error::custom("durationSec out of range"))
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct MoruFps(f64);

impl Serialize for MoruFps {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_f64(self.0)
    }
}

impl<'de> Deserialize<'de> for MoruFps {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let v = f64::deserialize(deserializer)?;
        if v.is_finite() && (1.0..=MAX_MORU_FRAME_STRIP_FPS).contains(&v) {
            Ok(Self(v))
        } else {
            Err(de::Error::custom("fps out of range"))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BoundedVec<T, const MAX: usize>(Vec<T>);

impl<T, const MAX: usize> BoundedVec<T, MAX> {
    pub(crate) fn empty() -> Self {
        Self(Vec::new())
    }

    pub(crate) fn as_slice(&self) -> &[T] {
        &self.0
    }
}

impl<T, const MAX: usize> Deref for BoundedVec<T, MAX> {
    type Target = [T];

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<T: Serialize, const MAX: usize> Serialize for BoundedVec<T, MAX> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl<'de, T: Deserialize<'de>, const MAX: usize> Deserialize<'de> for BoundedVec<T, MAX> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let vec = Vec::<T>::deserialize(deserializer)?;
        if vec.len() <= MAX {
            Ok(Self(vec))
        } else {
            Err(de::Error::custom(format!(
                "array length {} exceeds maximum {MAX}",
                vec.len()
            )))
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum QaEvidenceLayer {
    ReleaseBuild,
    AndroidQaObservation,
    StaticPreflight,
    ManualVerification,
    StoreDecision,
}

impl QaEvidenceLayer {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::ReleaseBuild => "release_build",
            Self::AndroidQaObservation => "android_qa_observation",
            Self::StaticPreflight => "static_preflight",
            Self::ManualVerification => "manual_verification",
            Self::StoreDecision => "store_decision",
        }
    }

    fn from_str(raw: &str) -> Option<Self> {
        match raw {
            "release_build" => Some(Self::ReleaseBuild),
            "android_qa_observation" => Some(Self::AndroidQaObservation),
            "static_preflight" => Some(Self::StaticPreflight),
            "manual_verification" => Some(Self::ManualVerification),
            "store_decision" => Some(Self::StoreDecision),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum QaHostCli {
    Codex,
    Claude,
    ManualExternal,
    AgyStandaloneManual,
}

impl QaHostCli {
    fn from_str(raw: &str) -> Option<Self> {
        match raw {
            "codex" => Some(Self::Codex),
            "claude" => Some(Self::Claude),
            "manual_external" => Some(Self::ManualExternal),
            "agy_standalone_manual" => Some(Self::AgyStandaloneManual),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum QaPlatformKind {
    Android,
    Ios,
    Web,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum QaBuildVariant {
    Debug,
    Release,
    InternalTest,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum QaDeviceResetStatus {
    NotApplicable,
    PendingHumanReset,
    ResetConfirmed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum QaArtifactKind {
    MoruScreenshotJpeg,
    MoruRecordFramesPngStrip,
    MoruUiHierarchyJson,
    MoruPerfGfxinfoJson,
    MoruBaselineCompareJson,
    StaticGuardSummaryJson,
    PlaySentryTriageJson,
    ManualChecklistNote,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum QaArtifactMimeType {
    #[serde(rename = "image/png")]
    ImagePng,
    #[serde(rename = "image/jpeg")]
    ImageJpeg,
    #[serde(rename = "image/webp")]
    ImageWebp,
    #[serde(rename = "application/json")]
    ApplicationJson,
    #[serde(rename = "text/plain")]
    TextPlain,
}

impl QaArtifactMimeType {
    fn as_str(self) -> &'static str {
        match self {
            Self::ImagePng => "image/png",
            Self::ImageJpeg => "image/jpeg",
            Self::ImageWebp => "image/webp",
            Self::ApplicationJson => "application/json",
            Self::TextPlain => "text/plain",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum QaTriageAccessStatus {
    Matched,
    AmbiguousMultipleBuilds,
    Unmatched,
    Unauthorized,
    Unavailable,
}

impl QaTriageAccessStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Matched => "matched",
            Self::AmbiguousMultipleBuilds => "ambiguous_multiple_builds",
            Self::Unmatched => "unmatched",
            Self::Unauthorized => "unauthorized",
            Self::Unavailable => "unavailable",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum QaInvocationMode {
    StandaloneGuard,
    Hook,
    ReleaseAudit,
    FleetSweep,
    Other,
}

impl QaInvocationMode {
    fn as_str(self) -> &'static str {
        match self {
            Self::StandaloneGuard => "standalone_guard",
            Self::Hook => "hook",
            Self::ReleaseAudit => "release_audit",
            Self::FleetSweep => "fleet_sweep",
            Self::Other => "other",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum QaExpectedPlatform {
    Android,
    Ios,
    Both,
}

impl QaExpectedPlatform {
    fn as_str(self) -> &'static str {
        match self {
            Self::Android => "android",
            Self::Ios => "ios",
            Self::Both => "both",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum QaActualPlatform {
    Android,
    Ios,
    Both,
    WebOnly,
    Unknown,
}

impl QaActualPlatform {
    fn as_str(self) -> &'static str {
        match self {
            Self::Android => "android",
            Self::Ios => "ios",
            Self::Both => "both",
            Self::WebOnly => "web_only",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum QaManualCheckKind {
    InAppAccountDeletion,
    PlayExternalWebDeletion,
    DataCollectionDisclosureMatch,
    ReviewerFeatureAccess,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum QaStoreKind {
    GooglePlay,
    AppleAppStore,
}

impl QaStoreKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::GooglePlay => "google_play",
            Self::AppleAppStore => "apple_app_store",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum QaStoreDecisionKind {
    Approved,
    Rejected,
    InReview,
    Pending,
    Unknown,
}

impl QaStoreDecisionKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Approved => "approved",
            Self::Rejected => "rejected",
            Self::InReview => "in_review",
            Self::Pending => "pending",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum QaStoreAttribution {
    OfficialNoticeVerified,
    UserReportedUnverified,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum QaVerdictStatus {
    ObservedValid,
    TransitionUnconfirmed,
    NotComparable,
    BuildUnverified,
    BlockedOrIncomplete,
    HumanPlayRequired,
    SupersededPreviousBuild,
    DevicePolicyRejected,
    UnverifiedSource,
    UserReportedUnverified,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct QaBuildIdentity {
    pub(crate) platform: QaPlatformKind,
    pub(crate) package_name: PackageName,
    pub(crate) source_commit_sha: RequiredNullable<GitSha40>,
    pub(crate) artifact_sha256: RequiredNullable<Sha256Hex>,
    pub(crate) version_code: RequiredNullable<JsSafePositiveInt>,
    pub(crate) version_name: RequiredNullable<SafeText<64>>,
    pub(crate) build_variant: QaBuildVariant,
    pub(crate) producer: RequiredNullable<SafeText<128>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct QaDeviceContext {
    pub(crate) device_alias: SafeText<96>,
    pub(crate) device_serial_hash: RequiredNullable<Sha256Hex>,
    pub(crate) dedicated_test_device: bool,
    pub(crate) dedicated_test_account: bool,
    pub(crate) notifications_disabled: bool,
    pub(crate) pre_capture_consent_recorded: bool,
    pub(crate) screen_width_px: RequiredNullable<ScreenDimension>,
    pub(crate) screen_height_px: RequiredNullable<ScreenDimension>,
    pub(crate) reset_after_run_status: QaDeviceResetStatus,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct QaArtifactRef {
    pub(crate) artifact_id: SegmentId,
    pub(crate) kind: QaArtifactKind,
    pub(crate) relative_path: SafeRelativeEvidencePath,
    pub(crate) mime_type: QaArtifactMimeType,
    pub(crate) sha256: Sha256Hex,
    pub(crate) size_bytes: ArtifactSizeBytes,
    pub(crate) captured_at: IsoUtcTimestamp,
    pub(crate) human_export_approved: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) frame_count: Option<MoruFrameCount>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) duration_sec: Option<MoruDurationSec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) fps: Option<MoruFps>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawQaArtifactRef {
    artifact_id: SegmentId,
    kind: QaArtifactKind,
    relative_path: SafeRelativeEvidencePath,
    mime_type: QaArtifactMimeType,
    #[serde(default)]
    sha256: Option<Value>,
    size_bytes: ArtifactSizeBytes,
    captured_at: IsoUtcTimestamp,
    human_export_approved: bool,
    #[serde(default, deserialize_with = "deserialize_non_null_opt")]
    frame_count: Option<MoruFrameCount>,
    #[serde(default, deserialize_with = "deserialize_non_null_opt")]
    duration_sec: Option<MoruDurationSec>,
    #[serde(default, deserialize_with = "deserialize_non_null_opt")]
    fps: Option<MoruFps>,
}

impl<'de> Deserialize<'de> for QaArtifactRef {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = RawQaArtifactRef::deserialize(deserializer)?;
        let sha256 = match raw.sha256 {
            Some(Value::String(s)) => Sha256Hex::from_hex(&s).map_err(|msg| {
                de::Error::custom(format!("{ARTIFACT_UNVERIFIED_ERROR_PREFIX}{msg}"))
            })?,
            Some(_) => {
                return Err(de::Error::custom(format!(
                    "{ARTIFACT_UNVERIFIED_ERROR_PREFIX}artifact sha256 must be a string"
                )));
            }
            None => {
                return Err(de::Error::custom(format!(
                    "{ARTIFACT_UNVERIFIED_ERROR_PREFIX}artifact sha256 is required"
                )));
            }
        };
        if !artifact_mime_allowed_for_kind(raw.kind, raw.mime_type) {
            return Err(de::Error::custom(format!(
                "MIME type {} is not allowed for artifact kind {:?}",
                raw.mime_type.as_str(),
                raw.kind
            )));
        }
        if !artifact_extension_matches_mime(raw.relative_path.as_str(), raw.mime_type) {
            return Err(de::Error::custom(format!(
                "{INVALID_PATH_ERROR_PREFIX}file extension does not match MIME type {}",
                raw.mime_type.as_str()
            )));
        }
        Ok(Self {
            artifact_id: raw.artifact_id,
            kind: raw.kind,
            relative_path: raw.relative_path,
            mime_type: raw.mime_type,
            sha256,
            size_bytes: raw.size_bytes,
            captured_at: raw.captured_at,
            human_export_approved: raw.human_export_approved,
            frame_count: raw.frame_count,
            duration_sec: raw.duration_sec,
            fps: raw.fps,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct QaActionTransition {
    pub(crate) step_id: SegmentId,
    pub(crate) action_sent: bool,
    pub(crate) condition_preexisting_true: bool,
    pub(crate) verification_matched: bool,
    pub(crate) observed_behavior_confirmed: bool,
    pub(crate) ui_nodes_available: bool,
    pub(crate) baseline_present: bool,
    pub(crate) baseline_serial_hash: RequiredNullable<Sha256Hex>,
    pub(crate) candidate_serial_hash: RequiredNullable<Sha256Hex>,
    pub(crate) baseline_viewport: RequiredNullable<Viewport>,
    pub(crate) candidate_viewport: RequiredNullable<Viewport>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_non_null_opt"
    )]
    pub(crate) note: Option<SafeText<280>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct QaTriageCorrelation {
    pub(crate) play_track: RequiredNullable<SafeText<64>>,
    pub(crate) play_release_status: RequiredNullable<SafeText<64>>,
    pub(crate) play_version_codes: BoundedVec<JsSafePositiveInt, MAX_PLAY_VERSION_CODES>,
    pub(crate) sentry_release: RequiredNullable<SafeText<160>>,
    pub(crate) sentry_overridden_name: bool,
    pub(crate) access_status: QaTriageAccessStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct QaStaticPreflightSummary {
    pub(crate) tool_name: SafeText<96>,
    pub(crate) tool_version: SafeText<64>,
    pub(crate) invocation_mode: QaInvocationMode,
    pub(crate) app_dir_id: SafeText<128>,
    pub(crate) expected_platform: QaExpectedPlatform,
    pub(crate) actual_platform: QaActualPlatform,
    pub(crate) exit_code: u8,
    pub(crate) blocking_count: JsSafeNonNegInt,
    pub(crate) high_severity_remaining: JsSafeNonNegInt,
    pub(crate) unchecked_count: JsSafeNonNegInt,
    pub(crate) exception_count: JsSafeNonNegInt,
    pub(crate) coverage_complete: bool,
    pub(crate) executed_at: IsoUtcTimestamp,
    pub(crate) exclude_from_model_memory_and_rag: TrueLiteral,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct QaManualVerificationItem {
    pub(crate) check_kind: QaManualCheckKind,
    pub(crate) checked_at: IsoUtcTimestamp,
    pub(crate) target_build_sha: RequiredNullable<GitSha40>,
    pub(crate) target_build_artifact_sha256: RequiredNullable<Sha256Hex>,
    pub(crate) declaration_version: RequiredNullable<SafeText<64>>,
    pub(crate) device_alias: RequiredNullable<SafeText<96>>,
    pub(crate) web_url: RequiredNullable<HttpUrl>,
    pub(crate) verified_by_human: bool,
    pub(crate) summary: SafeText<400>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct QaStoreDecisionRecord {
    pub(crate) store: QaStoreKind,
    pub(crate) track: SafeText<64>,
    pub(crate) decision: QaStoreDecisionKind,
    pub(crate) official_notice_ref: RequiredNullable<SafeText<160>>,
    pub(crate) notice_date: RequiredNullable<IsoUtcTimestamp>,
    pub(crate) attribution: QaStoreAttribution,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct QaComputedVerdict {
    pub(crate) status: QaVerdictStatus,
    pub(crate) reasons: BoundedVec<SafeText<200>, MAX_QA_VERDICT_REASONS>,
    pub(crate) blocking_and_incomplete_coexist: bool,
    pub(crate) is_store_approval: FalseLiteral,
    pub(crate) is_af_run_done: FalseLiteral,
    pub(crate) is_m6_observe_gate: FalseLiteral,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct QaEvidenceSubmitRequest {
    pub(crate) project_id: SegmentId,
    #[serde(default)]
    pub(crate) run_id: Option<SegmentId>,
    pub(crate) layer: QaEvidenceLayer,
    pub(crate) host_cli: QaHostCli,
    #[serde(default, deserialize_with = "deserialize_non_null_opt")]
    pub(crate) external_manual_handoff: Option<bool>,
    pub(crate) build: QaBuildIdentity,
    #[serde(default)]
    pub(crate) device: Option<QaDeviceContext>,
    #[serde(default, deserialize_with = "deserialize_non_null_opt")]
    pub(crate) raw_device_serial: Option<SafeText<128>>,
    #[serde(default)]
    pub(crate) triage: Option<QaTriageCorrelation>,
    #[serde(default, deserialize_with = "deserialize_non_null_opt")]
    pub(crate) transitions: Option<BoundedVec<QaActionTransition, MAX_QA_TRANSITIONS_PER_RECORD>>,
    #[serde(default)]
    pub(crate) static_preflight: Option<QaStaticPreflightSummary>,
    #[serde(default)]
    pub(crate) manual_verification: Option<QaManualVerificationItem>,
    #[serde(default)]
    pub(crate) store_decision: Option<QaStoreDecisionRecord>,
    #[serde(default, deserialize_with = "deserialize_non_null_opt")]
    pub(crate) artifacts: Option<BoundedVec<QaArtifactRef, MAX_QA_ARTIFACTS_PER_RECORD>>,
    #[serde(default)]
    pub(crate) unverified_scope_note: Option<SafeText<400>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct QaEvidenceRecord {
    pub(crate) schema: SchemaVersion,
    pub(crate) evidence_id: EvidenceId,
    pub(crate) project_id: SegmentId,
    pub(crate) run_id: RequiredNullable<SegmentId>,
    pub(crate) layer: QaEvidenceLayer,
    pub(crate) host_cli: QaHostCli,
    pub(crate) external_manual_handoff: bool,
    pub(crate) submitted_by: SafeText<96>,
    pub(crate) submitted_at: IsoUtcTimestamp,
    pub(crate) build: QaBuildIdentity,
    pub(crate) device: RequiredNullable<QaDeviceContext>,
    pub(crate) triage: RequiredNullable<QaTriageCorrelation>,
    pub(crate) transitions: BoundedVec<QaActionTransition, MAX_QA_TRANSITIONS_PER_RECORD>,
    pub(crate) static_preflight: RequiredNullable<QaStaticPreflightSummary>,
    pub(crate) manual_verification: RequiredNullable<QaManualVerificationItem>,
    pub(crate) store_decision: RequiredNullable<QaStoreDecisionRecord>,
    pub(crate) artifacts: BoundedVec<QaArtifactRef, MAX_QA_ARTIFACTS_PER_RECORD>,
    pub(crate) unverified_scope_note: RequiredNullable<SafeText<400>>,
    pub(crate) verdict: QaComputedVerdict,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct QaCountsByLayer {
    pub(crate) release_build: u64,
    pub(crate) android_qa_observation: u64,
    pub(crate) static_preflight: u64,
    pub(crate) manual_verification: u64,
    pub(crate) store_decision: u64,
}

impl QaCountsByLayer {
    fn zero() -> Self {
        Self {
            release_build: 0,
            android_qa_observation: 0,
            static_preflight: 0,
            manual_verification: 0,
            store_decision: 0,
        }
    }

    fn increment(&mut self, layer: QaEvidenceLayer) {
        match layer {
            QaEvidenceLayer::ReleaseBuild => self.release_build += 1,
            QaEvidenceLayer::AndroidQaObservation => self.android_qa_observation += 1,
            QaEvidenceLayer::StaticPreflight => self.static_preflight += 1,
            QaEvidenceLayer::ManualVerification => self.manual_verification += 1,
            QaEvidenceLayer::StoreDecision => self.store_decision += 1,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct QaEvidenceListResponse {
    pub(crate) schema: SchemaVersion,
    pub(crate) generated_at: IsoUtcTimestamp,
    pub(crate) records: Vec<QaEvidenceRecord>,
    pub(crate) counts_by_layer: QaCountsByLayer,
}

pub(crate) struct ReleaseBuildPayload<'a> {
    pub(crate) build: &'a QaBuildIdentity,
}

pub(crate) struct AndroidQaObservationPayload<'a> {
    pub(crate) build: &'a QaBuildIdentity,
    pub(crate) device: Option<&'a QaDeviceContext>,
    pub(crate) triage: Option<&'a QaTriageCorrelation>,
    pub(crate) transitions: &'a [QaActionTransition],
}

pub(crate) struct StaticPreflightPayload<'a> {
    pub(crate) build: &'a QaBuildIdentity,
    pub(crate) static_preflight: Option<&'a QaStaticPreflightSummary>,
}

pub(crate) struct ManualVerificationPayload<'a> {
    pub(crate) manual_verification: Option<&'a QaManualVerificationItem>,
}

pub(crate) struct StoreDecisionPayload<'a> {
    pub(crate) store_decision: Option<&'a QaStoreDecisionRecord>,
}

pub(crate) enum ParsedQaEvidenceLayer<'a> {
    ReleaseBuild(ReleaseBuildPayload<'a>),
    AndroidQaObservation(AndroidQaObservationPayload<'a>),
    StaticPreflight(StaticPreflightPayload<'a>),
    ManualVerification(ManualVerificationPayload<'a>),
    StoreDecision(StoreDecisionPayload<'a>),
}

impl<'a> ParsedQaEvidenceLayer<'a> {
    fn from_record(record: &'a QaEvidenceRecord) -> Self {
        match record.layer {
            QaEvidenceLayer::ReleaseBuild => Self::ReleaseBuild(ReleaseBuildPayload {
                build: &record.build,
            }),
            QaEvidenceLayer::AndroidQaObservation => {
                Self::AndroidQaObservation(AndroidQaObservationPayload {
                    build: &record.build,
                    device: record.device.as_ref(),
                    triage: record.triage.as_ref(),
                    transitions: record.transitions.as_slice(),
                })
            }
            QaEvidenceLayer::StaticPreflight => Self::StaticPreflight(StaticPreflightPayload {
                build: &record.build,
                static_preflight: record.static_preflight.as_ref(),
            }),
            QaEvidenceLayer::ManualVerification => {
                Self::ManualVerification(ManualVerificationPayload {
                    manual_verification: record.manual_verification.as_ref(),
                })
            }
            QaEvidenceLayer::StoreDecision => Self::StoreDecision(StoreDecisionPayload {
                store_decision: record.store_decision.as_ref(),
            }),
        }
    }

    fn from_parts(
        layer: QaEvidenceLayer,
        build: &'a QaBuildIdentity,
        device: Option<&'a QaDeviceContext>,
        triage: Option<&'a QaTriageCorrelation>,
        transitions: &'a [QaActionTransition],
        static_preflight: Option<&'a QaStaticPreflightSummary>,
        manual_verification: Option<&'a QaManualVerificationItem>,
        store_decision: Option<&'a QaStoreDecisionRecord>,
    ) -> Self {
        match layer {
            QaEvidenceLayer::ReleaseBuild => Self::ReleaseBuild(ReleaseBuildPayload { build }),
            QaEvidenceLayer::AndroidQaObservation => {
                Self::AndroidQaObservation(AndroidQaObservationPayload {
                    build,
                    device,
                    triage,
                    transitions,
                })
            }
            QaEvidenceLayer::StaticPreflight => Self::StaticPreflight(StaticPreflightPayload {
                build,
                static_preflight,
            }),
            QaEvidenceLayer::ManualVerification => {
                Self::ManualVerification(ManualVerificationPayload {
                    manual_verification,
                })
            }
            QaEvidenceLayer::StoreDecision => {
                Self::StoreDecision(StoreDecisionPayload { store_decision })
            }
        }
    }
}

fn sanitize_reason_vec(reasons: Vec<String>) -> BoundedVec<SafeText<200>, MAX_QA_VERDICT_REASONS> {
    let cleaned = reasons
        .into_iter()
        .filter_map(|r| sanitize_trimmed_text(&r, 200))
        .filter_map(|r| SafeText::<200>::parse(&r).ok())
        .take(MAX_QA_VERDICT_REASONS)
        .collect();
    BoundedVec(cleaned)
}

impl QaComputedVerdict {
    fn non_passing(
        status: QaVerdictStatus,
        reasons: Vec<String>,
        blocking_and_incomplete_coexist: bool,
    ) -> Self {
        debug_assert!(!matches!(status, QaVerdictStatus::ObservedValid));
        let safe_status = if matches!(status, QaVerdictStatus::ObservedValid) {
            QaVerdictStatus::UnverifiedSource
        } else {
            status
        };
        Self {
            status: safe_status,
            reasons: sanitize_reason_vec(reasons),
            blocking_and_incomplete_coexist,
            is_store_approval: FalseLiteral,
            is_af_run_done: FalseLiteral,
            is_m6_observe_gate: FalseLiteral,
        }
    }

    pub(crate) fn legacy_unparseable(reason: String) -> Self {
        Self::non_passing(QaVerdictStatus::UnverifiedSource, vec![reason], false)
    }
}

mod verdict {
    use super::{
        AndroidQaObservationPayload, FalseLiteral, GitSha40, ManualVerificationPayload,
        ParsedQaEvidenceLayer, QaActionTransition, QaActualPlatform, QaBuildIdentity,
        QaBuildVariant, QaComputedVerdict, QaDeviceContext, QaEvidenceListQueryParams,
        QaExpectedPlatform, QaInvocationMode, QaManualCheckKind, QaManualVerificationItem,
        QaPlatformKind, QaStaticPreflightSummary, QaStoreAttribution, QaStoreDecisionKind,
        QaStoreDecisionRecord, QaTriageAccessStatus, QaTriageCorrelation, QaVerdictStatus,
        ReleaseBuildPayload, SafeText, StaticPreflightPayload, StoreDecisionPayload,
        sanitize_reason_vec,
    };

    fn observed_valid(reason: String) -> QaComputedVerdict {
        QaComputedVerdict {
            status: QaVerdictStatus::ObservedValid,
            reasons: sanitize_reason_vec(vec![reason]),
            blocking_and_incomplete_coexist: false,
            is_store_approval: FalseLiteral,
            is_af_run_done: FalseLiteral,
            is_m6_observe_gate: FalseLiteral,
        }
    }

    fn verdict_for_release_build(payload: &ReleaseBuildPayload<'_>) -> QaComputedVerdict {
        let ReleaseBuildPayload { build } = payload;
        let QaBuildIdentity {
            platform,
            package_name: _,
            source_commit_sha,
            artifact_sha256,
            version_code,
            version_name: _,
            build_variant,
            producer: _,
        } = build;
        let mut reasons = Vec::new();
        if *platform == QaPlatformKind::Unknown {
            reasons.push("Build platform is unknown".to_string());
        }
        if source_commit_sha.is_none() {
            reasons.push("Missing source commit SHA".to_string());
        }
        if artifact_sha256.is_none() {
            reasons.push("Missing release artifact SHA-256 digest".to_string());
        }
        if version_code.is_none() {
            reasons.push("Missing versionCode".to_string());
        }
        match build_variant {
            QaBuildVariant::Release | QaBuildVariant::InternalTest => {}
            QaBuildVariant::Debug | QaBuildVariant::Unknown => {
                reasons.push(
                    "Debug or unknown build cannot serve as release build evidence".to_string(),
                );
            }
        }
        if !reasons.is_empty() {
            return QaComputedVerdict::non_passing(
                QaVerdictStatus::BuildUnverified,
                reasons,
                false,
            );
        }
        observed_valid("Release build identity recorded (not store approval)".to_string())
    }

    fn verdict_for_android_qa(payload: &AndroidQaObservationPayload<'_>) -> QaComputedVerdict {
        let AndroidQaObservationPayload {
            build,
            device,
            triage,
            transitions,
        } = payload;
        let QaBuildIdentity {
            platform,
            package_name: _,
            source_commit_sha,
            artifact_sha256: _,
            version_code: _,
            version_name: _,
            build_variant: _,
            producer: _,
        } = build;
        if *platform != QaPlatformKind::Android {
            return QaComputedVerdict::non_passing(
                QaVerdictStatus::BuildUnverified,
                vec!["Android QA observation requires an android build".to_string()],
                false,
            );
        }
        if source_commit_sha.is_none() {
            return QaComputedVerdict::non_passing(
                QaVerdictStatus::BuildUnverified,
                vec![
                    "Installed build cannot be matched to a verified source commit SHA".to_string(),
                ],
                false,
            );
        }
        let Some(dev) = device else {
            return QaComputedVerdict::non_passing(
                QaVerdictStatus::DevicePolicyRejected,
                vec!["Missing test device context".to_string()],
                false,
            );
        };
        let QaDeviceContext {
            device_alias: _,
            device_serial_hash: _,
            dedicated_test_device,
            dedicated_test_account,
            notifications_disabled: _,
            pre_capture_consent_recorded,
            screen_width_px: _,
            screen_height_px: _,
            reset_after_run_status: _,
        } = dev;
        let mut device_reasons = Vec::new();
        if !*dedicated_test_device {
            device_reasons
                .push("Personal or non-dedicated device is rejected for QA evidence".to_string());
        }
        if !*dedicated_test_account {
            device_reasons.push("Dedicated test account is required".to_string());
        }
        if !*pre_capture_consent_recorded {
            device_reasons.push(
                "Pre-capture consent for screen transmission to host model is missing".to_string(),
            );
        }
        if !device_reasons.is_empty() {
            return QaComputedVerdict::non_passing(
                QaVerdictStatus::DevicePolicyRejected,
                device_reasons,
                false,
            );
        }
        if let Some(tr) = triage {
            let QaTriageCorrelation {
                play_track: _,
                play_release_status: _,
                play_version_codes: _,
                sentry_release: _,
                sentry_overridden_name: _,
                access_status,
            } = tr;
            match access_status {
                QaTriageAccessStatus::Matched => {}
                QaTriageAccessStatus::AmbiguousMultipleBuilds
                | QaTriageAccessStatus::Unmatched
                | QaTriageAccessStatus::Unauthorized
                | QaTriageAccessStatus::Unavailable => {
                    return QaComputedVerdict::non_passing(
                        QaVerdictStatus::BuildUnverified,
                        vec![format!(
                            "Triage correlation status is {}",
                            access_status.as_str()
                        )],
                        false,
                    );
                }
            }
        }
        let mut human_play_needed = false;
        let mut unconfirmed_reasons = Vec::new();
        for step in *transitions {
            let QaActionTransition {
                step_id,
                action_sent,
                condition_preexisting_true,
                verification_matched,
                observed_behavior_confirmed,
                ui_nodes_available,
                baseline_present,
                baseline_serial_hash,
                candidate_serial_hash,
                baseline_viewport,
                candidate_viewport,
                note: _,
            } = step;
            let sid = step_id.as_str();
            if !*baseline_present {
                return QaComputedVerdict::non_passing(
                    QaVerdictStatus::NotComparable,
                    vec![format!(
                        "Step {sid}: baseline missing or lost after restart"
                    )],
                    false,
                );
            }
            match (
                baseline_serial_hash.as_ref(),
                candidate_serial_hash.as_ref(),
            ) {
                (Some(b), Some(c)) if b != c => {
                    return QaComputedVerdict::non_passing(
                        QaVerdictStatus::NotComparable,
                        vec![format!(
                            "Step {sid}: baseline and candidate device serial mismatch"
                        )],
                        false,
                    );
                }
                (Some(_), None) | (None, Some(_)) => {
                    return QaComputedVerdict::non_passing(
                        QaVerdictStatus::NotComparable,
                        vec![format!(
                            "Step {sid}: baseline and candidate device serial comparison incomplete"
                        )],
                        false,
                    );
                }
                (Some(_), Some(_)) | (None, None) => {}
            }
            match (baseline_viewport.as_ref(), candidate_viewport.as_ref()) {
                (Some(b), Some(c)) if b != c => {
                    return QaComputedVerdict::non_passing(
                        QaVerdictStatus::NotComparable,
                        vec![format!(
                            "Step {sid}: baseline and candidate screen resolution mismatch"
                        )],
                        false,
                    );
                }
                (Some(_), None) | (None, Some(_)) => {
                    return QaComputedVerdict::non_passing(
                        QaVerdictStatus::NotComparable,
                        vec![format!(
                            "Step {sid}: baseline and candidate screen resolution comparison incomplete"
                        )],
                        false,
                    );
                }
                (Some(_), Some(_)) | (None, None) => {}
            }
            if !*ui_nodes_available {
                human_play_needed = true;
            }
            if *condition_preexisting_true {
                unconfirmed_reasons.push(format!(
                    "Step {sid}: condition was already true prior to action (not transition evidence)"
                ));
            } else if !*action_sent {
                unconfirmed_reasons.push(format!(
                    "Step {sid}: no action was sent for transition evidence"
                ));
            } else if !*verification_matched || !*observed_behavior_confirmed {
                unconfirmed_reasons.push(format!(
                    "Step {sid}: action sent without confirmed matching transition"
                ));
            }
        }
        if human_play_needed {
            return QaComputedVerdict::non_passing(
                QaVerdictStatus::HumanPlayRequired,
                vec![
                    "UI hierarchy lacks meaningful nodes for game canvas; human play verification required"
                        .to_string(),
                ],
                false,
            );
        }
        if !unconfirmed_reasons.is_empty() {
            return QaComputedVerdict::non_passing(
                QaVerdictStatus::TransitionUnconfirmed,
                unconfirmed_reasons,
                false,
            );
        }
        observed_valid(
            "Device QA observation recorded (external observation only; not af run.done or M6 observe gate)"
                .to_string(),
        )
    }

    fn verdict_for_static_preflight(payload: &StaticPreflightPayload<'_>) -> QaComputedVerdict {
        let StaticPreflightPayload {
            build,
            static_preflight,
        } = payload;
        let QaBuildIdentity {
            platform: build_platform,
            package_name: _,
            source_commit_sha,
            artifact_sha256: _,
            version_code: _,
            version_name: _,
            build_variant: _,
            producer: _,
        } = build;
        let Some(scan) = static_preflight else {
            return QaComputedVerdict::non_passing(
                QaVerdictStatus::UnverifiedSource,
                vec!["Missing static preflight summary".to_string()],
                false,
            );
        };
        let QaStaticPreflightSummary {
            tool_name: _,
            tool_version: _,
            invocation_mode,
            app_dir_id: _,
            expected_platform,
            actual_platform,
            exit_code,
            blocking_count,
            high_severity_remaining,
            unchecked_count,
            exception_count,
            coverage_complete,
            executed_at: _,
            exclude_from_model_memory_and_rag: _,
        } = scan;
        match invocation_mode {
            QaInvocationMode::StandaloneGuard => {}
            QaInvocationMode::Hook
            | QaInvocationMode::ReleaseAudit
            | QaInvocationMode::FleetSweep
            | QaInvocationMode::Other => {
                return QaComputedVerdict::non_passing(
                    QaVerdictStatus::UnverifiedSource,
                    vec![format!(
                        "Invocation mode {} does not match standalone guard contract",
                        invocation_mode.as_str()
                    )],
                    false,
                );
            }
        }
        let mut reasons = Vec::new();
        match (*expected_platform, *actual_platform) {
            (QaExpectedPlatform::Android, QaActualPlatform::Android)
            | (QaExpectedPlatform::Ios, QaActualPlatform::Ios)
            | (QaExpectedPlatform::Both, QaActualPlatform::Both)
            | (QaExpectedPlatform::Android, QaActualPlatform::Both)
            | (QaExpectedPlatform::Ios, QaActualPlatform::Both) => {}
            (QaExpectedPlatform::Both, QaActualPlatform::Android)
            | (QaExpectedPlatform::Both, QaActualPlatform::Ios)
            | (QaExpectedPlatform::Android, QaActualPlatform::Ios)
            | (QaExpectedPlatform::Ios, QaActualPlatform::Android)
            | (
                QaExpectedPlatform::Android | QaExpectedPlatform::Ios | QaExpectedPlatform::Both,
                QaActualPlatform::Unknown,
            ) => {
                reasons.push(format!(
                    "Platform mismatch: expected {}, scanned {}",
                    expected_platform.as_str(),
                    actual_platform.as_str()
                ));
            }
            (
                QaExpectedPlatform::Android | QaExpectedPlatform::Ios | QaExpectedPlatform::Both,
                QaActualPlatform::WebOnly,
            ) => {
                reasons.push(format!(
                    "Web-only scan cannot satisfy {} readiness",
                    expected_platform.as_str()
                ));
            }
        }
        let has_blocking = blocking_count.get() > 0 || *exit_code == 2;
        let has_incomplete = !*coverage_complete || unchecked_count.get() > 0 || *exit_code == 1;
        let coexist = has_blocking && has_incomplete;
        if has_blocking {
            reasons.push(format!("Blocking issues found ({})", blocking_count.get()));
        }
        if has_incomplete {
            reasons.push(format!(
                "Incomplete scan coverage (unchecked: {})",
                unchecked_count.get()
            ));
        }
        if high_severity_remaining.get() > 0 {
            reasons.push(format!(
                "High-severity findings remain ({})",
                high_severity_remaining.get()
            ));
        }
        if exception_count.get() > 0 {
            reasons.push(format!(
                "Active scanner exceptions ({}) prevent automatic clear",
                exception_count.get()
            ));
        }
        if *exit_code != 0 && !has_blocking && !has_incomplete {
            reasons.push(format!("Non-zero exit code ({exit_code})"));
        }
        if !reasons.is_empty() {
            return QaComputedVerdict::non_passing(
                QaVerdictStatus::BlockedOrIncomplete,
                reasons,
                coexist,
            );
        }
        match (*build_platform, *expected_platform) {
            (QaPlatformKind::Android, QaExpectedPlatform::Android | QaExpectedPlatform::Both)
            | (QaPlatformKind::Ios, QaExpectedPlatform::Ios | QaExpectedPlatform::Both) => {}
            (QaPlatformKind::Unknown, _) => {
                return QaComputedVerdict::non_passing(
                    QaVerdictStatus::BuildUnverified,
                    vec!["Build platform is unknown".to_string()],
                    false,
                );
            }
            (QaPlatformKind::Web, _) => {
                return QaComputedVerdict::non_passing(
                    QaVerdictStatus::BuildUnverified,
                    vec!["Web build cannot satisfy mobile static preflight".to_string()],
                    false,
                );
            }
            (QaPlatformKind::Android, QaExpectedPlatform::Ios)
            | (QaPlatformKind::Ios, QaExpectedPlatform::Android) => {
                return QaComputedVerdict::non_passing(
                    QaVerdictStatus::BuildUnverified,
                    vec![
                        "Build platform does not match static preflight expectedPlatform"
                            .to_string(),
                    ],
                    false,
                );
            }
        }
        if source_commit_sha.is_none() {
            return QaComputedVerdict::non_passing(
                QaVerdictStatus::BuildUnverified,
                vec!["Missing source commit SHA".to_string()],
                false,
            );
        }
        observed_valid(
            "Standalone static preflight clear (not runtime or store approval)".to_string(),
        )
    }

    fn verdict_for_manual_verification(
        payload: &ManualVerificationPayload<'_>,
        query: Option<&QaEvidenceListQueryParams>,
    ) -> QaComputedVerdict {
        let ManualVerificationPayload {
            manual_verification,
        } = payload;
        let Some(manual) = manual_verification else {
            return QaComputedVerdict::non_passing(
                QaVerdictStatus::UnverifiedSource,
                vec!["Missing manual verification payload".to_string()],
                false,
            );
        };
        let QaManualVerificationItem {
            check_kind,
            checked_at: _,
            target_build_sha,
            target_build_artifact_sha256,
            declaration_version,
            device_alias: _,
            web_url,
            verified_by_human,
            summary: _,
        } = manual;
        if !*verified_by_human {
            return QaComputedVerdict::non_passing(
                QaVerdictStatus::UnverifiedSource,
                vec!["Manual check is not confirmed by a human".to_string()],
                false,
            );
        }
        if let Some(q) = query {
            let build_stale = q
                .current_build_sha
                .as_deref()
                .is_some_and(|cur| target_build_sha.as_ref().map(GitSha40::as_str) != Some(cur));
            let decl_stale = q
                .current_declaration_version
                .as_deref()
                .is_some_and(|cur| declaration_version.as_ref().map(SafeText::as_str) != Some(cur));
            if build_stale || decl_stale {
                return QaComputedVerdict::non_passing(
                    QaVerdictStatus::SupersededPreviousBuild,
                    vec![
                        "Manual verification targeted an earlier build or declaration".to_string(),
                    ],
                    false,
                );
            }
        }
        if target_build_sha.is_none() && target_build_artifact_sha256.is_none() {
            return QaComputedVerdict::non_passing(
                QaVerdictStatus::BuildUnverified,
                vec![
                    "Manual pass without target build SHA or artifact digest is rejected"
                        .to_string(),
                ],
                false,
            );
        }
        match check_kind {
            QaManualCheckKind::PlayExternalWebDeletion if web_url.is_none() => {
                return QaComputedVerdict::non_passing(
                    QaVerdictStatus::UnverifiedSource,
                    vec!["Google Play external web deletion check requires a web URL".to_string()],
                    false,
                );
            }
            QaManualCheckKind::PlayExternalWebDeletion
            | QaManualCheckKind::InAppAccountDeletion
            | QaManualCheckKind::DataCollectionDisclosureMatch
            | QaManualCheckKind::ReviewerFeatureAccess => {}
        }
        observed_valid(
            "Human manual verification recorded for target build (not store approval)".to_string(),
        )
    }

    fn verdict_for_store_decision(payload: &StoreDecisionPayload<'_>) -> QaComputedVerdict {
        let StoreDecisionPayload { store_decision } = payload;
        let Some(decision_rec) = store_decision else {
            return QaComputedVerdict::non_passing(
                QaVerdictStatus::UserReportedUnverified,
                vec!["Missing store decision payload".to_string()],
                false,
            );
        };
        let QaStoreDecisionRecord {
            store,
            track: _,
            decision,
            official_notice_ref,
            notice_date,
            attribution,
        } = decision_rec;
        match attribution {
            QaStoreAttribution::OfficialNoticeVerified => {}
            QaStoreAttribution::UserReportedUnverified => {
                return QaComputedVerdict::non_passing(
                    QaVerdictStatus::UserReportedUnverified,
                    vec![
                        "Store decision without official notice reference and date is marked user-reported (unverified)"
                            .to_string(),
                    ],
                    false,
                );
            }
        }
        if official_notice_ref.is_none() || notice_date.is_none() {
            return QaComputedVerdict::non_passing(
                QaVerdictStatus::UserReportedUnverified,
                vec![
                    "Store decision without official notice reference and date is marked user-reported (unverified)"
                        .to_string(),
                ],
                false,
            );
        }
        match decision {
            QaStoreDecisionKind::Approved
            | QaStoreDecisionKind::Rejected
            | QaStoreDecisionKind::InReview
            | QaStoreDecisionKind::Pending => {}
            QaStoreDecisionKind::Unknown => {
                return QaComputedVerdict::non_passing(
                    QaVerdictStatus::UserReportedUnverified,
                    vec!["Store decision outcome is unknown".to_string()],
                    false,
                );
            }
        }
        observed_valid(format!(
            "External {} notice recorded by human ({})",
            store.as_str(),
            decision.as_str()
        ))
    }

    pub(crate) fn compute_verdict(
        layer: &ParsedQaEvidenceLayer<'_>,
        query: Option<&QaEvidenceListQueryParams>,
    ) -> QaComputedVerdict {
        match layer {
            ParsedQaEvidenceLayer::ReleaseBuild(p) => verdict_for_release_build(p),
            ParsedQaEvidenceLayer::AndroidQaObservation(p) => verdict_for_android_qa(p),
            ParsedQaEvidenceLayer::StaticPreflight(p) => verdict_for_static_preflight(p),
            ParsedQaEvidenceLayer::ManualVerification(p) => {
                verdict_for_manual_verification(p, query)
            }
            ParsedQaEvidenceLayer::StoreDecision(p) => verdict_for_store_decision(p),
        }
    }
}

mod legacy_display {
    use serde_json::Value;

    use super::{
        BoundedVec, EvidenceId, IsoUtcTimestamp, PackageName, QaArtifactRef, QaBuildIdentity,
        QaBuildVariant, QaComputedVerdict, QaEvidenceLayer, QaEvidenceRecord, QaHostCli,
        QaPlatformKind, RequiredNullable, SafeText, SchemaVersion, SegmentId,
        sanitize_trimmed_text,
    };

    const DISPLAY_DEFAULT_PROJECT_ID: &str = "default";
    const DISPLAY_DEFAULT_PACKAGE_NAME: &str = "app.unknown";
    const DISPLAY_DEFAULT_SUBMITTED_BY: &str = "desktop_owner:local-human";

    fn display_evidence_id(raw: &Value) -> EvidenceId {
        let candidate = raw
            .get("evidenceId")
            .or_else(|| raw.get("id"))
            .and_then(Value::as_str)
            .unwrap_or("");
        EvidenceId::parse_canonical(candidate)
            .unwrap_or_else(|_| EvidenceId::from_legacy_alias(candidate))
    }

    fn display_project_id(raw: &Value) -> SegmentId {
        raw.get("projectId")
            .and_then(Value::as_str)
            .and_then(|s| SegmentId::parse(s).ok())
            .unwrap_or_else(|| SegmentId(DISPLAY_DEFAULT_PROJECT_ID.to_string()))
    }

    fn display_run_id(raw: &Value) -> Option<SegmentId> {
        raw.get("runId")
            .and_then(Value::as_str)
            .and_then(|s| SegmentId::parse(s).ok())
    }

    fn display_layer(raw: &Value) -> QaEvidenceLayer {
        raw.get("layer")
            .and_then(Value::as_str)
            .and_then(QaEvidenceLayer::from_str)
            .unwrap_or(QaEvidenceLayer::ReleaseBuild)
    }

    fn display_host_cli(raw: &Value) -> QaHostCli {
        raw.get("hostCli")
            .and_then(Value::as_str)
            .and_then(QaHostCli::from_str)
            .unwrap_or(QaHostCli::ManualExternal)
    }

    fn display_submitted_by(raw: &Value) -> SafeText<96> {
        raw.get("submittedBy")
            .and_then(Value::as_str)
            .and_then(|s| sanitize_trimmed_text(s, 96))
            .and_then(|s| SafeText::<96>::parse(&s).ok())
            .unwrap_or_else(|| SafeText(DISPLAY_DEFAULT_SUBMITTED_BY.to_string()))
    }

    fn display_submitted_at(raw: &Value) -> IsoUtcTimestamp {
        raw.get("submittedAt")
            .and_then(Value::as_str)
            .and_then(|s| IsoUtcTimestamp::parse(s).ok())
            .unwrap_or_else(IsoUtcTimestamp::now_millis)
    }

    fn display_build(raw: &Value) -> QaBuildIdentity {
        raw.get("build")
            .and_then(|b| serde_json::from_value::<QaBuildIdentity>(b.clone()).ok())
            .unwrap_or_else(|| QaBuildIdentity {
                platform: QaPlatformKind::Unknown,
                package_name: PackageName(DISPLAY_DEFAULT_PACKAGE_NAME.to_string()),
                source_commit_sha: RequiredNullable(None),
                artifact_sha256: RequiredNullable(None),
                version_code: RequiredNullable(None),
                version_name: RequiredNullable(None),
                build_variant: QaBuildVariant::Unknown,
                producer: RequiredNullable(None),
            })
    }

    fn display_artifacts(raw: &Value) -> BoundedVec<QaArtifactRef, 32> {
        let Some(items) = raw.get("artifacts").and_then(Value::as_array) else {
            return BoundedVec::empty();
        };
        let valid = items
            .iter()
            .filter_map(|item| serde_json::from_value::<QaArtifactRef>(item.clone()).ok())
            .take(32)
            .collect();
        BoundedVec(valid)
    }

    fn display_note(raw: &Value) -> Option<SafeText<400>> {
        raw.get("unverifiedScopeNote")
            .and_then(Value::as_str)
            .and_then(|s| sanitize_trimmed_text(s, 400))
            .and_then(|s| SafeText::<400>::parse(&s).ok())
    }

    pub(crate) fn build_unparseable_record(raw: &Value, parse_error: &str) -> QaEvidenceRecord {
        let reason = format!("Legacy record failed strict schema validation: {parse_error}");
        QaEvidenceRecord {
            schema: SchemaVersion,
            evidence_id: display_evidence_id(raw),
            project_id: display_project_id(raw),
            run_id: RequiredNullable(display_run_id(raw)),
            layer: display_layer(raw),
            host_cli: display_host_cli(raw),
            external_manual_handoff: raw
                .get("externalManualHandoff")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            submitted_by: display_submitted_by(raw),
            submitted_at: display_submitted_at(raw),
            build: display_build(raw),
            device: RequiredNullable(None),
            triage: RequiredNullable(None),
            transitions: BoundedVec::empty(),
            static_preflight: RequiredNullable(None),
            manual_verification: RequiredNullable(None),
            store_decision: RequiredNullable(None),
            artifacts: display_artifacts(raw),
            unverified_scope_note: RequiredNullable(display_note(raw)),
            verdict: QaComputedVerdict::legacy_unparseable(reason),
        }
    }
}

pub(crate) fn parse_qa_evidence_list_raw_query(
    raw_query: Option<&str>,
) -> Result<QaEvidenceListQueryParams, String> {
    let mut parsed = QaEvidenceListQueryParams::default();
    let Some(qs) = raw_query else {
        return Ok(parsed);
    };
    if qs.is_empty() {
        return Ok(parsed);
    }
    for (key, value) in form_urlencoded::parse(qs.as_bytes()) {
        let key_str = key.as_ref();
        let val_str = value.as_ref();
        match key_str {
            "projectId" => {
                if parsed.project_id.is_some() {
                    return Err("Duplicate projectId query parameter".to_string());
                }
                if !is_safe_segment_id(val_str) {
                    return Err("Invalid projectId query parameter".to_string());
                }
                parsed.project_id = Some(val_str.to_string());
            }
            "runId" => {
                if parsed.run_id.is_some() {
                    return Err("Duplicate runId query parameter".to_string());
                }
                if !is_safe_segment_id(val_str) {
                    return Err("Invalid runId query parameter".to_string());
                }
                parsed.run_id = Some(val_str.to_string());
            }
            "layer" => {
                if parsed.layer.is_some() {
                    return Err("Duplicate layer query parameter".to_string());
                }
                let Some(layer) = QaEvidenceLayer::from_str(val_str) else {
                    return Err("Invalid layer query parameter".to_string());
                };
                parsed.layer = Some(layer);
            }
            "currentBuildSha" => {
                if parsed.current_build_sha.is_some() {
                    return Err("Duplicate currentBuildSha query parameter".to_string());
                }
                if !is_lower_hex_len(val_str, 40) {
                    return Err("Invalid currentBuildSha query parameter".to_string());
                }
                parsed.current_build_sha = Some(val_str.to_string());
            }
            "currentDeclarationVersion" => {
                if parsed.current_declaration_version.is_some() {
                    return Err("Duplicate currentDeclarationVersion query parameter".to_string());
                }
                if !is_exact_safe_trimmed_text(val_str, 64) {
                    return Err("Invalid currentDeclarationVersion query parameter".to_string());
                }
                parsed.current_declaration_version = Some(val_str.to_string());
            }
            _ => {
                return Err(format!("Unsupported query parameter: {key_str}"));
            }
        }
    }
    Ok(parsed)
}

pub(crate) fn parse_qa_evidence_submission(
    raw: Value,
) -> Result<QaEvidenceSubmitRequest, SubmitParseError> {
    serde_json::from_value::<QaEvidenceSubmitRequest>(raw).map_err(|err| {
        let msg = err.to_string();
        if let Some(stripped) = msg.strip_prefix(INVALID_PATH_ERROR_PREFIX) {
            return SubmitParseError {
                code: "invalid_path",
                message: stripped.to_string(),
            };
        }
        if msg.contains(INVALID_PATH_ERROR_PREFIX) {
            return SubmitParseError {
                code: "invalid_path",
                message: msg
                    .split_once(INVALID_PATH_ERROR_PREFIX)
                    .map_or(msg.as_str(), |(_, rest)| rest)
                    .to_string(),
            };
        }
        if msg.contains(ARTIFACT_UNVERIFIED_ERROR_PREFIX) {
            return SubmitParseError {
                code: "artifact_unverified",
                message: msg
                    .split_once(ARTIFACT_UNVERIFIED_ERROR_PREFIX)
                    .map_or(msg.as_str(), |(_, rest)| rest)
                    .to_string(),
            };
        }
        SubmitParseError {
            code: "invalid_request",
            message: msg,
        }
    })
}

pub(crate) fn build_stored_record_from_submission(
    req: QaEvidenceSubmitRequest,
    evidence_id: &str,
    submitted_by: &str,
    submitted_at: &str,
) -> Result<QaEvidenceRecord, SubmitParseError> {
    let evidence_id = EvidenceId::parse_canonical(evidence_id).map_err(|msg| SubmitParseError {
        code: "invalid_request",
        message: msg,
    })?;
    let submitted_by = SafeText::<96>::parse(submitted_by).map_err(|msg| SubmitParseError {
        code: "invalid_request",
        message: msg,
    })?;
    let submitted_at = IsoUtcTimestamp::parse(submitted_at).map_err(|msg| SubmitParseError {
        code: "invalid_request",
        message: msg,
    })?;
    let QaEvidenceSubmitRequest {
        project_id,
        run_id,
        layer,
        host_cli,
        external_manual_handoff,
        build,
        mut device,
        raw_device_serial,
        triage,
        transitions,
        static_preflight,
        manual_verification,
        store_decision,
        artifacts,
        unverified_scope_note,
    } = req;
    if let (Some(raw_serial), Some(dev)) = (raw_device_serial, device.as_mut())
        && dev.device_serial_hash.is_none()
    {
        let digest = sha256_lower_hex(raw_serial.as_str().as_bytes());
        dev.device_serial_hash =
            RequiredNullable(Some(Sha256Hex::from_hex(&digest).map_err(|msg| {
                SubmitParseError {
                    code: "internal_error",
                    message: msg,
                }
            })?));
    }
    let transitions = transitions.unwrap_or_else(BoundedVec::empty);
    let artifacts = artifacts.unwrap_or_else(BoundedVec::empty);
    let parsed_layer = ParsedQaEvidenceLayer::from_parts(
        layer,
        &build,
        device.as_ref(),
        triage.as_ref(),
        transitions.as_slice(),
        static_preflight.as_ref(),
        manual_verification.as_ref(),
        store_decision.as_ref(),
    );
    let verdict = verdict::compute_verdict(&parsed_layer, None);
    Ok(QaEvidenceRecord {
        schema: SchemaVersion,
        evidence_id,
        project_id,
        run_id: RequiredNullable(run_id),
        layer,
        host_cli,
        external_manual_handoff: external_manual_handoff.unwrap_or(true),
        submitted_by,
        submitted_at,
        build,
        device: RequiredNullable(device),
        triage: RequiredNullable(triage),
        transitions,
        static_preflight: RequiredNullable(static_preflight),
        manual_verification: RequiredNullable(manual_verification),
        store_decision: RequiredNullable(store_decision),
        artifacts,
        unverified_scope_note: RequiredNullable(unverified_scope_note),
        verdict,
    })
}

pub(crate) fn parse_stored_qa_evidence_record(
    raw: &Value,
    query: Option<&QaEvidenceListQueryParams>,
) -> QaEvidenceRecord {
    match serde_json::from_value::<QaEvidenceRecord>(raw.clone()) {
        Ok(mut record) => {
            let parsed_layer = ParsedQaEvidenceLayer::from_record(&record);
            record.verdict = verdict::compute_verdict(&parsed_layer, query);
            record
        }
        Err(err) => legacy_display::build_unparseable_record(raw, &err.to_string()),
    }
}

pub(crate) fn build_qa_evidence_list_response(
    raw_records: &[Value],
    query: &QaEvidenceListQueryParams,
) -> QaEvidenceListResponse {
    let mut counts_by_layer = QaCountsByLayer::zero();
    let mut records = Vec::with_capacity(raw_records.len());
    for raw in raw_records {
        let record = parse_stored_qa_evidence_record(raw, Some(query));
        counts_by_layer.increment(record.layer);
        records.push(record);
    }
    QaEvidenceListResponse {
        schema: SchemaVersion,
        generated_at: IsoUtcTimestamp::now_millis(),
        records,
        counts_by_layer,
    }
}

pub(crate) fn now_iso_utc_millis() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

pub(crate) fn is_legacy_evidence_alias(value: &str) -> bool {
    value
        .strip_prefix(LEGACY_EVIDENCE_ID_PREFIX)
        .is_some_and(|hex| is_lower_hex_len(hex, 64))
}

pub(crate) fn is_canonical_evidence_id(value: &str) -> bool {
    is_safe_segment_id(value) && !value.contains("..") && !is_legacy_evidence_alias(value)
}

pub(crate) fn legacy_evidence_alias(raw_id: &str) -> String {
    format!(
        "{LEGACY_EVIDENCE_ID_PREFIX}{}",
        sha256_lower_hex(raw_id.as_bytes())
    )
}

pub(crate) fn artifact_relative_path(obj: &Map<String, Value>) -> Option<&str> {
    obj.get("relativePath")
        .or_else(|| obj.get("relPath"))
        .or_else(|| obj.get("path"))
        .and_then(Value::as_str)
}

fn is_control_or_bidi(c: char) -> bool {
    let code = c as u32;
    code <= 0x1f
        || (0x7f..=0x9f).contains(&code)
        || code == 0x061c
        || (0x200b..=0x200f).contains(&code)
        || (0x2028..=0x202e).contains(&code)
        || (0x2060..=0x206f).contains(&code)
        || code == 0xfeff
}

fn is_exact_safe_trimmed_text(value: &str, max_len: usize) -> bool {
    !value.is_empty()
        && value == value.trim()
        && value.encode_utf16().count() <= max_len
        && !value.chars().any(is_control_or_bidi)
}

fn sanitize_trimmed_text(value: &str, max_len: usize) -> Option<String> {
    let cleaned: String = value.chars().filter(|c| !is_control_or_bidi(*c)).collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut out = String::new();
    let mut utf16_len = 0usize;
    for ch in trimmed.chars() {
        let ch_len = ch.len_utf16();
        if utf16_len + ch_len > max_len {
            break;
        }
        out.push(ch);
        utf16_len += ch_len;
    }
    let final_trimmed = out.trim();
    if final_trimmed.is_empty() {
        None
    } else {
        Some(final_trimmed.to_string())
    }
}

fn is_valid_iso_utc_timestamp(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.last() != Some(&b'Z') {
        return false;
    }
    let body = &value[..value.len() - 1];
    let (main, frac) = match body.split_once('.') {
        Some((m, f)) => (m, Some(f)),
        None => (body, None),
    };
    if main.len() != 19 {
        return false;
    }
    let mb = main.as_bytes();
    if mb[4] != b'-' || mb[7] != b'-' || mb[10] != b'T' || mb[13] != b':' || mb[16] != b':' {
        return false;
    }
    if let Some(f) = frac
        && (!(1..=3).contains(&f.len()) || !f.bytes().all(|b| b.is_ascii_digit()))
    {
        return false;
    }
    let parse_num = |start: usize, end: usize| -> Option<u32> {
        let slice = &main[start..end];
        if !slice.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        slice.parse::<u32>().ok()
    };
    let (Some(year), Some(month), Some(day), Some(hour), Some(minute), Some(second)) = (
        parse_num(0, 4),
        parse_num(5, 7),
        parse_num(8, 10),
        parse_num(11, 13),
        parse_num(14, 16),
        parse_num(17, 19),
    ) else {
        return false;
    };
    if year < 100 || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return false;
    }
    if hour > 23 || minute > 59 || second > 59 {
        return false;
    }
    NaiveDate::from_ymd_opt(year as i32, month, day).is_some()
}

fn is_safe_segment_id(value: &str) -> bool {
    if value.is_empty() || value.len() > 128 {
        return false;
    }
    let mut bytes = value.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    if !first.is_ascii_alphanumeric() {
        return false;
    }
    bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-'))
}

fn is_valid_package_name(value: &str) -> bool {
    let mut segments = value.split('.');
    let Some(first) = segments.next() else {
        return false;
    };
    let mut first_bytes = first.bytes();
    let Some(first_ch) = first_bytes.next() else {
        return false;
    };
    if !first_ch.is_ascii_alphabetic()
        || !first_bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return false;
    }
    let mut count = 1usize;
    for seg in segments {
        if seg.is_empty() || !seg.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            return false;
        }
        count += 1;
    }
    count >= 2
}

fn is_lower_hex_len(value: &str, expected_len: usize) -> bool {
    value.len() == expected_len
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_valid_viewport(value: &str) -> bool {
    let Some((w, h)) = value.split_once('x') else {
        return false;
    };
    (2..=5).contains(&w.len())
        && (2..=5).contains(&h.len())
        && w.bytes().all(|b| b.is_ascii_digit())
        && h.bytes().all(|b| b.is_ascii_digit())
}

fn is_valid_http_url(value: &str) -> bool {
    !value.is_empty()
        && value == value.trim()
        && !value.chars().any(is_control_or_bidi)
        && value.encode_utf16().count() <= 512
        && Url::parse(value)
            .ok()
            .is_some_and(|u| matches!(u.scheme(), "http" | "https"))
}

fn is_windows_reserved_stem(stem: &str) -> bool {
    let lower = stem.to_lowercase();
    if matches!(lower.as_str(), "con" | "prn" | "aux" | "nul") {
        return true;
    }
    let rest = lower
        .strip_prefix("com")
        .or_else(|| lower.strip_prefix("lpt"));
    let Some(suffix) = rest else {
        return false;
    };
    let mut chars = suffix.chars();
    let Some(ch) = chars.next() else {
        return false;
    };
    chars.next().is_none() && matches!(ch, '1'..='9' | '\u{00b9}' | '\u{00b2}' | '\u{00b3}')
}

fn is_ntfs_short_name(stem: &str) -> bool {
    let Some((_, tail)) = stem.rsplit_once('~') else {
        return false;
    };
    !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit())
}

pub(crate) fn is_safe_relative_evidence_path(path: &str) -> bool {
    if path.is_empty() || path.encode_utf16().count() > 256 || path != path.trim() {
        return false;
    }
    if path.chars().any(is_control_or_bidi) {
        return false;
    }
    if path.contains('\\') || path.contains(':') || path.starts_with('/') || path.ends_with('/') {
        return false;
    }
    for segment in path.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return false;
        }
        if segment != segment.trim() || segment.ends_with('.') {
            return false;
        }
        let lower_seg = segment.to_ascii_lowercase();
        if lower_seg == ".agent-flow" || lower_seg == ".git" {
            return false;
        }
        let stem = segment.split('.').next().unwrap_or("").trim();
        if is_windows_reserved_stem(stem) || is_ntfs_short_name(stem) {
            return false;
        }
    }
    true
}

fn artifact_mime_allowed_for_kind(kind: QaArtifactKind, mime: QaArtifactMimeType) -> bool {
    match kind {
        QaArtifactKind::MoruScreenshotJpeg => matches!(
            mime,
            QaArtifactMimeType::ImageJpeg
                | QaArtifactMimeType::ImagePng
                | QaArtifactMimeType::ImageWebp
        ),
        QaArtifactKind::MoruRecordFramesPngStrip => mime == QaArtifactMimeType::ImagePng,
        QaArtifactKind::MoruUiHierarchyJson
        | QaArtifactKind::MoruPerfGfxinfoJson
        | QaArtifactKind::MoruBaselineCompareJson
        | QaArtifactKind::StaticGuardSummaryJson
        | QaArtifactKind::PlaySentryTriageJson => mime == QaArtifactMimeType::ApplicationJson,
        QaArtifactKind::ManualChecklistNote => {
            matches!(
                mime,
                QaArtifactMimeType::TextPlain | QaArtifactMimeType::ApplicationJson
            )
        }
    }
}

fn artifact_extension_matches_mime(path: &str, mime: QaArtifactMimeType) -> bool {
    let lower = path.to_ascii_lowercase();
    match mime {
        QaArtifactMimeType::ImagePng => lower.ends_with(".png"),
        QaArtifactMimeType::ImageJpeg => lower.ends_with(".jpg") || lower.ends_with(".jpeg"),
        QaArtifactMimeType::ImageWebp => lower.ends_with(".webp"),
        QaArtifactMimeType::ApplicationJson => lower.ends_with(".json"),
        QaArtifactMimeType::TextPlain => lower.ends_with(".txt") || lower.ends_with(".log"),
    }
}

impl fmt::Display for SubmitParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use serde_json::{Value, json};

    use super::{
        JS_MAX_SAFE_INTEGER, MAX_QA_TRANSITIONS_PER_RECORD, QaEvidenceLayer, QaVerdictStatus,
        build_qa_evidence_list_response, build_stored_record_from_submission,
        is_canonical_evidence_id, is_legacy_evidence_alias, legacy_evidence_alias,
        parse_qa_evidence_list_raw_query, parse_qa_evidence_submission,
        parse_stored_qa_evidence_record,
    };

    const LAYERS: [&str; 5] = [
        "release_build",
        "android_qa_observation",
        "static_preflight",
        "manual_verification",
        "store_decision",
    ];

    const VALID_TS: &str = "2026-12-22T04:31:00.000Z";
    const SHA40: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const SHA64: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    fn load_shared_fixture() -> Value {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../app/packages/contracts/test/fixtures/qa-evidence-strict-samples.json");
        let text = fs::read_to_string(&path).expect("read shared fixture");
        serde_json::from_str(&text).expect("parse shared fixture")
    }

    fn eval_submit_status(payload: Value) -> Option<QaVerdictStatus> {
        let req = parse_qa_evidence_submission(payload).ok()?;
        let rec = build_stored_record_from_submission(
            req,
            "qa-test-1",
            "desktop_owner:local-human",
            VALID_TS,
        )
        .ok()?;
        Some(rec.verdict.status)
    }

    fn assert_non_approval_flags_false(record_json: &Value) {
        assert_eq!(record_json["verdict"]["isStoreApproval"], false);
        assert_eq!(record_json["verdict"]["isAfRunDone"], false);
        assert_eq!(record_json["verdict"]["isM6ObserveGate"], false);
    }

    fn collect_object_paths(value: &Value, prefix: &mut Vec<String>, out: &mut Vec<Vec<String>>) {
        match value {
            Value::Object(map) => {
                for (k, v) in map {
                    prefix.push(k.clone());
                    out.push(prefix.clone());
                    collect_object_paths(v, prefix, out);
                    prefix.pop();
                }
            }
            Value::Array(items) => {
                for (idx, item) in items.iter().enumerate() {
                    prefix.push(idx.to_string());
                    collect_object_paths(item, prefix, out);
                    prefix.pop();
                }
            }
            _ => {}
        }
    }

    fn remove_at_path(root: &mut Value, path: &[String]) {
        if path.is_empty() {
            return;
        }
        let mut cursor = root;
        for seg in &path[..path.len() - 1] {
            if let Ok(idx) = seg.parse::<usize>() {
                cursor = &mut cursor[idx];
            } else {
                cursor = &mut cursor[seg.as_str()];
            }
        }
        let last = &path[path.len() - 1];
        if let Value::Object(map) = cursor {
            map.remove(last);
        }
    }

    fn corrupt_at_path(root: &mut Value, path: &[String], replacement: Value) {
        if path.is_empty() {
            return;
        }
        let mut cursor = root;
        for seg in &path[..path.len() - 1] {
            if let Ok(idx) = seg.parse::<usize>() {
                cursor = &mut cursor[idx];
            } else {
                cursor = &mut cursor[seg.as_str()];
            }
        }
        let last = &path[path.len() - 1];
        if let Ok(idx) = last.parse::<usize>() {
            if let Value::Array(items) = cursor {
                items[idx] = replacement;
            }
        } else if let Value::Object(map) = cursor {
            map.insert(last.clone(), replacement);
        }
    }

    fn get_at_path<'a>(root: &'a Value, path: &[String]) -> Option<&'a Value> {
        let mut cursor = root;
        for seg in path {
            if let Ok(idx) = seg.parse::<usize>() {
                cursor = cursor.get(idx)?;
            } else {
                cursor = cursor.get(seg.as_str())?;
            }
        }
        Some(cursor)
    }

    fn is_non_passing_or_rejected_field_removal(path: &[String]) -> bool {
        let leaf = path.last().map(String::as_str).unwrap_or("");
        if matches!(
            leaf,
            "runId"
                | "externalManualHandoff"
                | "unverifiedScopeNote"
                | "triage"
                | "artifacts"
                | "transitions"
                | "note"
                | "frameCount"
                | "durationSec"
                | "fps"
                | "versionName"
                | "producer"
                | "deviceAlias"
                | "deviceSerialHash"
                | "notificationsDisabled"
                | "screenWidthPx"
                | "screenHeightPx"
                | "resetAfterRunStatus"
                | "playTrack"
                | "playReleaseStatus"
                | "playVersionCodes"
                | "sentryRelease"
                | "sentryOverriddenName"
                | "declarationVersion"
                | "artifactId"
                | "relativePath"
                | "mimeType"
                | "sha256"
                | "sizeBytes"
                | "capturedAt"
                | "humanExportApproved"
                | "packageName"
                | "toolName"
                | "toolVersion"
                | "appDirId"
                | "executedAt"
                | "checkedAt"
                | "summary"
                | "track"
        ) {
            return false;
        }
        true
    }

    fn is_optional_submit_field(path: &[String]) -> bool {
        matches!(
            path,
            [k] if matches!(
                k.as_str(),
                "runId"
                    | "externalManualHandoff"
                    | "device"
                    | "triage"
                    | "transitions"
                    | "staticPreflight"
                    | "manualVerification"
                    | "storeDecision"
                    | "artifacts"
                    | "unverifiedScopeNote"
            )
        ) || matches!(
            path.last().map(String::as_str),
            Some("note" | "frameCount" | "durationSec" | "fps")
        )
    }

    fn destructive_value_for(original: &Value) -> Value {
        match original {
            Value::Bool(b) => Value::Bool(!b),
            Value::Number(n) => {
                if n.as_u64() == Some(0) {
                    Value::from(1u64)
                } else {
                    json!("invalid-number")
                }
            }
            Value::String(_) => json!("__INVALID_VALUE__"),
            Value::Array(_) => json!("not-an-array"),
            Value::Object(_) => json!("not-an-object"),
            Value::Null => json!(12345),
        }
    }

    fn next_u64(state: &mut u64) -> u64 {
        let mut x = *state;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        *state = x;
        x
    }

    #[test]
    fn shared_fixture_valid_samples_pass_exactly_once_and_invalid_cases_fail() {
        let fixture = load_shared_fixture();
        for layer in LAYERS {
            let submit = fixture["validSubmitSamples"][layer].clone();
            let req = parse_qa_evidence_submission(submit)
                .unwrap_or_else(|e| panic!("{layer} valid submit failed: {e}"));
            let rec = build_stored_record_from_submission(
                req,
                &format!("qa-valid-{layer}"),
                "desktop_owner:local-human",
                VALID_TS,
            )
            .unwrap_or_else(|e| panic!("{layer} build record failed: {e}"));
            assert_eq!(
                rec.verdict.status,
                QaVerdictStatus::ObservedValid,
                "{layer}"
            );
            assert_eq!(rec.verdict.reasons.len(), 1, "{layer}");
            let rec_val = serde_json::to_value(&rec).expect("serialize record");
            assert_non_approval_flags_false(&rec_val);
            assert!(rec_val.get("id").is_none(), "{layer} leaked id");
            assert!(
                rec_val.get("rawDeviceSerial").is_none(),
                "{layer} leaked rawDeviceSerial"
            );

            let stored_fixture = fixture["validRecordSamples"][layer].clone();
            let reparsed = parse_stored_qa_evidence_record(&stored_fixture, None);
            assert_eq!(
                reparsed.verdict.status,
                QaVerdictStatus::ObservedValid,
                "{layer} stored fixture"
            );
            let reparsed_val = serde_json::to_value(&reparsed).expect("serialize reparsed");
            assert_non_approval_flags_false(&reparsed_val);
        }

        for case in fixture["invalidSubmitCases"]
            .as_array()
            .expect("invalidSubmitCases")
        {
            let name = case["name"].as_str().expect("case name");
            let payload = case["payload"].clone();
            assert!(
                parse_qa_evidence_submission(payload).is_err(),
                "invalidSubmitCase {name} unexpectedly parsed"
            );
        }

        for case in fixture["nonPassingValidSubmitCases"]
            .as_array()
            .expect("nonPassingValidSubmitCases")
        {
            let name = case["name"].as_str().expect("case name");
            let expected_status = case["expectedStatus"].as_str().expect("expectedStatus");
            let expected_coexist = case["expectedCoexist"].as_bool().expect("expectedCoexist");
            let req = parse_qa_evidence_submission(case["payload"].clone())
                .unwrap_or_else(|e| panic!("nonPassingValidSubmitCase {name} failed parse: {e}"));
            let rec = build_stored_record_from_submission(
                req,
                &format!("qa-np-{name}"),
                "desktop_owner:local-human",
                VALID_TS,
            )
            .expect("build record");
            let rec_val = serde_json::to_value(&rec).expect("serialize");
            assert_eq!(rec_val["verdict"]["status"], expected_status, "{name}");
            assert_eq!(
                rec_val["verdict"]["blockingAndIncompleteCoexist"], expected_coexist,
                "{name}"
            );
            assert_ne!(rec.verdict.status, QaVerdictStatus::ObservedValid, "{name}");
        }
    }

    #[test]
    fn mutation_table_removes_and_corrupts_every_field_per_layer_without_passing() {
        let fixture = load_shared_fixture();
        for layer in LAYERS {
            let sample = fixture["validSubmitSamples"][layer].clone();
            let mut paths = Vec::new();
            collect_object_paths(&sample, &mut Vec::new(), &mut paths);
            assert!(!paths.is_empty(), "{layer} has no paths");

            let mut checked_removals = 0usize;
            let mut checked_corruptions = 0usize;

            for path in &paths {
                if !path.last().is_some_and(|seg| seg.parse::<usize>().is_err()) {
                    continue;
                }
                let Some(orig) = get_at_path(&sample, path) else {
                    continue;
                };
                if matches!(orig, Value::Null) {
                    continue;
                }

                let mut removed = sample.clone();
                remove_at_path(&mut removed, path);
                let removed_status = eval_submit_status(removed.clone());
                if !is_optional_submit_field(path) {
                    assert!(
                        parse_qa_evidence_submission(removed.clone()).is_err(),
                        "{layer} removing required field {:?} unexpectedly parsed",
                        path
                    );
                    checked_removals += 1;
                } else if is_non_passing_or_rejected_field_removal(path) {
                    let stored = parse_stored_qa_evidence_record(&removed, None);
                    assert_ne!(
                        stored.verdict.status,
                        QaVerdictStatus::ObservedValid,
                        "{layer} legacy GET missing {:?} passed",
                        path
                    );
                    assert_ne!(
                        removed_status,
                        Some(QaVerdictStatus::ObservedValid),
                        "{layer} submit missing {:?} passed",
                        path
                    );
                    checked_removals += 1;
                }

                let leaf = path.last().map(String::as_str).unwrap_or("");
                if matches!(
                    leaf,
                    "runId"
                        | "unverifiedScopeNote"
                        | "note"
                        | "versionName"
                        | "producer"
                        | "deviceAlias"
                        | "deviceSerialHash"
                        | "notificationsDisabled"
                        | "screenWidthPx"
                        | "screenHeightPx"
                        | "resetAfterRunStatus"
                        | "playTrack"
                        | "playReleaseStatus"
                        | "sentryRelease"
                        | "sentryOverriddenName"
                        | "declarationVersion"
                        | "packageName"
                        | "toolName"
                        | "toolVersion"
                        | "appDirId"
                        | "executedAt"
                        | "checkedAt"
                        | "summary"
                        | "track"
                        | "officialNoticeRef"
                        | "stepId"
                        | "projectId"
                        | "artifactId"
                        | "relativePath"
                        | "capturedAt"
                        | "humanExportApproved"
                        | "externalManualHandoff"
                        | "playVersionCodes"
                ) {
                    let mut corrupted = sample.clone();
                    corrupt_at_path(&mut corrupted, path, json!({ "invalid": true }));
                    assert!(
                        parse_qa_evidence_submission(corrupted).is_err(),
                        "{layer} corrupting field {:?} to object unexpectedly parsed",
                        path
                    );
                    checked_corruptions += 1;
                } else {
                    let mut corrupted = sample.clone();
                    corrupt_at_path(&mut corrupted, path, destructive_value_for(orig));
                    let status = eval_submit_status(corrupted);
                    assert_ne!(
                        status,
                        Some(QaVerdictStatus::ObservedValid),
                        "{layer} corrupting field {:?} unexpectedly produced observed_valid",
                        path
                    );
                    checked_corruptions += 1;
                }
            }

            let record_sample = fixture["validRecordSamples"][layer].clone();
            let mut rec_paths = Vec::new();
            collect_object_paths(&record_sample, &mut Vec::new(), &mut rec_paths);
            for path in &rec_paths {
                if !path.last().is_some_and(|seg| seg.parse::<usize>().is_err()) {
                    continue;
                }
                if matches!(
                    path.last().map(String::as_str),
                    Some("note" | "frameCount" | "durationSec" | "fps")
                ) {
                    continue;
                }
                let mut removed = record_sample.clone();
                remove_at_path(&mut removed, path);
                let parsed = parse_stored_qa_evidence_record(&removed, None);
                assert_eq!(
                    parsed.verdict.status,
                    QaVerdictStatus::UnverifiedSource,
                    "{layer} stored record missing {:?} must fail closed as legacy unverified_source",
                    path
                );
            }

            assert!(checked_removals > 0, "{layer} checked_removals == 0");
            assert!(checked_corruptions > 0, "{layer} checked_corruptions == 0");
        }
    }

    #[test]
    fn seeded_random_destructive_mutations_never_pass() {
        let seed: u64 = 0x2473_e247_3a01_cafe;
        eprintln!("qa_evidence_strict_contract seeded_mutations seed=0x{seed:016x}");
        let mut rng = seed;
        let fixture = load_shared_fixture();

        for layer in LAYERS {
            let sample = fixture["validSubmitSamples"][layer].clone();
            let mut paths = Vec::new();
            collect_object_paths(&sample, &mut Vec::new(), &mut paths);
            let key_paths: Vec<Vec<String>> = paths
                .into_iter()
                .filter(|p| p.last().is_some_and(|seg| seg.parse::<usize>().is_err()))
                .collect();

            for iter in 0..120usize {
                let mut mutated = sample.clone();
                let op = next_u64(&mut rng) % 6;
                let idx = (next_u64(&mut rng) as usize) % key_paths.len();
                let target_path = &key_paths[idx];
                match op {
                    0 => {
                        remove_at_path(&mut mutated, target_path);
                        if is_optional_submit_field(target_path) {
                            mutated["__unexpected_injected__"] = json!(true);
                        }
                    }
                    1 => {
                        mutated["verdict"] = json!({
                            "status": "observed_valid",
                            "reasons": ["forged"],
                            "blockingAndIncompleteCoexist": false,
                            "isStoreApproval": false,
                            "isAfRunDone": false,
                            "isM6ObserveGate": false
                        });
                    }
                    2 => {
                        corrupt_at_path(&mut mutated, target_path, json!({ "bad": iter }));
                    }
                    3 => {
                        mutated["unknownKey"] = json!(iter);
                    }
                    4 => {
                        let Some(orig) = get_at_path(&sample, target_path) else {
                            continue;
                        };
                        if matches!(
                            target_path.last().map(String::as_str),
                            Some(
                                "dedicatedTestDevice"
                                    | "dedicatedTestAccount"
                                    | "preCaptureConsentRecorded"
                                    | "actionSent"
                                    | "conditionPreexistingTrue"
                                    | "verificationMatched"
                                    | "observedBehaviorConfirmed"
                                    | "uiNodesAvailable"
                                    | "baselinePresent"
                                    | "coverageComplete"
                                    | "verifiedByHuman"
                                    | "excludeFromModelMemoryAndRag"
                            )
                        ) {
                            corrupt_at_path(&mut mutated, target_path, destructive_value_for(orig));
                        } else {
                            corrupt_at_path(&mut mutated, target_path, json!(["wrong-type"]));
                        }
                    }
                    _ => {
                        corrupt_at_path(
                            &mut mutated,
                            target_path,
                            Value::from(JS_MAX_SAFE_INTEGER + 1),
                        );
                    }
                }
                let status = eval_submit_status(mutated);
                assert_ne!(
                    status,
                    Some(QaVerdictStatus::ObservedValid),
                    "seed=0x{seed:016x} layer={layer} iter={iter} op={op} path={target_path:?} passed"
                );
            }
        }
    }

    #[test]
    fn regression_checks_for_r3_and_r2_findings() {
        let fixture = load_shared_fixture();

        let mut static_bad_counter = fixture["validSubmitSamples"]["static_preflight"].clone();
        static_bad_counter["staticPreflight"]["blockingCount"] =
            Value::from(JS_MAX_SAFE_INTEGER + 1);
        assert!(parse_qa_evidence_submission(static_bad_counter).is_err());

        let mut static_missing_expected = fixture["validSubmitSamples"]["static_preflight"].clone();
        static_missing_expected["staticPreflight"]
            .as_object_mut()
            .expect("obj")
            .remove("expectedPlatform");
        assert!(parse_qa_evidence_submission(static_missing_expected).is_err());

        let mut static_legacy_bad = fixture["validRecordSamples"]["static_preflight"].clone();
        static_legacy_bad["staticPreflight"]["uncheckedCount"] =
            Value::from(JS_MAX_SAFE_INTEGER + 1);
        assert_eq!(
            parse_stored_qa_evidence_record(&static_legacy_bad, None)
                .verdict
                .status,
            QaVerdictStatus::UnverifiedSource
        );

        let mut android_bad_step_id =
            fixture["validSubmitSamples"]["android_qa_observation"].clone();
        android_bad_step_id["transitions"][0]["stepId"] = json!("Tap login");
        android_bad_step_id["transitions"][0]["actionSent"] = json!(true);
        android_bad_step_id["transitions"][0]["verificationMatched"] = json!(false);
        assert!(parse_qa_evidence_submission(android_bad_step_id).is_err());

        let mut legacy_bad_step_id =
            fixture["validRecordSamples"]["android_qa_observation"].clone();
        legacy_bad_step_id["transitions"][0]["stepId"] = json!("Tap login");
        legacy_bad_step_id["transitions"][0]["actionSent"] = json!(true);
        legacy_bad_step_id["transitions"][0]["verificationMatched"] = json!(false);
        legacy_bad_step_id["verdict"]["status"] = json!("observed_valid");
        assert_eq!(
            parse_stored_qa_evidence_record(&legacy_bad_step_id, None)
                .verdict
                .status,
            QaVerdictStatus::UnverifiedSource
        );

        let mut static_bad_case = fixture["validSubmitSamples"]["static_preflight"].clone();
        static_bad_case["staticPreflight"]["expectedPlatform"] = json!("iOS");
        static_bad_case["staticPreflight"]["actualPlatform"] = json!("android");
        assert!(parse_qa_evidence_submission(static_bad_case).is_err());

        let mut android_too_many = fixture["validSubmitSamples"]["android_qa_observation"].clone();
        let step = android_too_many["transitions"][0].clone();
        android_too_many["transitions"] = Value::Array(
            (0..=MAX_QA_TRANSITIONS_PER_RECORD)
                .map(|_| step.clone())
                .collect(),
        );
        assert!(parse_qa_evidence_submission(android_too_many).is_err());

        let mut android_ios_build = fixture["validSubmitSamples"]["android_qa_observation"].clone();
        android_ios_build["build"]["platform"] = json!("ios");
        assert_eq!(
            eval_submit_status(android_ios_build),
            Some(QaVerdictStatus::BuildUnverified)
        );

        let mut release_unknown_platform = fixture["validSubmitSamples"]["release_build"].clone();
        release_unknown_platform["build"]["platform"] = json!("unknown");
        assert_eq!(
            eval_submit_status(release_unknown_platform),
            Some(QaVerdictStatus::BuildUnverified)
        );

        let mut android_partial_serial =
            fixture["validSubmitSamples"]["android_qa_observation"].clone();
        android_partial_serial["transitions"][0]["candidateSerialHash"] = Value::Null;
        assert_eq!(
            eval_submit_status(android_partial_serial),
            Some(QaVerdictStatus::NotComparable)
        );

        let mut android_partial_viewport =
            fixture["validSubmitSamples"]["android_qa_observation"].clone();
        android_partial_viewport["transitions"][0]["candidateViewport"] = Value::Null;
        assert_eq!(
            eval_submit_status(android_partial_viewport),
            Some(QaVerdictStatus::NotComparable)
        );

        let mut raw_serial_req = fixture["validSubmitSamples"]["android_qa_observation"].clone();
        raw_serial_req["device"]["deviceSerialHash"] = Value::Null;
        raw_serial_req["rawDeviceSerial"] = json!("SERIAL-12345");
        let parsed_req =
            parse_qa_evidence_submission(raw_serial_req).expect("rawDeviceSerial accepted");
        let rec = build_stored_record_from_submission(
            parsed_req,
            "qa-serial-1",
            "desktop_owner:local-human",
            VALID_TS,
        )
        .expect("build");
        let rec_val = serde_json::to_value(&rec).expect("json");
        assert!(rec_val.get("rawDeviceSerial").is_none());
        assert_eq!(
            rec_val["device"]["deviceSerialHash"],
            af_desk_db::write::sha256_lower_hex(b"SERIAL-12345")
        );

        let mut legacy_row = json!({
            "evidenceId": "../bad/id",
            "layer": "static_preflight",
            "unknownSecret": "must-not-leak",
            "rawDeviceSerial": "must-not-leak",
            "verdict": { "status": "observed_valid" }
        });
        let legacy_parsed = parse_stored_qa_evidence_record(&legacy_row, None);
        assert_eq!(
            legacy_parsed.verdict.status,
            QaVerdictStatus::UnverifiedSource
        );
        assert!(!legacy_parsed.verdict.reasons.is_empty());
        assert!(is_legacy_evidence_alias(legacy_parsed.evidence_id.as_str()));
        assert!(!is_canonical_evidence_id("../bad/id"));
        assert_eq!(
            legacy_parsed.evidence_id.as_str(),
            legacy_evidence_alias("../bad/id")
        );
        let legacy_json = serde_json::to_value(&legacy_parsed).expect("serialize legacy");
        assert!(legacy_json.get("unknownSecret").is_none());
        assert!(legacy_json.get("rawDeviceSerial").is_none());
        assert_non_approval_flags_false(&legacy_json);

        legacy_row["evidenceId"] = json!("qa-manual-superseded");
        let list = build_qa_evidence_list_response(
            &[
                fixture["validRecordSamples"]["manual_verification"].clone(),
                legacy_row,
            ],
            &parse_qa_evidence_list_raw_query(Some(&format!(
                "currentBuildSha={}&currentDeclarationVersion=2026-12",
                "f".repeat(40)
            )))
            .expect("query"),
        );
        assert_eq!(list.counts_by_layer.manual_verification, 1);
        assert_eq!(list.counts_by_layer.static_preflight, 1);
        assert_eq!(
            list.records[0].verdict.status,
            QaVerdictStatus::SupersededPreviousBuild
        );
        assert_eq!(
            list.records[1].verdict.status,
            QaVerdictStatus::UnverifiedSource
        );

        let mut manual_null = fixture["validRecordSamples"]["manual_verification"].clone();
        manual_null["manualVerification"] = Value::Null;
        assert_eq!(
            parse_stored_qa_evidence_record(&manual_null, None)
                .verdict
                .status,
            QaVerdictStatus::UnverifiedSource
        );
        assert_eq!(
            parse_stored_qa_evidence_record(
                &manual_null,
                Some(
                    &parse_qa_evidence_list_raw_query(Some(&format!("currentBuildSha={SHA40}")))
                        .expect("query")
                ),
            )
            .verdict
            .status,
            QaVerdictStatus::UnverifiedSource
        );

        assert!(
            parse_qa_evidence_list_raw_query(Some("layer=release_build&layer=static_preflight"))
                .is_err()
        );
        assert!(parse_qa_evidence_list_raw_query(Some("layer=")).is_err());
        assert!(parse_qa_evidence_list_raw_query(Some("unknown=1")).is_err());
        assert!(
            parse_qa_evidence_list_raw_query(Some(&format!(
                "layer=static_preflight&currentBuildSha={SHA40}"
            )))
            .is_ok_and(|q| q.layer == Some(QaEvidenceLayer::StaticPreflight))
        );
        assert!(
            parse_qa_evidence_list_raw_query(Some(&format!(
                "currentBuildSha={}",
                SHA64.to_ascii_uppercase()
            )))
            .is_err()
        );
    }

    #[test]
    fn observed_valid_is_only_returned_when_explicit_conditions_hold() {
        let fixture = load_shared_fixture();
        let mut bad_transition = fixture["validSubmitSamples"]["android_qa_observation"].clone();
        bad_transition["transitions"][0]["conditionPreexistingTrue"] = json!(true);
        assert_eq!(
            eval_submit_status(bad_transition),
            Some(QaVerdictStatus::TransitionUnconfirmed)
        );

        let mut no_action = fixture["validSubmitSamples"]["android_qa_observation"].clone();
        no_action["transitions"][0]["actionSent"] = json!(false);
        assert_eq!(
            eval_submit_status(no_action),
            Some(QaVerdictStatus::TransitionUnconfirmed)
        );

        let mut bad_ui = fixture["validSubmitSamples"]["android_qa_observation"].clone();
        bad_ui["transitions"][0]["uiNodesAvailable"] = json!(false);
        assert_eq!(
            eval_submit_status(bad_ui),
            Some(QaVerdictStatus::HumanPlayRequired)
        );

        let mut bad_device = fixture["validSubmitSamples"]["android_qa_observation"].clone();
        bad_device["device"]["dedicatedTestDevice"] = json!(false);
        assert_eq!(
            eval_submit_status(bad_device),
            Some(QaVerdictStatus::DevicePolicyRejected)
        );

        let mut bad_triage = fixture["validSubmitSamples"]["android_qa_observation"].clone();
        bad_triage["triage"]["accessStatus"] = json!("ambiguous_multiple_builds");
        assert_eq!(
            eval_submit_status(bad_triage),
            Some(QaVerdictStatus::BuildUnverified)
        );

        let mut bad_store = fixture["validSubmitSamples"]["store_decision"].clone();
        bad_store["storeDecision"]["officialNoticeRef"] = Value::Null;
        assert_eq!(
            eval_submit_status(bad_store),
            Some(QaVerdictStatus::UserReportedUnverified)
        );

        let mut bad_manual = fixture["validSubmitSamples"]["manual_verification"].clone();
        bad_manual["manualVerification"]["webUrl"] = Value::Null;
        assert_eq!(
            eval_submit_status(bad_manual),
            Some(QaVerdictStatus::UnverifiedSource)
        );

        let mut bad_release = fixture["validSubmitSamples"]["release_build"].clone();
        bad_release["build"]["buildVariant"] = json!("debug");
        assert_eq!(
            eval_submit_status(bad_release),
            Some(QaVerdictStatus::BuildUnverified)
        );
    }
}
