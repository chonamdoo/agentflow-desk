use af_desk_db::write::{new_uuid, sha256_lower_hex};
use af_redact::inspect_text_clean;
use chrono::{DateTime, SecondsFormat, Utc};
use serde::de::{DeserializeOwned, Deserializer, Error as _};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use url::{Url, form_urlencoded};

pub(crate) const MAX_QA_ARTIFACTS_PER_RECORD: usize = 32;
const MAX_QA_TRANSITIONS_PER_RECORD: usize = 64;
const MAX_QA_VERDICT_REASONS: usize = 32;
const MAX_PLAY_VERSION_CODES: usize = 32;
const MAX_QA_ARTIFACT_SIZE_BYTES: u64 = 250 * 1024 * 1024;
const JS_MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;
const LEGACY_EVIDENCE_ID_PREFIX: &str = "qa-legacy-";
const PASSWORD_LABELS: [&str; 8] = [
    "비밀번호",
    "비번",
    "암호",
    "password",
    "passwd",
    "pwd",
    "passphrase",
    "passcode",
];
const SPECIFIC_REJECTION_CODES: [&str; 2] = ["invalid_path", "artifact_unverified"];

macro_rules! checked_text {
    ($($name:ident: $is_valid:expr, $message:literal;)+) => {$(
        #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(try_from = "String")]
        pub(crate) struct $name(String);

        impl TryFrom<String> for $name {
            type Error = &'static str;

            fn try_from(raw: String) -> Result<Self, Self::Error> {
                if $is_valid(&raw) { Ok(Self(raw)) } else { Err($message) }
            }
        }
    )+};
}

checked_text! {
    SegmentId: is_safe_segment_id, "invalid segment identifier";
    EvidenceId: is_canonical_evidence_id, "invalid evidenceId";
    PackageName: is_package_name, "invalid packageName";
    GitSha40: |raw: &str| is_lower_hex(raw, 40), "expected 40-char lowercase hex git SHA";
    Sha256Hex: |raw: &str| is_lower_hex(raw, 64), "expected 64-char lowercase hex SHA-256";
    Viewport: is_viewport, "invalid viewport";
    IsoUtcTimestamp: is_iso_utc_timestamp, "expected ISO-8601 UTC timestamp ending in Z";
    HttpUrl: is_http_url, "expected http or https URL without account details, password, key or token";
    EvidencePath: is_safe_relative_evidence_path, "invalid_path: unsafe relative QA evidence path";
}

impl EvidencePath {
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

impl Sha256Hex {
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub(crate) struct SafeText<const MAX: usize>(String);

impl<const MAX: usize> TryFrom<String> for SafeText<MAX> {
    type Error = &'static str;

