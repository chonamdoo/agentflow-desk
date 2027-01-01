use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use af_core::ledger::{Read as LedgerRead, ReadError};
use af_host::decision::Verdict;
use af_install::kitjson::KitRecord;
use rustix::time::{ClockId, clock_gettime};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::diag_state::StateDiagnosis;
use crate::diag_store::{
    WriteBatchCtx, WriteOutcome, diag_disabled, diag_root, evict_global_on_write_exit,
    stream_name_for_run, write_hook_or_cli_batch,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerdictCategory {
    NormalExcluded,
    Observed,
    ConfirmedHookNotInvoked,
    HostUnobserved,
    SubmittedUncollected,
    CollectionSkipped,
    CollectionRejected,
    RecordLost,
    HookError,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReasonCode {
    PayloadReadFailed,
    UnverifiedInstallation,
    UnsupportedHostAdapter,
    PayloadOversized,
    PayloadNormalizationFailed,
    UnregisteredHost,
    InvalidPayloadJson,
    UnknownEventKind,
    WorldLoadFailed,
    HookSpawnFailed,
    BindAllowedProceedsToRender,
    WrappedLifecycleRefused,
    BindFailedNoSessionId,
    BindFailedReceiptMismatch,
    BindFailedHookIntegrity,
    BindFailedRunNotActive,
    BindFailedRunEnded,
    BindFailedUnallocatedWs,
    BindFailedUnregisteredWs,
    BindFailedSessionCollision,
    BindFailedRunDirOpen,
    BindFailedLockTimeout,
    BindFailedLedgerIo,
    BindFailedLedgerCorrupted,
    BindFailedFreshRunEnded,
    BindFailedTakeoverWithoutWs,
    BindFailedTakeoverTokenMismatch,
    BindFailedTakeoverAlreadyOwned,
    BindFailedTakeoverRequired,
    BindFailedCarriedOwnerCollision,
    BindFailedExistingOwnerLive,
    BindFailedAppendFailed,
    TargetRunLedgerCorrupted,
    TargetRunLedgerIoFailed,
    BindLogReadFailed,
    RunDirOpenFailed,
    SecretReadFailed,
    SpoolReadFailed,
    SpoolOversized,
    ReconstructionUnreproducible,
    RenderHandedStdoutFailed,
    StdoutFlushedSpoolAppendFailed,
    NonPostTool,
    SubagentCall,
    CleanUnboundSession,
    UnboundRunMissing,
    UnboundClaimLost,
    UnboundRunEnded,
    UnboundStaleAttempt,
    UnboundOwnershipLost,
    UnboundWorkspaceDeallocated,
    UnboundRegistrationChanged,
    RunInactiveOrMissing,
    RunEnded,
    StaleAttempt,
    DecisionNotRender,
    NoReservedAttempt,
    AttemptTokenAbsent,
    NoReconstructedBytes,
    NoEmittedRender,
    AlreadyHanded,
    HeldReferenceLine,
    RenderCopyUnrecorded,
    RenderPrepared,
    RenderHanded,
    HookJudged,
    GuardHostWorktreeBlocked,
    GuardHostWorktreeAllowed,
    ProtectedBranchBlocked,
    ProtectedBranchAllowed,
    WorktreeTripwireLeaderChanged,
    WorktreeTripwireAllowed,
    CommentCheckerViolation,
    CommentCheckerAllowed,
    StopGateAllowed,
    StopGateSpecPending,
    StopGateDueRunningNote,
    StopGateDueBlocked,
    StopGateRenderUnhandedBlocked,
    StopGateRenderBlocked,
    StopGateFallbackNoted,
    SessionRenderReinject,
    SessionRenderGenerationOnlyLive,
    SessionRenderNoWrite,
    SessionRenderUnboundNoWrite,
    SessionRenderEarlyGenerationOnly,
    SessionRenderLedgerError,
    SessionRenderSpoolFailed,
    SessionCompactingSpooled,
    SessionCompactingSpoolFailed,
    PromptContextDisabled,
    PromptContextHanded,
    SpoolCommandRunSucceeded,
    SpoolCommandRunSkippedNoWrite,
    SpoolCommandRunFailed,
    SpoolReadSucceeded,
    SpoolReadSkippedNoWrite,
    CommonPreWatermarkSkipped,
    EmptyLineSkipped,
    UnsupportedEventOrChannelSkipped,
    JsonParseError,
    SchemaMismatch,
    CompactingWatermarkSkipped,
    CompactingUnboundOrSecret,
    InvalidCompactTrigger,
    CollectedToLedger,
    GenerationWatermarkSkipped,
    GenerationUnboundOrSecret,
    InvalidGenerationCause,
    GenerationOnlyNoRender,
    MalformedSubmission,
    SubmissionWatermarkSkipped,
    InvalidSha256,
    NoMatchingRenderEmitted,
    InvalidSubmitScope,
    PendingLedgerCollection,
    LedgerAppendFailed,
    HostEvidenceMissingHook,
    NoHostActivity,
    RetentionEvicted,
    IoWriteFailed,
    ParseCorrupted,
    BudgetSaturated,
    LockTimeout,
    StateTransitionDiagnosed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BinaryDigestSource {
    VerifiedKit,
    KitDigestMismatch,
    Measured,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LedgerReadState {
    Loaded,
    NotAttempted,
    IoFailed,
    ParseFailed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LedgerReadErrorCode {
    IoError,
    EmptyLedger,
    BlankLine,
    CorruptJson,
    NonCanonical,
    SchemaAhead,
    NonContiguousSeq,
    PrevHashMismatch,
    HashMismatch,
    UnsupportedSchema,
    WrongRun,
    MissingGenesis,
    OversizedLedger,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerReadError {
    pub code: LedgerReadErrorCode,
    pub line: Option<u64>,
    pub schema_found: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadSource {
    WorldLoaded,
    DirFreshLocked,
    DirReRead,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConsumedBy {
    GuardHostWorktree,
    BindDirect,
    WrappedBind,
    PendingRender,
    WorktreeTripwire,
    SessionRender,
    SessionCompacting,
    StopGate,
    PromptContext,
    SpoolCommandRun,
    SpoolRead,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerSnapshot {
    pub seq: u64,
    pub hash: String,
    pub read_source: ReadSource,
    pub consumed_by: Option<ConsumedBy>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeMeta {
    pub binary_path: Option<String>,
    pub binary_version: String,
    pub binary_sha256: Option<String>,
    pub binary_digest_source: BinaryDigestSource,
    pub host_kind: String,
    pub host_version: Option<String>,
    pub outcome: Option<String>,
    pub exit_code: Option<u8>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetricsMeta {
    pub normal_denominator: u64,
    pub lost_count: u64,
    pub lost_count_unknown: bool,
    pub dropped_count: u64,
    pub dropped_count_unknown: bool,
    pub error_count: u64,
    pub gap_range: Option<[u64; 2]>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EventDraft {
    pub stream: String,
    pub parent_seq: Option<u64>,
    pub parent_stream: Option<String>,
    pub correlation_key: String,
    pub hook_invocation_id: Option<String>,
    pub ts: String,
    pub monotonic_ns: Option<u64>,
    pub run_alias: Option<String>,
    pub task: Option<String>,
    pub attempt: Option<u64>,
    pub invocation: Option<String>,
    pub host_session_id: Option<String>,
    pub session_generation: Option<u64>,
    pub hook_name: String,
    pub event_kind: String,
    pub fact_kind: Option<String>,
    pub spool_line: Option<u64>,
    pub verdict_category: VerdictCategory,
    pub reason_code: ReasonCode,
    pub runtime: RuntimeMeta,
    pub ledger_read_state: LedgerReadState,
    pub ledger_read_error: Option<LedgerReadError>,
    pub ledger_snapshot: Option<LedgerSnapshot>,
    pub state_diagnosis: Option<StateDiagnosis>,
    pub metrics: MetricsMeta,
}

impl EventDraft {
    pub fn to_v1_value(&self) -> Value {
        json!({
            "schema": 1,
            "event_seq": 0,
            "parent_seq": self.parent_seq,
            "parent_stream": self.parent_stream,
            "correlation_key": self.correlation_key,
            "hook_invocation_id": self.hook_invocation_id,
            "ts": self.ts,
            "monotonic_ns": self.monotonic_ns,
            "run_alias": self.run_alias,
            "task": self.task,
            "attempt": self.attempt,
            "invocation": self.invocation,
            "host_session_id": self.host_session_id,
            "session_generation": self.session_generation,
            "hook_name": self.hook_name,
            "event_kind": self.event_kind,
            "fact_kind": self.fact_kind,
            "spool_line": self.spool_line,
            "verdict_category": self.verdict_category,
            "reason_code": self.reason_code,
            "runtime": self.runtime,
            "ledger_read_state": self.ledger_read_state,
            "ledger_read_error": self.ledger_read_error,
            "ledger_snapshot": self.ledger_snapshot,
            "state_diagnosis": self.state_diagnosis,
            "metrics": self.metrics,
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WriterHandoff {
    pub common: PathBuf,
    pub events: Vec<EventDraft>,
}

pub fn monotonic_ns() -> u64 {
    let ts = clock_gettime(ClockId::Monotonic);
    let secs = u64::try_from(ts.tv_sec).unwrap_or(0);
    let nsec = u64::try_from(ts.tv_nsec).unwrap_or(0);
    secs.saturating_mul(1_000_000_000).saturating_add(nsec)
}

pub fn now_rfc3339_ns() -> String {
    let Ok(dur) = SystemTime::now().duration_since(UNIX_EPOCH) else {
        return "1970-01-01T00:00:00.000000000Z".to_owned();
    };
    let secs = dur.as_secs();
    let nanos = dur.subsec_nanos();
    let base = crate::rfc3339(secs);
    let prefix = base.strip_suffix('Z').unwrap_or(&base);
    format!("{prefix}.{nanos:09}Z")
}

pub fn uuidv4() -> String {
    let mut b = [0u8; 16];
    let ok = File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut b))
        .is_ok();
    if !ok {
        let ns = monotonic_ns().to_le_bytes();
        let pid = std::process::id().to_le_bytes();
        b[..8].copy_from_slice(&ns);
        b[8..12].copy_from_slice(&pid);
    }
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        b[0],
        b[1],
        b[2],
        b[3],
        b[4],
        b[5],
        b[6],
        b[7],
        b[8],
        b[9],
        b[10],
        b[11],
        b[12],
        b[13],
        b[14],
        b[15]
    )
}

pub fn sanitize_session_id(raw: Option<&str>) -> Option<String> {
    let s = raw?;
    if s.len() > 128 {
        return Some("[session_id:oversized]".to_owned());
    }
    if !s
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':' | b'/'))
    {
        return Some("[session_id:malformed]".to_owned());
    }
    if af_core::secret::secret_shaped(s).is_some() {
        return Some("[session_id:secret_shaped]".to_owned());
    }
    Some(s.to_owned())
}

pub fn sanitize_host_version(raw: Option<&str>) -> Option<String> {
    let s = raw?;
    if s.is_empty() {
        return None;
    }
    let capped = if s.len() <= 64 {
        s
    } else {
        let mut end = 64;
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        &s[..end]
    };
    let clean: String = capped
        .chars()
        .filter(|c| c.is_ascii() && matches!(*c as u8, 0x20..=0x7E))
        .collect();
    if clean.is_empty() {
        return None;
    }
    if af_core::secret::secret_shaped(&clean).is_some() {
        return Some("[host_version:masked]".to_owned());
    }
    Some(clean)
}

#[cfg(target_os = "linux")]
fn measure_os_self_digest() -> Option<String> {
    let mut f = File::open("/proc/self/exe").ok()?;
    if !f.metadata().ok()?.is_file() {
        return None;
    }
    let mut hasher = af_core::ledger::StreamHasher::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Some(hasher.finish_hex())
}

#[cfg(not(target_os = "linux"))]
fn measure_os_self_digest() -> Option<String> {
    None
}

pub fn runtime_meta(
    kit: Option<&KitRecord>,
    host_kind: &str,
    host_version: Option<&str>,
    outcome: Option<String>,
    exit_code: Option<u8>,
) -> RuntimeMeta {
    let binary_path = af_install::self_exe_resolved()
        .ok()
        .map(|p| p.to_string_lossy().into_owned());
    let measured = measure_os_self_digest();
    let (binary_sha256, binary_digest_source) = match (measured, kit) {
        (Some(digest), Some(k)) if k.binary_sha256() == digest => {
            (Some(digest), BinaryDigestSource::VerifiedKit)
        }
        (Some(digest), Some(_)) => (Some(digest), BinaryDigestSource::KitDigestMismatch),
        (Some(digest), None) => (Some(digest), BinaryDigestSource::Measured),
        (None, _) => (None, BinaryDigestSource::Unavailable),
    };
    RuntimeMeta {
        binary_path,
        binary_version: crate::VERSION.to_owned(),
        binary_sha256,
        binary_digest_source,
        host_kind: host_kind.to_owned(),
        host_version: sanitize_host_version(host_version),
        outcome,
        exit_code,
    }
}

pub fn verdict_name(v: &Verdict) -> &'static str {
    match v {
        Verdict::Allow => "Allow",
        Verdict::Block(_) => "Block",
        Verdict::JudgeError => "JudgeError",
        Verdict::BindFailed(_) => "BindFailed",
        Verdict::LeaderChanged(_) => "LeaderChanged",
        Verdict::Context(_) => "Context",
        Verdict::Notice(_) => "Notice",
        Verdict::StopBlock(_) => "StopBlock",
        Verdict::StopNote(_) => "StopNote",
    }
}

fn line_schema_found(bytes: &[u8], line_no: usize) -> Option<u64> {
    let line = bytes
        .split(|b| *b == b'\n')
        .nth(line_no.saturating_sub(1))?;
    let v: Value = serde_json::from_slice(line).ok()?;
    v.as_object()?.get("schema")?.as_u64()
}

pub fn map_ledger_read_error(bytes: &[u8], read: &LedgerRead) -> Option<LedgerReadError> {
    let err = read.error.as_ref()?;
    match err {
        ReadError::SchemaAhead { line, schema } => Some(LedgerReadError {
            code: LedgerReadErrorCode::SchemaAhead,
            line: Some(*line as u64),
            schema_found: Some(*schema),
        }),
        ReadError::Corrupt { line, detail } => {
            let schema_from_obj = || line_schema_found(bytes, *line);
            let (code, schema_found) = if detail == "empty ledger" {
                (LedgerReadErrorCode::EmptyLedger, None)
            } else if detail == "last record has no line end" {
                (LedgerReadErrorCode::NonCanonical, None)
            } else if detail == "blank line" {
                (LedgerReadErrorCode::BlankLine, None)
            } else if detail.starts_with("not JSON:") || detail == "record is not a JSON object" {
                (LedgerReadErrorCode::CorruptJson, None)
            } else if detail == "record is not in canonical form" {
                (LedgerReadErrorCode::NonCanonical, schema_from_obj())
            } else if detail == "seq is not contiguous" {
                (LedgerReadErrorCode::NonContiguousSeq, schema_from_obj())
            } else if detail == "prev_hash does not name the previous record" {
                (LedgerReadErrorCode::PrevHashMismatch, schema_from_obj())
            } else if detail == "hash does not match the record" {
                (LedgerReadErrorCode::HashMismatch, schema_from_obj())
            } else if detail == "schema is missing or unsupported" {
                (LedgerReadErrorCode::UnsupportedSchema, schema_from_obj())
            } else if detail == "record names another run" {
                (LedgerReadErrorCode::WrongRun, Some(1))
            } else if detail == "run.created must be the first record and only the first" {
                let c = if *line == 1 {
                    LedgerReadErrorCode::MissingGenesis
                } else {
                    LedgerReadErrorCode::CorruptJson
                };
                (c, Some(1))
            } else {
                (LedgerReadErrorCode::CorruptJson, Some(1))
            };
            Some(LedgerReadError {
                code,
                line: Some(*line as u64),
                schema_found,
            })
        }
    }
}

fn valid_handoff_common(common: &Path) -> Option<PathBuf> {
    if common.as_os_str().is_empty() || !common.is_absolute() {
        return None;
    }
    if common.components().any(|c| {
        matches!(
            c,
            std::path::Component::ParentDir | std::path::Component::CurDir
        )
    }) {
        return None;
    }
    let real = std::fs::canonicalize(common).ok()?;
    let meta = std::fs::symlink_metadata(&real).ok()?;
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return None;
    }
    if !(real.join("agent-flow").is_dir()
        || (real.join("HEAD").is_file() && real.join("objects").is_dir()))
    {
        return None;
    }
    Some(real)
}

fn valid_handoff_draft(draft: &EventDraft) -> bool {
    if crate::diag_store::stream_rel_path(&draft.stream).is_err() {
        return false;
    }
    if draft.stream == crate::diag_store::UNASSOCIATED_STREAM {
        if draft.run_alias.is_some() {
            return false;
        }
    } else if let Some(run) = draft.stream.strip_prefix("runs/")
        && (!crate::runsel::is_uuidv7(run) || draft.run_alias.as_deref() != Some(run))
    {
        return false;
    }
    if let Some(parent) = draft.parent_stream.as_deref()
        && (crate::diag_store::stream_rel_path(parent).is_err()
            || parent
                .strip_prefix("runs/")
                .is_some_and(|r| !crate::runsel::is_uuidv7(r)))
    {
        return false;
    }
    !draft.ts.is_empty() && !draft.hook_name.contains(['/', '\\', '\0'])
}

pub fn run_internal_writer(input: &[u8]) {
    if diag_disabled() {
        return;
    }
    let Ok(mut handoff) = serde_json::from_slice::<WriterHandoff>(input) else {
        return;
    };
    let Some(real_common) = valid_handoff_common(&handoff.common) else {
        return;
    };
    if !handoff.events.iter().all(valid_handoff_draft) {
        return;
    }
    write_handoff_sync(&real_common, &mut handoff.events);
}

pub fn write_handoff_sync(common: &Path, drafts: &mut [EventDraft]) {
    if diag_disabled() || drafts.is_empty() {
        return;
    }
    let diag_dir = diag_root(common);
    let mut last_written: Option<(Option<String>, String, u64)> = None;
    let mut idx = 0;
    while idx < drafts.len() {
        let stream = drafts[idx].stream.clone();
        let inv_id = drafts[idx].hook_invocation_id.clone();
        let mut end = idx + 1;
        while end < drafts.len()
            && drafts[end].stream == stream
            && drafts[end].hook_invocation_id == inv_id
        {
            end += 1;
        }
        if let Some((ref prev_inv, ref prev_stream, prev_seq)) = last_written
            && inv_id.is_some()
            && *prev_inv == inv_id
            && drafts[idx].parent_seq.is_none()
        {
            drafts[idx].parent_stream = Some(prev_stream.clone());
            drafts[idx].parent_seq = Some(prev_seq);
        }
        let mut values: Vec<Value> = drafts[idx..end]
            .iter()
            .map(EventDraft::to_v1_value)
            .collect();
        let ts_now = drafts[idx].ts.clone();
        let run_alias = drafts[idx].run_alias.clone();
        let hook_name = drafts[idx].hook_name.clone();
        let corr = drafts[idx].correlation_key.clone();
        let ctx = WriteBatchCtx {
            diag_dir: &diag_dir,
            stream: &stream,
            run_alias: run_alias.as_deref(),
            hook_name_for_timeout: &hook_name,
            corr_key_for_timeout: &corr,
            ts_now: &ts_now,
            is_hook_path: inv_id.is_some(),
        };
        let out: WriteOutcome = write_hook_or_cli_batch(&ctx, &mut values, &uuidv4);
        if let Some((s, seq)) = out.assigned_seqs.last() {
            last_written = Some((inv_id, s.clone(), *seq));
        }
        idx = end;
    }
}

pub fn handoff_hook_events(common: Option<&Path>, events: Vec<EventDraft>) {
    if diag_disabled() || events.is_empty() {
        return;
    }
    let Some(common) = common else {
        return;
    };
    let payload = WriterHandoff {
        common: common.to_path_buf(),
        events,
    };
    let Ok(bytes) = serde_json::to_vec(&payload) else {
        return;
    };
    if bytes.len() > 32 * 1024 {
        return;
    }
    let Ok(exe) = af_install::self_exe() else {
        return;
    };
    let mut cmd = Command::new(exe);
    cmd.arg("--internal-diag-writer");
    let _ = af_sandbox::spawn_detached_with_input(&mut cmd, &bytes);
}

pub fn resolve_common_dir_best_effort() -> Option<PathBuf> {
    let cwd = std::env::current_dir().ok()?;
    af_git::common_dir(&cwd).ok()
}

pub fn emit_state_diagnosis(
    common: &Path,
    kit: Option<&KitRecord>,
    run: &str,
    diag: StateDiagnosis,
    duration_ns: u64,
) {
    if diag_disabled() {
        return;
    }
    let stream = stream_name_for_run(Some(run));
    let snapshot = diag
        .source_seq
        .zip(diag.source_hash.clone())
        .map(|(seq, hash)| LedgerSnapshot {
            seq,
            hash,
            read_source: ReadSource::DirFreshLocked,
            consumed_by: None,
        });
    let draft = EventDraft {
        stream: stream.clone(),
        parent_seq: None,
        parent_stream: Some(stream),
        correlation_key: uuidv4(),
        hook_invocation_id: None,
        ts: now_rfc3339_ns(),
        monotonic_ns: Some(duration_ns),
        run_alias: Some(run.to_owned()),
        task: None,
        attempt: None,
        invocation: None,
        host_session_id: None,
        session_generation: None,
        hook_name: "none".to_owned(),
        event_kind: "none".to_owned(),
        fact_kind: None,
        spool_line: None,
        verdict_category: VerdictCategory::Observed,
        reason_code: ReasonCode::StateTransitionDiagnosed,
        runtime: runtime_meta(kit, "generic", None, None, None),
        ledger_read_state: if snapshot.is_some() {
            LedgerReadState::Loaded
        } else {
            LedgerReadState::NotAttempted
        },
        ledger_read_error: None,
        ledger_snapshot: snapshot,
        state_diagnosis: Some(diag),
        metrics: MetricsMeta::default(),
    };
    write_handoff_sync(common, &mut [draft]);
}

pub struct CollectorDraft {
    pub run: String,
    pub fact_kind: String,
    pub spool_line: Option<u64>,
    pub verdict_category: VerdictCategory,
    pub reason_code: ReasonCode,
    pub task: Option<String>,
    pub attempt: Option<u64>,
    pub invocation: Option<String>,
    pub session_id: Option<String>,
    pub generation: Option<u64>,
    pub seq_hash: Option<(u64, String)>,
}

pub fn emit_collector_events(
    common: &Path,
    kit: Option<&KitRecord>,
    items: Vec<CollectorDraft>,
    duration_ns: u64,
) {
    if diag_disabled() || items.is_empty() {
        return;
    }
    let rt = runtime_meta(kit, "generic", None, None, None);
    let ts = now_rfc3339_ns();
    let mut drafts = Vec::with_capacity(items.len());
    for item in items {
        let stream = stream_name_for_run(Some(&item.run));
        let snapshot = item.seq_hash.map(|(seq, hash)| LedgerSnapshot {
            seq,
            hash,
            read_source: ReadSource::DirFreshLocked,
            consumed_by: None,
        });
        drafts.push(EventDraft {
            stream: stream.clone(),
            parent_seq: None,
            parent_stream: Some(stream),
            correlation_key: uuidv4(),
            hook_invocation_id: None,
            ts: ts.clone(),
            monotonic_ns: Some(duration_ns),
            run_alias: Some(item.run),
            task: item.task,
            attempt: item.attempt,
            invocation: item.invocation,
            host_session_id: sanitize_session_id(item.session_id.as_deref()),
            session_generation: item.generation,
            hook_name: "none".to_owned(),
            event_kind: "none".to_owned(),
            fact_kind: Some(item.fact_kind),
            spool_line: item.spool_line,
            verdict_category: item.verdict_category,
            reason_code: item.reason_code,
            runtime: rt.clone(),
            ledger_read_state: if snapshot.is_some() {
                LedgerReadState::Loaded
            } else {
                LedgerReadState::NotAttempted
            },
            ledger_read_error: None,
            ledger_snapshot: snapshot,
            state_diagnosis: None,
            metrics: MetricsMeta::default(),
        });
    }
    write_handoff_sync(common, &mut drafts);
}

pub fn evict_on_write_exit(common: &Path) {
    if diag_disabled() {
        return;
    }
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
    let ts_now = now_rfc3339_ns();
    evict_global_on_write_exit(common, now_secs, &ts_now, &uuidv4);
}

pub fn host_event_kind_name(kind: af_host::event::EventKind) -> &'static str {
    use af_host::event::EventKind;
    match kind {
        EventKind::PreTool => "pre_tool",
        EventKind::PostTool => "post_tool",
        EventKind::PostToolFailure => "post_tool_failure",
        EventKind::SessionStart => "session_start",
        EventKind::PreCompact => "pre_compact",
        EventKind::PromptSubmit => "prompt_submit",
        EventKind::Stop => "stop",
        EventKind::SubagentStart => "subagent_start",
        EventKind::Unknown => "unknown",
    }
}

#[cfg(test)]
pub fn read_stream(common: &Path, run: Option<&str>) -> crate::diag_store::StreamDiagnostics {
    crate::diag_store::read_stream_diagnostics(common, &stream_name_for_run(run))
}