    fn try_from(raw: String) -> Result<Self, Self::Error> {
        if is_safe_trimmed_text(&raw, MAX) {
            Ok(Self(raw))
        } else {
            Err("expected trimmed text within the length limit, without control characters")
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String")]
struct NoteText<const MAX: usize>(SafeText<MAX>);

impl<const MAX: usize> TryFrom<String> for NoteText<MAX> {
    type Error = &'static str;

    fn try_from(raw: String) -> Result<Self, Self::Error> {
        if holds_credential(&raw) {
            return Err("text must not contain a password, key or token");
        }
        SafeText::try_from(raw).map(Self)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u64")]
pub(crate) struct BoundedInt<const MIN: u64, const MAX: u64>(u64);

impl<const MIN: u64, const MAX: u64> BoundedInt<MIN, MAX> {
    pub(crate) fn get(self) -> u64 {
        self.0
    }
}

impl<const MIN: u64, const MAX: u64> TryFrom<u64> for BoundedInt<MIN, MAX> {
    type Error = &'static str;

    fn try_from(raw: u64) -> Result<Self, Self::Error> {
        if (MIN..=MAX).contains(&raw) {
            Ok(Self(raw))
        } else {
            Err("integer out of range")
        }
    }
}

type Count = BoundedInt<0, JS_MAX_SAFE_INTEGER>;
type PositiveInt = BoundedInt<1, JS_MAX_SAFE_INTEGER>;
type ScreenPx = BoundedInt<1, 16_384>;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "f64")]
pub(crate) struct FloatFromOneTo<const MAX: u32>(f64);

impl<const MAX: u32> TryFrom<f64> for FloatFromOneTo<MAX> {
    type Error = &'static str;

    fn try_from(raw: f64) -> Result<Self, Self::Error> {
        if (1.0..=f64::from(MAX)).contains(&raw) {
            Ok(Self(raw))
        } else {
            Err("number out of range")
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "bool")]
pub(crate) struct BoolLiteral<const VALUE: bool>(bool);

impl<const VALUE: bool> TryFrom<bool> for BoolLiteral<VALUE> {
    type Error = &'static str;

    fn try_from(raw: bool) -> Result<Self, Self::Error> {
        if raw == VALUE {
            Ok(Self(raw))
        } else {
            Err("boolean does not match the required literal")
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Vec<T>")]
pub(crate) struct BoundedVec<T, const MAX: usize>(Vec<T>);

impl<T, const MAX: usize> BoundedVec<T, MAX> {
    fn empty() -> Self {
        Self(Vec::new())
    }

    pub(crate) fn as_slice(&self) -> &[T] {
        &self.0
    }
}

impl<T, const MAX: usize> TryFrom<Vec<T>> for BoundedVec<T, MAX> {
    type Error = &'static str;

    fn try_from(raw: Vec<T>) -> Result<Self, Self::Error> {
        if raw.len() <= MAX {
            Ok(Self(raw))
        } else {
            Err("array exceeds the maximum length")
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct RequiredNullable<T>(Option<T>);

impl<'de, T: DeserializeOwned> Deserialize<'de> for RequiredNullable<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        serde_json::from_value(Value::deserialize(deserializer)?)
            .map(Self)
            .map_err(D::Error::custom)
    }
}

fn present_not_null<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

macro_rules! wire_enum {
    ($($name:ident { $($variant:ident),+ $(,)? })+) => {$(
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub(crate) enum $name { $($variant),+ }
    )+};
}

wire_enum! {
    QaEvidenceLayer {
        ReleaseBuild, AndroidQaObservation, StaticPreflight, ManualVerification, StoreDecision,
    }
    QaHostCli { Codex, Claude, ManualExternal, AgyStandaloneManual }
    QaPlatformKind { Android, Ios, Web, Unknown }
    QaBuildVariant { Debug, Release, InternalTest, Unknown }
    QaDeviceResetStatus { NotApplicable, PendingHumanReset, ResetConfirmed }
    QaArtifactKind {
        MoruScreenshotJpeg, MoruRecordFramesPngStrip, MoruUiHierarchyJson, MoruPerfGfxinfoJson,
        MoruBaselineCompareJson, StaticGuardSummaryJson, PlaySentryTriageJson, ManualChecklistNote,
    }
    QaTriageAccessStatus {
        Matched, AmbiguousMultipleBuilds, Unmatched, Unauthorized, Unavailable,
    }
    QaInvocationMode { StandaloneGuard, Hook, ReleaseAudit, FleetSweep, Other }
    QaExpectedPlatform { Android, Ios, Both }
    QaActualPlatform { Android, Ios, Both, WebOnly, Unknown }
    QaManualCheckKind {
        InAppAccountDeletion, PlayExternalWebDeletion, DataCollectionDisclosureMatch,
        ReviewerFeatureAccess,
    }
    QaStoreKind { GooglePlay, AppleAppStore }
    QaStoreDecisionKind { Approved, Rejected, InReview, Pending, Unknown }
    QaStoreAttribution { OfficialNoticeVerified, UserReportedUnverified }
    QaVerdictStatus {
        ObservedValid, TransitionUnconfirmed, NotComparable, BuildUnverified, BlockedOrIncomplete,
        HumanPlayRequired, SupersededPreviousBuild, DevicePolicyRejected, UnverifiedSource,
        UserReportedUnverified,
    }
}

pub(crate) fn wire_name(value: &impl Serialize) -> String {
    match serde_json::to_value(value) {
        Ok(Value::String(name)) => name,
        _ => "unknown".to_string(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum SchemaVersion {
    #[serde(rename = "mobile-qa-evidence/1")]
    V1,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum QaArtifactMimeType {
    #[serde(rename = "image/png")]
    Png,
    #[serde(rename = "image/jpeg")]
    Jpeg,
    #[serde(rename = "image/webp")]
    Webp,
    #[serde(rename = "application/json")]
    Json,
    #[serde(rename = "text/plain")]
    Text,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct QaBuildIdentity {
    platform: QaPlatformKind,
    package_name: PackageName,
    source_commit_sha: RequiredNullable<GitSha40>,
    artifact_sha256: RequiredNullable<Sha256Hex>,
    version_code: RequiredNullable<PositiveInt>,
    version_name: RequiredNullable<SafeText<64>>,
    build_variant: QaBuildVariant,
    producer: RequiredNullable<SafeText<128>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct QaDeviceContext {
    device_alias: SafeText<96>,
    device_serial_hash: RequiredNullable<Sha256Hex>,
    dedicated_test_device: bool,
    dedicated_test_account: bool,
    notifications_disabled: bool,
    pre_capture_consent_recorded: bool,
    screen_width_px: RequiredNullable<ScreenPx>,
    screen_height_px: RequiredNullable<ScreenPx>,
    reset_after_run_status: QaDeviceResetStatus,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", try_from = "UncheckedArtifactRef")]
pub(crate) struct QaArtifactRef {
    artifact_id: SegmentId,
    kind: QaArtifactKind,
    pub(crate) relative_path: EvidencePath,
    mime_type: QaArtifactMimeType,
    pub(crate) sha256: Sha256Hex,
    pub(crate) size_bytes: BoundedInt<0, MAX_QA_ARTIFACT_SIZE_BYTES>,
    captured_at: IsoUtcTimestamp,
    human_export_approved: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    frame_count: Option<BoundedInt<1, 16>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    duration_sec: Option<FloatFromOneTo<10>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fps: Option<FloatFromOneTo<4>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UncheckedArtifactRef {
    artifact_id: SegmentId,
    kind: QaArtifactKind,
    relative_path: EvidencePath,
    mime_type: QaArtifactMimeType,
    sha256: Option<Value>,
    size_bytes: BoundedInt<0, MAX_QA_ARTIFACT_SIZE_BYTES>,
    captured_at: IsoUtcTimestamp,
    human_export_approved: bool,
    #[serde(default, deserialize_with = "present_not_null")]
    frame_count: Option<BoundedInt<1, 16>>,
    #[serde(default, deserialize_with = "present_not_null")]
    duration_sec: Option<FloatFromOneTo<10>>,
    #[serde(default, deserialize_with = "present_not_null")]
    fps: Option<FloatFromOneTo<4>>,
}

impl TryFrom<UncheckedArtifactRef> for QaArtifactRef {
    type Error = &'static str;

    fn try_from(raw: UncheckedArtifactRef) -> Result<Self, Self::Error> {
        if !mime_allowed_for_kind(raw.kind, raw.mime_type) {
            return Err("MIME type is not allowed for this artifact kind");
        }
        if !extension_matches_mime(raw.relative_path.as_str(), raw.mime_type) {
            return Err("invalid_path: file extension does not match the MIME type");
        }
        let sha256 = raw
            .sha256
            .and_then(|value| serde_json::from_value(value).ok())
            .ok_or("artifact_unverified: artifact SHA-256 must be 64 lowercase hex characters")?;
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
struct QaActionTransition {
    step_id: SegmentId,
    action_sent: bool,
    condition_preexisting_true: bool,
    verification_matched: bool,
    observed_behavior_confirmed: bool,
    ui_nodes_available: bool,
    baseline_present: bool,
    baseline_serial_hash: RequiredNullable<Sha256Hex>,
    candidate_serial_hash: RequiredNullable<Sha256Hex>,
    baseline_viewport: RequiredNullable<Viewport>,
    candidate_viewport: RequiredNullable<Viewport>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present_not_null"
    )]
    note: Option<NoteText<280>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct QaTriageCorrelation {
    play_track: RequiredNullable<SafeText<64>>,
    play_release_status: RequiredNullable<SafeText<64>>,
    play_version_codes: BoundedVec<PositiveInt, MAX_PLAY_VERSION_CODES>,
    sentry_release: RequiredNullable<NoteText<160>>,
    sentry_overridden_name: bool,
    access_status: QaTriageAccessStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct QaStaticPreflightSummary {
    tool_name: SafeText<96>,
    tool_version: SafeText<64>,
    invocation_mode: QaInvocationMode,
    app_dir_id: SafeText<128>,
    expected_platform: QaExpectedPlatform,
    actual_platform: QaActualPlatform,
    exit_code: u8,
    blocking_count: Count,
    high_severity_remaining: Count,
    unchecked_count: Count,
    exception_count: Count,
    coverage_complete: bool,
    executed_at: IsoUtcTimestamp,
    exclude_from_model_memory_and_rag: BoolLiteral<true>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct QaManualVerificationItem {
    check_kind: QaManualCheckKind,
    checked_at: IsoUtcTimestamp,
    target_build_sha: RequiredNullable<GitSha40>,
    target_build_artifact_sha256: RequiredNullable<Sha256Hex>,
    declaration_version: RequiredNullable<SafeText<64>>,
    device_alias: RequiredNullable<SafeText<96>>,
    web_url: RequiredNullable<HttpUrl>,
    verified_by_human: bool,
    summary: NoteText<400>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct QaStoreDecisionRecord {
    store: QaStoreKind,
    track: SafeText<64>,
    decision: QaStoreDecisionKind,
    official_notice_ref: RequiredNullable<NoteText<160>>,
    notice_date: RequiredNullable<IsoUtcTimestamp>,
    attribution: QaStoreAttribution,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct QaComputedVerdict {
    status: QaVerdictStatus,
    reasons: BoundedVec<SafeText<200>, MAX_QA_VERDICT_REASONS>,
    blocking_and_incomplete_coexist: bool,
    is_store_approval: BoolLiteral<false>,
    is_af_run_done: BoolLiteral<false>,
    is_m6_observe_gate: BoolLiteral<false>,
}

fn contract_default_handoff() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct QaEvidenceSubmitRequest {
    project_id: SegmentId,
    run_id: Option<SegmentId>,
    layer: QaEvidenceLayer,
    host_cli: QaHostCli,
    #[serde(default = "contract_default_handoff")]
    external_manual_handoff: bool,
    build: QaBuildIdentity,
    device: Option<QaDeviceContext>,
    #[serde(default, deserialize_with = "present_not_null")]
    raw_device_serial: Option<SafeText<128>>,
    triage: Option<QaTriageCorrelation>,
    #[serde(default = "BoundedVec::empty")]
    transitions: BoundedVec<QaActionTransition, MAX_QA_TRANSITIONS_PER_RECORD>,
    static_preflight: Option<QaStaticPreflightSummary>,
    manual_verification: Option<QaManualVerificationItem>,
    store_decision: Option<QaStoreDecisionRecord>,
    #[serde(default = "BoundedVec::empty")]
    pub(crate) artifacts: BoundedVec<QaArtifactRef, MAX_QA_ARTIFACTS_PER_RECORD>,
    unverified_scope_note: Option<NoteText<400>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct QaEvidenceRecord {
    schema: SchemaVersion,
    evidence_id: EvidenceId,
    project_id: SegmentId,
    run_id: RequiredNullable<SegmentId>,
    layer: QaEvidenceLayer,
    host_cli: QaHostCli,
    external_manual_handoff: bool,
    submitted_by: SafeText<96>,
    submitted_at: IsoUtcTimestamp,
    build: QaBuildIdentity,
    device: RequiredNullable<QaDeviceContext>,
    triage: RequiredNullable<QaTriageCorrelation>,
    transitions: BoundedVec<QaActionTransition, MAX_QA_TRANSITIONS_PER_RECORD>,
    static_preflight: RequiredNullable<QaStaticPreflightSummary>,
    manual_verification: RequiredNullable<QaManualVerificationItem>,
    store_decision: RequiredNullable<QaStoreDecisionRecord>,
    artifacts: BoundedVec<QaArtifactRef, MAX_QA_ARTIFACTS_PER_RECORD>,
    unverified_scope_note: RequiredNullable<NoteText<400>>,
    verdict: QaComputedVerdict,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct QaEvidenceListQuery {
    pub(crate) project_id: Option<SegmentId>,
    pub(crate) run_id: Option<SegmentId>,
    pub(crate) layer: Option<QaEvidenceLayer>,
    current_build_sha: Option<GitSha40>,
    current_declaration_version: Option<SafeText<64>>,
}

impl SegmentId {
    pub(crate) fn into_string(self) -> String {
        self.0
    }
}

#[derive(Debug, Default, Serialize)]
struct QaCountsByLayer {
    release_build: usize,
    android_qa_observation: usize,
    static_preflight: usize,
    manual_verification: usize,
    store_decision: usize,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct QaEvidenceListResponse {
    schema: SchemaVersion,
    generated_at: IsoUtcTimestamp,
    records: Vec<QaEvidenceRecord>,
    counts_by_layer: QaCountsByLayer,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct SubmitRejection {
    pub(crate) code: &'static str,
    pub(crate) message: String,
}

impl SubmitRejection {
    fn from_message(message: &str) -> Self {
        for code in SPECIFIC_REJECTION_CODES {
            if let Some(detail) = message
                .strip_prefix(code)
                .and_then(|rest| rest.strip_prefix(": "))
            {
                return Self {
                    code,
                    message: detail.to_string(),
                };
            }
        }
        Self {
            code: "invalid_request",
            message: message.to_string(),
        }
    }
}

mod verdict {
    use super::{
        BoolLiteral, BoundedVec, MAX_QA_VERDICT_REASONS, QaActionTransition, QaActualPlatform,
        QaBuildIdentity, QaBuildVariant, QaComputedVerdict, QaDeviceContext, QaEvidenceLayer,
        QaEvidenceListQuery, QaEvidenceRecord, QaExpectedPlatform, QaInvocationMode,
        QaManualCheckKind, QaManualVerificationItem, QaPlatformKind, QaStaticPreflightSummary,
        QaStoreAttribution, QaStoreDecisionKind, QaStoreDecisionRecord, QaTriageAccessStatus,
        QaTriageCorrelation, QaVerdictStatus, SafeText, wire_name,
    };

    struct Refusal {
        status: QaVerdictStatus,
        reasons: Vec<String>,
        blocking_and_incomplete_coexist: bool,
    }

    type Outcome = Result<String, Refusal>;

    fn refuse(status: QaVerdictStatus, reason: impl Into<String>) -> Outcome {
        refuse_all(status, vec![reason.into()])
    }

    fn refuse_all(status: QaVerdictStatus, reasons: Vec<String>) -> Outcome {
        Err(Refusal {
            status,
            reasons,
            blocking_and_incomplete_coexist: false,
        })
    }

    fn computed(
        status: QaVerdictStatus,
        reasons: Vec<String>,
        blocking_and_incomplete_coexist: bool,
    ) -> QaComputedVerdict {
        let reasons = reasons
            .into_iter()
            .take(MAX_QA_VERDICT_REASONS)
            .map(SafeText)
            .collect();
        QaComputedVerdict {
            status,
            reasons: BoundedVec(reasons),
            blocking_and_incomplete_coexist,
            is_store_approval: BoolLiteral(false),
            is_af_run_done: BoolLiteral(false),
            is_m6_observe_gate: BoolLiteral(false),
        }
    }

    pub(super) fn not_evaluated(reasons: Vec<String>) -> QaComputedVerdict {
        computed(QaVerdictStatus::UnverifiedSource, reasons, false)
    }

    pub(super) fn evaluate(
        record: &QaEvidenceRecord,
        query: &QaEvidenceListQuery,
    ) -> QaComputedVerdict {
        let QaEvidenceRecord {
            schema: _,
            evidence_id: _,
            project_id: _,
            run_id: _,
            layer,
            host_cli: _,
            external_manual_handoff: _,
            submitted_by: _,
            submitted_at: _,
            build,
            device,
            triage,
            transitions,
            static_preflight,
            manual_verification,
            store_decision,
            artifacts: _,
            unverified_scope_note: _,
            verdict: _,
        } = record;
        let outcome = match layer {
            QaEvidenceLayer::ReleaseBuild => release_build(build),
            QaEvidenceLayer::AndroidQaObservation => android_qa_observation(
                build,
                device.0.as_ref(),
                triage.0.as_ref(),
                transitions.as_slice(),
            ),
            QaEvidenceLayer::StaticPreflight => {
                static_preflight_scan(build, static_preflight.0.as_ref())
            }
            QaEvidenceLayer::ManualVerification => {
                manual_check(build, manual_verification.0.as_ref(), query)
            }
            QaEvidenceLayer::StoreDecision => store_notice(store_decision.0.as_ref()),
        };
        match outcome {
            Ok(reason) => computed(QaVerdictStatus::ObservedValid, vec![reason], false),
            Err(refusal) => computed(
                refusal.status,
                refusal.reasons,
                refusal.blocking_and_incomplete_coexist,
            ),
        }
    }

    fn release_build(build: &QaBuildIdentity) -> Outcome {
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
        if source_commit_sha.0.is_none() {
            reasons.push("Missing source commit SHA".to_string());
        }
        if artifact_sha256.0.is_none() {
            reasons.push("Missing release artifact SHA-256 digest".to_string());
        }
        if version_code.0.is_none() {
            reasons.push("Missing versionCode".to_string());
        }
        if !matches!(
            build_variant,
            QaBuildVariant::Release | QaBuildVariant::InternalTest
        ) {
            reasons
                .push("Debug or unknown build cannot serve as release build evidence".to_string());
        }
        if !reasons.is_empty() {
            return refuse_all(QaVerdictStatus::BuildUnverified, reasons);
        }
        Ok("Release build identity recorded (not store approval)".to_string())
    }

    fn android_qa_observation(
        build: &QaBuildIdentity,
        device: Option<&QaDeviceContext>,
        triage: Option<&QaTriageCorrelation>,
        transitions: &[QaActionTransition],
    ) -> Outcome {
        let Some(device) = device else {
            return refuse(
                QaVerdictStatus::DevicePolicyRejected,
                "Missing test device context",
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
        } = device;
        let mut reasons = Vec::new();
        if !dedicated_test_device {
            reasons
                .push("Personal or non-dedicated device is rejected for QA evidence".to_string());
        }
        if !dedicated_test_account {
            reasons.push("Dedicated test account is required".to_string());
        }
        if !pre_capture_consent_recorded {
            reasons.push(
                "Pre-capture consent for screen transmission to host model is missing".to_string(),
            );
        }
        if !reasons.is_empty() {
            return refuse_all(QaVerdictStatus::DevicePolicyRejected, reasons);
        }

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
            return refuse(
                QaVerdictStatus::BuildUnverified,
                "Android QA observation requires an android build",
            );
        }
        if source_commit_sha.0.is_none() {
            return refuse(
                QaVerdictStatus::BuildUnverified,
                "Installed build cannot be matched to a verified source commit SHA",
            );
        }
        if let Some(triage) = triage {
            let QaTriageCorrelation {
                play_track: _,
                play_release_status: _,
                play_version_codes: _,
                sentry_release: _,
                sentry_overridden_name: _,
                access_status,
            } = triage;
            if *access_status != QaTriageAccessStatus::Matched {
                return refuse(
                    QaVerdictStatus::BuildUnverified,
                    format!("Triage correlation status is {}", wire_name(access_status)),
                );
            }
        }

        let mut human_play_required = false;
        let mut unconfirmed = Vec::new();
        for step in transitions {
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
            let step_id = &step_id.0;
            if !baseline_present {
                return refuse(
                    QaVerdictStatus::NotComparable,
                    format!("Step {step_id}: baseline missing or lost after restart"),
                );
            }
            if baseline_serial_hash != candidate_serial_hash {
                return refuse(
                    QaVerdictStatus::NotComparable,
                    format!("Step {step_id}: baseline and candidate device serial do not match"),
                );
            }
            if baseline_viewport != candidate_viewport {
                return refuse(
                    QaVerdictStatus::NotComparable,
                    format!(
                        "Step {step_id}: baseline and candidate screen resolution do not match"
                    ),
                );
            }
            human_play_required |= !ui_nodes_available;
            if *condition_preexisting_true {
                unconfirmed.push(format!(
                    "Step {step_id}: condition was already true before the action"
                ));
            } else if !action_sent {
                unconfirmed.push(format!("Step {step_id}: no action was sent"));
            } else if !verification_matched || !observed_behavior_confirmed {
                unconfirmed.push(format!(
                    "Step {step_id}: action sent without confirmed matching transition"
                ));
            }
        }
        if human_play_required {
            return refuse(
                QaVerdictStatus::HumanPlayRequired,
                "UI hierarchy lacks meaningful nodes for game canvas; human play verification required",
            );
        }
        if !unconfirmed.is_empty() {
            return refuse_all(QaVerdictStatus::TransitionUnconfirmed, unconfirmed);
        }
        Ok("Device QA observation recorded (external observation only; not af run.done or M6 observe gate)".to_string())
    }

    fn static_preflight_scan(
        build: &QaBuildIdentity,
        scan: Option<&QaStaticPreflightSummary>,
    ) -> Outcome {
        let Some(scan) = scan else {
            return refuse(
                QaVerdictStatus::UnverifiedSource,
                "Missing static preflight summary",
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
        if *invocation_mode != QaInvocationMode::StandaloneGuard {
            return refuse(
                QaVerdictStatus::UnverifiedSource,
                format!(
                    "Invocation mode {} does not match standalone guard contract",
                    wire_name(invocation_mode)
                ),
            );
        }
        let mut reasons = Vec::new();
        let scan_covers_target = matches!(
            (expected_platform, actual_platform),
            (_, QaActualPlatform::Both)
                | (QaExpectedPlatform::Android, QaActualPlatform::Android)
                | (QaExpectedPlatform::Ios, QaActualPlatform::Ios)
        );
        if !scan_covers_target {
            reasons.push(format!(
                "Platform mismatch: expected {}, scanned {}",
                wire_name(expected_platform),
                wire_name(actual_platform)
            ));
        }
        let blocking = blocking_count.get() > 0 || *exit_code == 2;
        let incomplete = !coverage_complete || unchecked_count.get() > 0 || *exit_code == 1;
        if blocking {
            reasons.push(format!("Blocking issues found ({})", blocking_count.get()));
        }
        if incomplete {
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
        if *exit_code > 2 {
            reasons.push(format!("Unexpected exit code ({exit_code})"));
        }
        if !reasons.is_empty() {
            return Err(Refusal {
                status: QaVerdictStatus::BlockedOrIncomplete,
                reasons,
                blocking_and_incomplete_coexist: blocking && incomplete,
            });
        }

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
        let build_is_target = matches!(
            (platform, expected_platform),
            (
                QaPlatformKind::Android,
                QaExpectedPlatform::Android | QaExpectedPlatform::Both
            ) | (
                QaPlatformKind::Ios,
                QaExpectedPlatform::Ios | QaExpectedPlatform::Both
            )
        );
        if !build_is_target {
            return refuse(
                QaVerdictStatus::BuildUnverified,
                format!(
                    "Build platform {} is not the scanned target {}",
                    wire_name(platform),
                    wire_name(expected_platform)
                ),
            );
        }
        if source_commit_sha.0.is_none() {
            return refuse(
                QaVerdictStatus::BuildUnverified,
                "Missing source commit SHA",
            );
        }
        Ok("Standalone static preflight clear (not runtime or store approval)".to_string())
    }

    fn same_value<T: PartialEq>(shown: &Option<T>, checked: &Option<T>) -> Option<bool> {
        Some(shown.as_ref()? == checked.as_ref()?)
    }

    fn manual_check(
        build: &QaBuildIdentity,
        manual: Option<&QaManualVerificationItem>,
        query: &QaEvidenceListQuery,
    ) -> Outcome {
        let Some(manual) = manual else {
            return refuse(
                QaVerdictStatus::UnverifiedSource,
                "Missing manual verification payload",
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
        if !verified_by_human {
            return refuse(
                QaVerdictStatus::UnverifiedSource,
                "Manual check is not confirmed by a human",
            );
        }
        let stale_build =
            query.current_build_sha.is_some() && query.current_build_sha != target_build_sha.0;
        let stale_declaration = query.current_declaration_version.is_some()
            && query.current_declaration_version != declaration_version.0;
        if stale_build || stale_declaration {
            return refuse(
                QaVerdictStatus::SupersededPreviousBuild,
                "Manual verification targeted an earlier build or declaration",
            );
        }
        if target_build_sha.0.is_none() && target_build_artifact_sha256.0.is_none() {
            return refuse(
                QaVerdictStatus::BuildUnverified,
                "Manual pass without target build SHA or artifact digest is rejected",
            );
        }
        let compared = [
            same_value(&build.source_commit_sha.0, &target_build_sha.0),
            same_value(&build.artifact_sha256.0, &target_build_artifact_sha256.0),
        ];
        if compared.contains(&Some(false)) {
            return refuse(
                QaVerdictStatus::BuildUnverified,
                "Manual verification checked a different build than the recorded one",
            );
        }
        if !compared.contains(&Some(true)) {
            return refuse(
                QaVerdictStatus::BuildUnverified,
                "Manual verification and the recorded build share no commit SHA or artifact digest",
            );
        }
        if *check_kind == QaManualCheckKind::PlayExternalWebDeletion && web_url.0.is_none() {
            return refuse(
                QaVerdictStatus::UnverifiedSource,
                "Google Play external web deletion check requires a web URL",
            );
        }
        Ok("Human manual verification recorded for target build (not store approval)".to_string())
    }

    fn store_notice(notice: Option<&QaStoreDecisionRecord>) -> Outcome {
        let Some(notice) = notice else {
            return refuse(
                QaVerdictStatus::UserReportedUnverified,
                "Missing store decision payload",
            );
        };
        let QaStoreDecisionRecord {
            store,
            track: _,
            decision,
            official_notice_ref,
            notice_date,
            attribution,
        } = notice;
        if *attribution != QaStoreAttribution::OfficialNoticeVerified
            || official_notice_ref.0.is_none()
            || notice_date.0.is_none()
        {
            return refuse(
                QaVerdictStatus::UserReportedUnverified,
                "Store decision without official notice reference and date is marked user-reported (unverified)",
            );
        }
        if *decision == QaStoreDecisionKind::Unknown {
            return refuse(
                QaVerdictStatus::UserReportedUnverified,
                "Store decision outcome is unknown",
            );
        }
        Ok(format!(
            "External {} notice recorded by human ({})",
            wire_name(store),
            wire_name(decision)
        ))
    }
}

mod legacy_display {
    use super::{
        BoundedVec, DateTime, DeserializeOwned, EvidenceId, IsoUtcTimestamp,
        MAX_QA_ARTIFACTS_PER_RECORD, PackageName, QaBuildIdentity, QaBuildVariant, QaEvidenceLayer,
        QaEvidenceRecord, QaHostCli, QaPlatformKind, RequiredNullable, SafeText, SchemaVersion,
        SegmentId, Value, iso_utc_millis, legacy_evidence_alias, verdict,
    };

    fn field<T: DeserializeOwned>(raw: &Value, key: &str) -> Option<T> {
        raw.get(key)
            .and_then(|value| serde_json::from_value(value.clone()).ok())
    }

    fn submitted_at(raw: &Value) -> IsoUtcTimestamp {
        raw.get("submittedAt")
            .and_then(Value::as_str)
            .and_then(|text| DateTime::parse_from_rfc3339(text).ok())
            .map(|at| iso_utc_millis(at.to_utc()))
            .unwrap_or_else(|| iso_utc_millis(DateTime::UNIX_EPOCH))
    }

    fn evidence_id(raw: &Value) -> EvidenceId {
        field(raw, "evidenceId").unwrap_or_else(|| {
            let stored = raw.get("evidenceId").and_then(Value::as_str);
            EvidenceId(legacy_evidence_alias(stored.unwrap_or_default()))
        })
    }

    pub(super) fn record(raw: &Value) -> QaEvidenceRecord {
        let stored_artifacts = raw.get("artifacts").and_then(Value::as_array);
        let artifacts: Vec<_> = stored_artifacts
            .into_iter()
            .flatten()
            .filter_map(|item| serde_json::from_value(item.clone()).ok())
            .take(MAX_QA_ARTIFACTS_PER_RECORD)
            .collect();
        let hidden = stored_artifacts.map_or(0, Vec::len) - artifacts.len();
        let mut reasons = vec![
            "Stored record does not match the current contract and was not evaluated; missing fields show placeholders"
                .to_string(),
        ];
        if hidden > 0 {
            reasons.push(format!(
                "{hidden} stored artifact(s) not listed because they do not match the contract"
            ));
        }
        QaEvidenceRecord {
            schema: SchemaVersion::V1,
            evidence_id: evidence_id(raw),
            project_id: field(raw, "projectId").unwrap_or_else(|| SegmentId("default".to_string())),
            run_id: RequiredNullable(field(raw, "runId")),
            layer: field(raw, "layer").unwrap_or(QaEvidenceLayer::ReleaseBuild),
            host_cli: field(raw, "hostCli").unwrap_or(QaHostCli::ManualExternal),
            external_manual_handoff: field(raw, "externalManualHandoff").unwrap_or(true),
            submitted_by: field(raw, "submittedBy")
                .unwrap_or_else(|| SafeText("unknown".to_string())),
            submitted_at: submitted_at(raw),
            build: field(raw, "build").unwrap_or_else(|| QaBuildIdentity {
                platform: QaPlatformKind::Unknown,
                package_name: PackageName("app.unknown".to_string()),
                source_commit_sha: RequiredNullable(None),
                artifact_sha256: RequiredNullable(None),
                version_code: RequiredNullable(None),
                version_name: RequiredNullable(None),
                build_variant: QaBuildVariant::Unknown,
                producer: RequiredNullable(None),
            }),
            device: RequiredNullable(None),
            triage: RequiredNullable(None),
            transitions: BoundedVec::empty(),
            static_preflight: RequiredNullable(None),
            manual_verification: RequiredNullable(None),
            store_decision: RequiredNullable(None),
            artifacts: BoundedVec(artifacts),
            unverified_scope_note: RequiredNullable(field(raw, "unverifiedScopeNote")),
            verdict: verdict::not_evaluated(reasons),
        }
    }
}

pub(crate) fn parse_qa_evidence_list_query(
    raw_query: Option<&str>,
) -> Result<QaEvidenceListQuery, String> {
    let mut fields = Map::new();
    for (key, value) in form_urlencoded::parse(raw_query.unwrap_or_default().as_bytes()) {
        if key == "token" {
            continue;
        }
        let value = if value.is_empty() {
            Value::Null
        } else {
            Value::String(value.into_owned())
        };
        if fields.insert(key.to_string(), value).is_some() {
            return Err(format!("Duplicate {key} query parameter"));
        }
    }
    serde_json::from_value(Value::Object(fields)).map_err(|err| err.to_string())
}

pub(crate) fn parse_qa_evidence_submission(
    raw: Value,
) -> Result<QaEvidenceSubmitRequest, SubmitRejection> {
    serde_json::from_value(raw).map_err(|err| SubmitRejection::from_message(&err.to_string()))
}

pub(crate) fn qa_evidence_record_from_submission(
    request: QaEvidenceSubmitRequest,
    submitted_by: &str,
) -> Result<QaEvidenceRecord, SubmitRejection> {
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
    } = request;
    if let (Some(serial), Some(device)) = (raw_device_serial, device.as_mut())
        && device.device_serial_hash.0.is_none()
    {
        let digest = Sha256Hex(sha256_lower_hex(serial.0.as_bytes()));
        device.device_serial_hash = RequiredNullable(Some(digest));
    }
    let mut record = QaEvidenceRecord {
        schema: SchemaVersion::V1,
        evidence_id: EvidenceId(format!("qa-{}", new_uuid())),
        project_id,
        run_id: RequiredNullable(run_id),
        layer,
        host_cli,
        external_manual_handoff,
        submitted_by: SafeText::try_from(submitted_by.to_string())
            .map_err(SubmitRejection::from_message)?,
        submitted_at: iso_utc_millis(Utc::now()),
        build,
        device: RequiredNullable(device),
        triage: RequiredNullable(triage),
        transitions,
        static_preflight: RequiredNullable(static_preflight),
        manual_verification: RequiredNullable(manual_verification),
        store_decision: RequiredNullable(store_decision),
        artifacts,
        unverified_scope_note: RequiredNullable(unverified_scope_note),
        verdict: verdict::not_evaluated(Vec::new()),
    };
    record.verdict = verdict::evaluate(&record, &QaEvidenceListQuery::default());
    Ok(record)
}

pub(crate) fn read_stored_qa_evidence(
    raw: &Value,
    query: &QaEvidenceListQuery,
) -> QaEvidenceRecord {
    match QaEvidenceRecord::deserialize(raw) {
        Ok(mut record) => {
            record.verdict = verdict::evaluate(&record, query);
            record
        }
        Err(_) => legacy_display::record(raw),
    }
}

pub(crate) fn qa_evidence_list_response(
    rows: &[Value],
    query: &QaEvidenceListQuery,
) -> QaEvidenceListResponse {
    let records: Vec<_> = rows
        .iter()
        .map(|raw| read_stored_qa_evidence(raw, query))
        .collect();
    let mut counts = QaCountsByLayer::default();
    for record in &records {
        *match record.layer {
            QaEvidenceLayer::ReleaseBuild => &mut counts.release_build,
            QaEvidenceLayer::AndroidQaObservation => &mut counts.android_qa_observation,
            QaEvidenceLayer::StaticPreflight => &mut counts.static_preflight,
            QaEvidenceLayer::ManualVerification => &mut counts.manual_verification,
            QaEvidenceLayer::StoreDecision => &mut counts.store_decision,
        } += 1;
    }
    QaEvidenceListResponse {
        schema: SchemaVersion::V1,
        generated_at: iso_utc_millis(Utc::now()),
        records,
        counts_by_layer: counts,
    }
}

pub(crate) fn is_legacy_evidence_alias(value: &str) -> bool {
    value
        .strip_prefix(LEGACY_EVIDENCE_ID_PREFIX)
        .is_some_and(|hex| is_lower_hex(hex, 64))
}

pub(crate) fn legacy_evidence_alias(raw_id: &str) -> String {
    format!(
        "{LEGACY_EVIDENCE_ID_PREFIX}{}",
        sha256_lower_hex(raw_id.as_bytes())
    )
}

fn iso_utc_millis(at: DateTime<Utc>) -> IsoUtcTimestamp {
    IsoUtcTimestamp(at.to_rfc3339_opts(SecondsFormat::Millis, true))
}

fn is_canonical_evidence_id(value: &str) -> bool {
    is_safe_segment_id(value) && !value.contains("..") && !is_legacy_evidence_alias(value)
}

fn is_control_or_bidi(c: char) -> bool {
    matches!(
        u32::from(c),
        0..=0x1f
            | 0x7f..=0x9f
            | 0x061c
            | 0x200b..=0x200f
            | 0x2028..=0x202e
            | 0x2060..=0x206f
            | 0xfeff
    )
}

fn is_safe_trimmed_text(value: &str, max_utf16_units: usize) -> bool {
    !value.is_empty()
        && value == value.trim()
        && value.encode_utf16().count() <= max_utf16_units
        && !value.chars().any(is_control_or_bidi)
}

fn is_iso_utc_timestamp(value: &str) -> bool {
    value.is_ascii()
        && matches!(value.len(), 20 | 22..=24)
        && value.as_bytes()[10] == b'T'
        && value.ends_with('Z')
        && !value.starts_with("00")
        && &value[17..19] != "60"
        && DateTime::parse_from_rfc3339(value).is_ok()
}

fn is_safe_segment_id(value: &str) -> bool {
    value.len() <= 128
        && value.starts_with(|c: char| c.is_ascii_alphanumeric())
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._:-".contains(&b))
}

fn is_package_name(value: &str) -> bool {
    value.contains('.')
        && value.starts_with(|c: char| c.is_ascii_alphabetic())
        && value.split('.').all(|segment| {
            !segment.is_empty()
                && segment
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        })
}

fn is_lower_hex(value: &str, len: usize) -> bool {
    value.len() == len
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_viewport(value: &str) -> bool {
    value.split_once('x').is_some_and(|(width, height)| {
        [width, height]
            .iter()
            .all(|side| (2..=5).contains(&side.len()) && side.bytes().all(|b| b.is_ascii_digit()))
    })
}

fn holds_credential(value: &str) -> bool {
    let lowered = value.to_ascii_lowercase();
    let names_a_password = |label: &str| {
        lowered.match_indices(label).any(|(at, _)| {
            lowered[at + label.len()..]
                .trim_start()
                .strip_prefix([':', '=', '：'])
                .is_some_and(|secret| !secret.trim().is_empty())
        })
    };
    inspect_text_clean(value).is_err() || PASSWORD_LABELS.into_iter().any(names_a_password)
}

fn is_http_url(value: &str) -> bool {
    is_safe_trimmed_text(value, 512)
        && !holds_credential(value)
        && Url::parse(value).is_ok_and(|url| {
            matches!(url.scheme(), "http" | "https")
                && url.username().is_empty()
                && url.password().is_none()
        })
}

fn is_windows_reserved_stem(stem: &str) -> bool {
    let lower = stem.to_ascii_lowercase();
    let numbered_device = ["com", "lpt"].iter().any(|prefix| {
        lower.strip_prefix(prefix).is_some_and(|suffix| {
            let mut chars = suffix.chars();
            matches!(
                (chars.next(), chars.next()),
                (Some('1'..='9' | '\u{b9}' | '\u{b2}' | '\u{b3}'), None)
            )
        })
    });
    numbered_device || matches!(lower.as_str(), "con" | "prn" | "aux" | "nul")
}

fn is_ntfs_short_name(stem: &str) -> bool {
    stem.rsplit_once('~')
        .is_some_and(|(_, tail)| !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit()))
}

fn is_safe_relative_evidence_path(path: &str) -> bool {
    is_safe_trimmed_text(path, 256)
        && !path.contains(['\\', ':'])
        && path.split('/').all(|segment| {
            let stem = segment.split('.').next().unwrap_or_default().trim();
            !segment.is_empty()
                && segment == segment.trim()
                && !segment.ends_with('.')
                && ![".agent-flow", ".git"].contains(&segment.to_ascii_lowercase().as_str())
                && !is_windows_reserved_stem(stem)
                && !is_ntfs_short_name(stem)
        })
}

fn mime_allowed_for_kind(kind: QaArtifactKind, mime: QaArtifactMimeType) -> bool {
    use QaArtifactMimeType::{Jpeg, Json, Png, Text, Webp};
    match kind {
        QaArtifactKind::MoruScreenshotJpeg => matches!(mime, Jpeg | Png | Webp),
        QaArtifactKind::MoruRecordFramesPngStrip => mime == Png,
        QaArtifactKind::MoruUiHierarchyJson
        | QaArtifactKind::MoruPerfGfxinfoJson
        | QaArtifactKind::MoruBaselineCompareJson
        | QaArtifactKind::StaticGuardSummaryJson
        | QaArtifactKind::PlaySentryTriageJson => mime == Json,
        QaArtifactKind::ManualChecklistNote => matches!(mime, Text | Json),
    }
}

fn extension_matches_mime(path: &str, mime: QaArtifactMimeType) -> bool {
    let lower = path.to_ascii_lowercase();
    let extensions: &[&str] = match mime {
        QaArtifactMimeType::Png => &[".png"],
        QaArtifactMimeType::Jpeg => &[".jpg", ".jpeg"],
        QaArtifactMimeType::Webp => &[".webp"],
        QaArtifactMimeType::Json => &[".json"],
        QaArtifactMimeType::Text => &[".txt", ".log"],
    };
    extensions
        .iter()
        .any(|extension| lower.ends_with(extension))
}

#[cfg(test)]
mod tests;
