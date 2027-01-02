//! Schema 1 ledger records (design §5): the envelope and every payload type.
//!
//! Every struct rejects unknown keys (`deny_unknown_fields`, G-P15) and every
//! enum is closed. A record that does not fit is corruption, never a default.

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::decision::Blocked;
use crate::taxonomy::{
    FailedCause, PlanRejectedReason, ProviderCategory, ProviderKind, WorkerExitCause,
};

/// The schema version this kit reads and writes.
pub const SCHEMA: u64 = 1;

pub type Seq = u64;
pub type Map<V> = BTreeMap<String, V>;

// --- envelope ------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Envelope {
    pub seq: Seq,
    pub ts: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub run: String,
    #[serde(default)]
    pub task: Option<String>,
    #[serde(default)]
    pub attempt: Option<u64>,
    pub actor: Actor,
    pub payload: Value,
    pub schema: u64,
    pub prev_hash: String,
    pub hash: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Actor {
    pub kind: ActorKind,
    #[serde(default)]
    pub host: Option<String>,
    #[serde(default)]
    pub host_version: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub agent_id: Option<String>,
    #[serde(default)]
    pub user: Option<User>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ActorKind {
    Controller,
    Worker,
    Reviewer,
    Host,
    Human,
    Harness,
    Agent,
    Ci,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct User {
    pub uid: u32,
    #[serde(default)]
    pub login: Option<String>,
}

// --- shared payload parts --------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AuthorizedBy {
    pub kind: PrincipalKind,
    pub channel: Channel,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub turn_ref: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PrincipalKind {
    Human,
    Harness,
    Ci,
    Worker,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    Chat,
    Harness,
    Ci,
    Worker,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RecordedBy {
    pub kind: RecorderKind,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub host: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RecorderKind {
    Agent,
    Controller,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Verifier {
    pub kind: VerifierKind,
    #[serde(default)]
    pub target: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum VerifierKind {
    Test,
    Symbol,
    Manual,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SpecItem {
    pub spec_id: String,
    pub requirement: String,
    pub verifier: Verifier,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SpecDeltaItem {
    pub kind: DeltaKind,
    pub spec_id: String,
    #[serde(default)]
    pub requirement_before: Option<String>,
    #[serde(default)]
    pub requirement_after: Option<String>,
    pub verifier: Verifier,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DeltaKind {
    Added,
    Modified,
    Deleted,
}

// --- payloads ---------------------------------------------------------------------------

/// One synchronous internal action, fixed before dispatch (§6, #74).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ActionRef {
    pub run: String,
    pub head: String,
    pub invocation: Option<String>,
    pub attempt: u64,
    pub kind: CommandActionKind,
    pub input_digest: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CommandActionKind {
    Approve,
    Takeover,
}

/// Stored with its effects in the same ledger replacement. No token plaintext.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CommandApplied {
    pub command_id: String,
    pub payload_digest: String,
    pub principal: String,
    pub expected: ActionRef,
    pub effects: Vec<Seq>,
    pub result: CommandResult,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum CommandResult {
    Approval { ack_seq: Seq },
    Takeover { attempt: u64, nonce_digest: String },
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SelectedInputPin {
    pub sha256: String,
    pub content_sha256: String,
    pub bytes: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RunCreated {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub selected_inputs: Vec<SelectedInputPin>,
    /// New-run opt-in for the bounded managed worker CLI (§7.1a).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub managed_worker: Option<bool>,
    pub kit_version: String,
    pub render_format: String,
    pub pricing_digest: String,
    pub prompt_protocol_digest: String,
    pub providers: Vec<ProviderPin>,
    pub host_compat: HostCompat,
    pub enforcement: Enforcement,
    pub integration_base_oid: String,
    pub cost: CostCoverage,
    #[serde(default)]
    pub git_identity_observed: Option<String>,
    /// §7.1: the profile's PR target as a full ref (`refs/heads/<b>`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_ref: Option<String>,
    /// §7.1 (3)·§7.2: the security digest set pinned at `start`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub security_digest: Option<String>,
    /// §7.1 r2 G11: `profile` (new int ws) or `reuse_merge_base`
    /// (`--reuse-existing-worktree`, the v1 #208 rule applied once).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_selected_by: Option<BaseSelectedBy>,
    /// v2.10.10: the CLI principal of `start` (`ci` with `--no-approval`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub principal: Option<PrincipalKind>,
    /// v2.10.11: the repository id the run was started under (§3 restore).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_id: Option<String>,
    /// §9 G-P8: whether verify gate execution had its network removed. 1a
    /// records `inherit` (not enforced); 1b (§32.x feat/1b-network-gates)
    /// pins `none_enforced` when the start probe could isolate — every
    /// `network: none` gate of the run then runs in its own network
    /// namespace or not at all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verify_network: Option<VerifyNetwork>,
    /// §32.x feat/1b-network-gates: the start probe behind `verify_network`
    /// (absent in runs of earlier kits).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verify_network_probe: Option<NetworkProbe>,
    /// M0 K7 (CONTRACTS.md §2.1): origin tag (e.g. `card:<id>`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    /// M0 K7 (CONTRACTS.md §2.1): idempotent start request UUID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    /// §8.4: the coding worker chosen at `start`; absent in runs of earlier
    /// kits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker: Option<WorkerChoice>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WorkerPath {
    Attached,
    Managed,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WorkerModelOrigin {
    Requested,
    ProviderDefault,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WorkerChoice {
    pub provider: String,
    pub path: WorkerPath,
    #[serde(deserialize_with = "Option::deserialize")]
    pub model: Option<String>,
    pub model_origin: WorkerModelOrigin,
}

/// A network isolation probe: whether it worked, and the errno symbol of
/// the step that failed.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct NetworkProbe {
    pub available: bool,
    pub errno: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum VerifyNetwork {
    Inherit,
    NoneEnforced,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BaseSelectedBy {
    Profile,
    ReuseMergeBase,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProviderPin {
    pub role: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct HostCompat {
    pub host: String,
    pub registered: bool,
    #[serde(default)]
    pub observed: Option<String>,
    pub roles: Vec<String>,
    #[serde(default)]
    pub grade: Option<String>,
    #[serde(default)]
    pub last_verified_version: Option<String>,
    #[serde(default)]
    pub placement: Option<String>,
    #[serde(default)]
    pub degraded_delta: Option<Map<Value>>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Enforcement {
    None,
    Landlock,
    Seatbelt,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CostCoverage {
    pub coverage: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SpecBaselined {
    pub rev: u64,
    pub cause: SpecCause,
    #[serde(default)]
    pub from: Option<Seq>,
    pub artifact_path: String,
    pub artifact_digest: String,
    pub items: Vec<SpecItem>,
    /// Entry-skill C0 trace (§3 Spec revision, 2026-10-29): shown, never a
    /// criterion or a gate input; absent when the artifact has no section.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assumptions: Vec<SpecAssumption>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decision_sources: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SpecAssumption {
    pub id: String,
    pub text: String,
    /// `user` | `agent` | `doc <ref>`.
    pub source: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SpecCause {
    Initial,
    Revision,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SpecDeltaConfirmed {
    pub rev: u64,
    pub supersedes_rev: u64,
    pub items: Vec<SpecDeltaItem>,
    pub delta_digest: String,
    pub artifact_digest: String,
    pub authorized_by: AuthorizedBy,
    pub recorded_by: RecordedBy,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SpecObserved {
    pub observation_seq: u64,
    pub artifact_digest: String,
    #[serde(default)]
    pub delta_digest: Option<String>,
    pub items: Vec<SpecDeltaItem>,
    /// v2.10 §13(d): the artifact held a secret-shaped string; `items` is empty.
    pub secret_shaped: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SpecChecked {
    pub result: SpecCheckResult,
    pub missing: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SpecCheckResult {
    Met,
    Unmet,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PlanProposed {
    pub spec_rev: u64,
    pub plan_digest: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PlanValidated {
    pub rev: u64,
    pub cause: PlanCause,
    pub spec_rev: u64,
    pub tasks: Vec<PlanTask>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PlanCause {
    Initial,
    Rework,
    Revision,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PlanTask {
    pub task_id: String,
    pub def_digest: String,
    #[serde(default)]
    pub unchanged_from_rev: Option<u64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PlanRejected {
    pub reason: PlanRejectedReason,
    pub errors: Vec<SchemaError>,
    /// `write_scope_overlap` (proposal parallel-fanout §3.1 P2): the two
    /// validated task ids whose scopes overlap. Absent for every other reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pair: Option<Vec<String>>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SchemaError {
    pub path: String,
    pub expected: String,
    pub got: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Empty {}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WsAllocated {
    pub ws: String,
    pub kind: WsKind,
    pub path: String,
    pub branch: String,
    pub base_oid: String,
    /// §32.x feat/1b-multi 2 (U2 (4), P17): each registered host's file and
    /// whether `start` copied it into the int ws (`null` = no host or an
    /// adopted checkout; earlier writers only wrote `null`).
    #[serde(default)]
    pub host_registrations: Option<Map<WsHostRegistration>>,
    /// §32.x feat/1b-multi 2: the `af skill apply` copies of `cwd`-scope
    /// hosts that `start` carried into the int ws (absent = none carried).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skill_exports: Option<Vec<FileRef>>,
    /// v2.10.10: the git registration identity of the int ws checkout
    /// (`<common>/worktrees/<entry>` dev/ino) — the claim projects it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<WsIdentity>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WsIdentity {
    pub entry: String,
    pub dev: u64,
    pub ino: u64,
    /// The entry's birth time (ns) where the filesystem reports one: an
    /// inode number reused by a re-created entry is still a new checkout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub btime_ns: Option<u64>,
}

/// One host row of `ws.allocated.host_registrations` (§32.x feat/1b-multi 2).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WsHostRegistration {
    pub file: String,
    /// The copied bytes' sha256 (`copied`), the recorded projection digest
    /// (`none`) or `null` (`skipped`).
    pub digest: Option<String>,
    pub carry: RegistrationCarry,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RegistrationCarry {
    /// A `repo_root` registration: the host reads the leader's file.
    None,
    /// A `cwd` registration copied byte-for-byte into the int ws.
    Copied,
    /// A `cwd` registration that could not be copied safely.
    Skipped,
}

/// v2.10.10 `bundle.observed`: the state of a run's bundle copy.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct BundleObserved {
    pub state: BundleState,
    #[serde(deserialize_with = "Option::deserialize")]
    pub digest: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BundleState {
    Same,
    Mismatch,
    Missing,
    /// §33.3 (2026-10-28): the copy could not be read (EIO, permission) —
    /// the re-evaluable `io`, not the abort-only `bundle_invalid`.
    Unreadable,
}

/// v2.10.10 `leader.unmeasured`: the leader observation did not answer.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct LeaderUnmeasured {
    pub reason: UnmeasuredReason,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum UnmeasuredReason {
    GitFailed,
    GitUnpinned,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WsKind {
    Integration,
    Task,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WsReleased {
    pub ws: String,
}

/// v2.10 §6 `continue --clear-stale-lock` audit fact.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WsLockCleared {
    pub ws: String,
    pub path: String,
    pub mtime: u64,
    pub age_s: u64,
    pub attempt: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WsObserved {
    pub ws: String,
    pub state: WsState,
    pub identity: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WsState {
    Present,
    Absent,
    Replaced,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AttemptReserved {
    pub task: String,
    pub attempt: u64,
    pub nonce: String,
    pub cause: AttemptCause,
    #[serde(default)]
    pub supersedes_attempt: Option<u64>,
    #[serde(default)]
    pub principal: Option<String>,
    #[serde(default)]
    pub recorded_by: Option<RecordedBy>,
}

/// `provider_retry` is the re-spawn after a provider error (G-P1): it keeps
/// the attempt number and is not counted against `max_attempts`.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AttemptCause {
    Initial,
    Retry,
    Takeover,
    ProviderRetry,
    Resume,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AttemptCancelled {
    pub task: String,
    pub attempt: u64,
    pub authorized_by: AuthorizedBy,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WorkerStarted {
    pub kind: WorkerKind,
    #[serde(default)]
    pub pid: Option<u32>,
    #[serde(default)]
    pub start_time: Option<u64>,
    #[serde(default)]
    pub pgid: Option<u32>,
}

/// Controller-authored generation allocation; never a worker completion claim.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ManagedAllocated {
    pub generation: u32,
    pub invocation: String,
    pub attempt: u64,
    pub path: String,
    pub base_oid: String,
    pub task_ref: String,
    pub expected_integration: String,
    pub manifest_digest: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ManagedStarted {
    pub generation: u32,
    pub invocation: String,
    pub attempt: u64,
    pub provider: String,
    /// `null` when the provider's default model was launched (§8.4).
    #[serde(deserialize_with = "Option::deserialize")]
    pub model_requested: Option<String>,
    pub provider_path: String,
    pub provider_version: String,
    pub provider_digest: String,
    pub argv_digest: String,
    pub boot_epoch: String,
    pub namespace_dev: u64,
    pub namespace_ino: u64,
    pub supervisor_pid: u32,
    pub supervisor_start: u64,
}

/// Only the original live supervisor may attest to descendant quiescence.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ManagedStopped {
    pub generation: u32,
    pub invocation: String,
    pub attempt: u64,
    pub quiescent: bool,
    pub exit_code: Option<i32>,
    pub signal: Option<i32>,
    pub interrupted: bool,
    pub timed_out: bool,
    pub escaped: bool,
    pub output_truncated: bool,
    pub spawn_errno: Option<i32>,
}

impl ManagedStopped {
    /// Whether the branch collector accepts this stop receipt (proposal
    /// parallel-fanout §3.2): only the original supervisor's quiescent receipt,
    /// without an interruption, an escape, truncated output or a spawn error.
    /// A signal, a timeout or a non-zero exit is still accepted (the collector
    /// then closes the generation by its cause, e.g. `task.failed`). The branch
    /// collector (`collect_branch`) and the recovery view
    /// (`managed_unknown_unproven`) share this one judgement so they cannot
    /// drift; the single-path rules keep their own stricter checks.
    pub fn collector_accepts(&self) -> bool {
        self.quiescent
            && !self.interrupted
            && !self.escaped
            && !self.output_truncated
            && self.spawn_errno.is_none()
    }

    pub fn serial_result_collectible(&self) -> bool {
        self.collector_accepts()
            && self.exit_code == Some(0)
            && self.signal.is_none()
            && !self.timed_out
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ManagedCollected {
    pub generation: u32,
    pub invocation: String,
    pub attempt: u64,
    pub candidate: String,
    pub handoff_digest: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ManagedApplied {
    pub generation: u32,
    pub invocation: String,
    pub attempt: u64,
    pub candidate: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WorkerKind {
    Spawned,
    Host,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WorkerTurn {
    pub turn: u64,
    #[serde(default)]
    pub tree_hash: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WorkerExited {
    #[serde(default)]
    pub exit_code: Option<i64>,
    pub cause: WorkerExitCause,
    #[serde(default)]
    pub result_subtype: Option<String>,
    #[serde(default)]
    pub num_turns: Option<u64>,
    #[serde(default)]
    pub duration_api_ms: Option<u64>,
    pub compactions: u64,
    pub spool: SpoolCounts,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SpoolCounts {
    pub records: u64,
    pub torn: u64,
    pub dup: u64,
    pub late: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct EvidenceCommand {
    pub argv: Vec<String>,
    pub cwd: String,
    #[serde(default)]
    pub exit_code: Option<i64>,
    pub exit_source: ExitSource,
    #[serde(default)]
    pub host_reported_success: Option<bool>,
    pub source: CommandSource,
    pub started: String,
    pub ended: String,
    pub attempt: u64,
    pub actor: CommandActor,
    #[serde(default)]
    pub late: Option<bool>,
    pub argv_redacted: bool,
    pub argv_sha256: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ExitSource {
    Payload,
    FailureError,
    Stream,
    None,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CommandSource {
    Hook,
    Runner,
    HostStream,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CommandActor {
    pub kind: CommandActorKind,
    #[serde(default)]
    pub session: Option<String>,
    #[serde(default)]
    pub agent_id: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CommandActorKind {
    Worker,
    Host,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct EvidenceVerify {
    pub sha: String,
    pub tree_hash: String,
    pub result: VerifyResult,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub stack_id: Option<String>,
    pub flaky: bool,
    #[serde(default)]
    pub rerun_seq: Option<Seq>,
    /// The digest of the receipt bytes `runs/<run>/verify/<seq>.json`
    /// written before this fact (§35 11). Absent in older runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt: Option<ReceiptRef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub observed: Vec<ObservedGateResult>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ObservedGateResult {
    pub gate: String,
    pub outcome: GateOutcome,
    pub flaky: Option<bool>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum GateOutcome {
    Green,
    Fail,
    Error,
    Unavailable,
}

impl GateOutcome {
    pub fn name(self) -> &'static str {
        match self {
            Self::Green => "green",
            Self::Fail => "fail",
            Self::Error => "error",
            Self::Unavailable => "unavailable",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ReceiptRef {
    pub sha256: String,
    pub bytes: u64,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum VerifyResult {
    Incomplete,
    Green,
    Fail,
    Error,
    Invalid,
    Unavailable,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct EvidenceTestFirst {
    pub task: String,
    pub node_invocation: String,
    pub kind: TestFirstKind,
    pub test_ids: Vec<String>,
    pub closure_digest: String,
    pub baseline: TestFirstBaseline,
    #[serde(default)]
    pub red: Option<TestFirstRed>,
    pub green: TestFirstGreen,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TestFirstKind {
    New,
    Repair,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TestFirstBaseline {
    pub sha: String,
    pub result: BaselineResult,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BaselineResult {
    Absent,
    Failed,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TestFirstRed {
    pub sha: String,
    pub closure_blobs: Map<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TestFirstGreen {
    pub sha: String,
    pub verify_seq: Seq,
}

/// `evidence.contract` (proposal `refactor-contract-graph.md` §3.2): the
/// controller's refactor contract probe of one `contract` invocation — the
/// base and HEAD verify receipts, the closure blobs and the diff, judged
/// by `af_evidence::contract`. `broken` empty and `head.sha` = the latest
/// tree is `held`; anything else is `broken`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct EvidenceContract {
    pub task: String,
    pub node_invocation: String,
    pub closure_digest: String,
    pub base: ContractSide,
    pub head: ContractSide,
    /// Base-passing cases (`classname::name`), counted.
    pub base_cases: u64,
    /// Base-passing cases that did not pass at HEAD, counted.
    pub cases_lost: u64,
    pub broken: Vec<ContractBroken>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ContractSide {
    pub sha: String,
    /// The latest verify receipt seq of the sha (0: none).
    pub verify_seq: Seq,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ContractBroken {
    BaseNotGreen,
    HeadNotGreen,
    NoBaseCases,
    CasesLost,
    ClosureChanged,
    NothingOutsideClosure,
}

impl ContractBroken {
    pub fn name(self) -> &'static str {
        match self {
            ContractBroken::BaseNotGreen => "base_not_green",
            ContractBroken::HeadNotGreen => "head_not_green",
            ContractBroken::NoBaseCases => "no_base_cases",
            ContractBroken::CasesLost => "cases_lost",
            ContractBroken::ClosureChanged => "closure_changed",
            ContractBroken::NothingOutsideClosure => "nothing_outside_closure",
        }
    }
}

/// `evidence.findings` (proposal `figure-out-graph.md` §3.1): the
/// controller's one judgement of a `findings` invocation — the latest tree,
/// the changed paths of base..HEAD against the spec artifact and the report
/// path, and the report blob at HEAD (existence, size, UTF-8, secret shape).
/// Only ids, digests and counts: never the report text or an outside path.
/// `unbound` empty and `sha` = the latest tree is `bound`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct EvidenceFindings {
    pub node_invocation: String,
    pub sha: String,
    /// The report blob at `sha` (`null`: none).
    #[serde(deserialize_with = "Option::deserialize")]
    pub blob_oid: Option<String>,
    pub bytes: u64,
    /// sha256 of the report bytes (`null`: not read).
    #[serde(deserialize_with = "Option::deserialize")]
    pub sha256: Option<String>,
    /// Changed paths outside the spec artifact and the report, counted.
    pub outside_paths: u64,
    pub unbound: Vec<FindingsUnbound>,
}

/// Why a report is not bound (a closed enum, §3.1).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum FindingsUnbound {
    NotClean,
    CodeChanged,
    Missing,
    TooLarge,
    NotUtf8,
    SecretShaped,
    UnresolvedPlaceholder,
    SpecMissing,
}

impl FindingsUnbound {
    pub fn name(self) -> &'static str {
        match self {
            FindingsUnbound::NotClean => "not_clean",
            FindingsUnbound::CodeChanged => "code_changed",
            FindingsUnbound::Missing => "missing",
            FindingsUnbound::TooLarge => "too_large",
            FindingsUnbound::NotUtf8 => "not_utf8",
            FindingsUnbound::SecretShaped => "secret_shaped",
            FindingsUnbound::UnresolvedPlaceholder => "unresolved_placeholder",
            FindingsUnbound::SpecMissing => "spec_missing",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct EvidenceSpec {
    pub spec_id: String,
    pub spec_rev: u64,
    pub sha: String,
    pub verifier: Verifier,
    pub met: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct EvidenceReview {
    pub sha: String,
    pub tree_hash: String,
    pub verdict: ReviewVerdict,
    pub reviewer: String,
    #[serde(default)]
    pub angle: Option<String>,
    pub provenance: ReviewProvenance,
    /// The bytes the verdict parser read (§34 r1 3, M6): recorded whenever
    /// there were any, whatever the verdict and whether the content-addressed
    /// copy `runs/<run>/render/review-<sha256>.txt` could be written. Absent
    /// in older runs (no key: their bytes are unchanged).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<ReviewOutput>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coverage: Option<ReviewCoverage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grounding: Option<ReviewGrounding>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angles: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "core::ops::Not::not")]
    pub review_limit_reached: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_limit_reason: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReviewCoverageState {
    #[serde(rename = "complete")]
    Complete,
    #[serde(rename = "partial")]
    Partial,
    #[serde(rename = "failed")]
    Failed,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ReviewCoverage {
    pub total: u64,
    pub reviewed: u64,
    pub skipped: u64,
    pub unmentioned: u64,
    pub excluded: u64,
    pub terminal_state: ReviewCoverageState,
    pub require_full_coverage: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ReviewGrounding {
    pub findings_total: u64,
    pub findings_grounded: u64,
    pub findings_relocated: u64,
    pub findings_ungrounded: u64,
    pub contradiction_overridden: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ReviewOutput {
    pub sha256: String,
    pub bytes: u64,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReviewVerdict {
    #[serde(rename = "approve")]
    Approve,
    #[serde(rename = "request-changes")]
    RequestChanges,
    #[serde(rename = "unavailable")]
    Unavailable,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ReviewProvenance {
    pub provider_path: String,
    pub provider_version: String,
    pub provider_digest: String,
    pub template_digest: String,
    pub render_format: String,
    #[serde(default)]
    pub managed_hooks_present: Option<bool>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct EvidenceTree {
    /// The commit sha the tree belongs to (INV-5 comparison target).
    pub sha: String,
    pub clean: bool,
    pub diff: DiffRange,
    pub changed_paths: Vec<String>,
    pub changed_paths_digest: String,
    pub changed_paths_truncated: bool,
    /// v2.10.13: the target's tree oid (verify receipts bind to it, INV-5).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tree_hash: Option<String>,
    /// A fan-out run's controller-only integration workspace that differs
    /// from `sha` only at the run's SPEC artifact path (proposal
    /// parallel-fanout §10.3 decision 4): `clean` then describes every other
    /// path, and the artifact's change is the run's `spec.observed`, not a
    /// moved integration branch. Absent otherwise.
    #[serde(default, skip_serializing_if = "core::ops::Not::not")]
    pub spec_overlay: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DiffRange {
    pub base_oid: String,
    pub target_oid: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct EvidenceIntegrity {
    pub sha: String,
    /// v2.10.14: the target's tree oid (the receipt binds to `(sha,
    /// tree_hash)`; an older record without it binds to `tree_hash == sha`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tree_hash: Option<String>,
    pub ok: bool,
    pub flags: IntegrityFlags,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct IntegrityFlags {
    #[serde(default)]
    pub test_deleted: Option<PathsFlag>,
    #[serde(default)]
    pub skip_added: Option<PathsFlag>,
    #[serde(default)]
    pub assert_weakened: Option<PathsFlag>,
    #[serde(default)]
    pub runner_tampered: Option<PathsFlag>,
    #[serde(default)]
    pub composition_changed: Option<PathsFlag>,
    #[serde(default)]
    pub team_pin_changed: Option<PathsFlag>,
    #[serde(default)]
    pub write_scope_violation: Option<PathsFlag>,
    #[serde(default)]
    pub verification_target_changed: Option<PathsFlag>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PathsFlag {
    pub paths: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct EvidenceExec {
    pub node_type: String,
    pub node_type_digest: String,
    pub sha: String,
    #[serde(default)]
    pub exit: Option<i64>,
    #[serde(default)]
    pub verdict: Option<String>,
    pub receipt_ref: String,
    #[serde(default)]
    pub applicable: Option<bool>,
    #[serde(default)]
    pub trust_set_digest: Option<String>,
    #[serde(default)]
    pub external_binary_check: Option<bool>,
    #[serde(default)]
    pub resources: Option<Map<Value>>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct EvidenceCi {
    pub repo: String,
    pub sha: String,
    pub check_id: String,
    pub conclusion: String,
    pub observed_by: String,
    pub observation_seq: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TaskEvidenced {
    pub sha: String,
}

/// `task.published` (proposal parallel-fanout §3.2): after a proven stop and
/// the controller's scope check, a branch's candidate is published to its
/// task ref. A candidate, never completion: `exit(evidenced)` is computed
/// from the task-scope verify receipt of exactly this sha and tree.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TaskPublished {
    pub generation: u32,
    pub invocation: String,
    pub attempt: u64,
    pub candidate: String,
    pub tree_hash: String,
    pub base_oid: String,
    pub task_ref: String,
    pub changed_paths: Vec<String>,
    pub changed_paths_digest: String,
    pub changed_paths_truncated: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TaskFailed {
    pub cause: FailedCause,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TaskUnknown {
    pub reason: UnknownReason,
}

/// `task.unknown.reason` (v2.10 §5: closed enum).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum UnknownReason {
    ExitUnobserved,
    OwnerDead,
    LivenessUnavailable,
    Cancelled,
    /// A fan_out branch worker's non-consuming `provider.error` (proposal
    /// parallel-fanout §10.5): that generation only is closed, nothing is
    /// published, no attempt is consumed; the run stops at `unknown_unresolved`
    /// (abort-only).
    ProviderError,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct IntegrationMerged {
    pub sha: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct IntegrationConflict {
    pub paths: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct NodeEntered {
    pub invocation: String,
    pub path: String,
    pub kind: String,
    pub scope: Scope,
    #[serde(default)]
    pub task: Option<String>,
    pub cause: EntryCause,
    pub inputs: Map<Seq>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    Run,
    Task,
}

/// `start` | `{"instance": <fan_out seq>}` | `{"retry": <attempt>}`.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EntryCause {
    Start,
    Instance(Seq),
    Retry(u64),
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct EdgeTaken {
    pub from_invocation: String,
    pub key: String,
    pub facts: Vec<Seq>,
    pub to_path: String,
    pub to_invocation: String,
    pub class: EdgeClass,
    #[serde(default)]
    pub collector: Option<String>,
    #[serde(default)]
    pub round: Option<u64>,
    #[serde(default)]
    pub revision: Option<u64>,
    pub inputs: Map<Seq>,
    pub kit_version: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EdgeClass {
    Forward,
    Rework,
    Retry,
    Event,
    Revision,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct NodeAdopted {
    pub node_invocation: String,
    pub receipt_ref: String,
    pub sha: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RunDone {
    pub sha: String,
    /// `report` for a `done(report)` (proposal figure-out-graph §3.3·§4): the
    /// run ended in a report and a person's decision, not a code change.
    /// Absent for `pr` (the code-completion done keeps its v1 bytes).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disposition: Option<DoneDisposition>,
}

/// `run.done.disposition` (only `report` is ever written).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DoneDisposition {
    Pr,
    Report,
}

/// Why a run was aborted (CONTRACTS.md §2.1).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AbortCause {
    User,
    Hold,
}

/// How `run.aborted` was written (CONTRACTS.md §2.1).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AbortVia {
    Command,
    Promotion,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RunAborted {
    pub authorized_by: AuthorizedBy,
    pub recorded_by: RecordedBy,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cause: Option<AbortCause>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<AbortVia>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold_gen: Option<u64>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PauseCause {
    User,
    Hold,
    Request,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RunPaused {
    pub cause: PauseCause,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold_gen: Option<u64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RunResumed {}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct HandoffWritten {
    pub path: String,
    pub sha256: String,
    pub checkpoint_seq: Seq,
    #[serde(rename = "final")]
    pub is_final: bool,
    pub valid: bool,
    #[serde(default)]
    pub reason: Option<String>,
    /// The clean tree sha the handoff is bound to (§35 4): the latest one or
    /// an earlier clean tree of the same invocation. Valid handoffs only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binding_sha: Option<String>,
    /// The number of `open_decisions` a valid handoff states explicitly
    /// (`0` = an explicit "none"); absent when the key is not in it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_decisions: Option<u64>,
}

/// `decision.opened{id, question, options, blocking, handoff_seq}` (§35 5):
/// a decision the worker declared in a valid handoff, recorded once per id.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DecisionOpened {
    pub id: String,
    pub question: String,
    pub options: Vec<String>,
    pub blocking: bool,
    pub handoff_seq: Seq,
}

/// `approval.user_decision` (§35 6): the answer to an opened decision; the
/// latest one per `decision_id` is the answer.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ApprovalUserDecision {
    pub decision_id: String,
    pub opened_seq: Seq,
    #[serde(deserialize_with = "Option::deserialize")]
    pub option: Option<u64>,
    #[serde(deserialize_with = "Option::deserialize")]
    pub text: Option<String>,
    pub authorized_by: AuthorizedBy,
    pub recorded_by: RecordedBy,
}

/// `policy.override{key, value, source, effective}`: a CLI or user value
/// that differs from the pin. Only `effective` overrides change the policy
/// `next()` applies (§6: the pin wins otherwise).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PolicyOverride {
    pub key: String,
    pub value: Value,
    pub source: OverrideSource,
    pub effective: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authorized_by: Option<AuthorizedBy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recorded_by: Option<RecordedBy>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OverrideSource {
    Cli,
    User,
    TeamEnvelope,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct BundlePinned {
    pub graph: GraphPin,
    #[serde(default)]
    pub team: Option<TeamPin>,
    pub skills: Map<SkillPin>,
    pub skills_placements: Map<Vec<Placed>>,
    pub profile: ProfilePin,
    /// The run's override envelope (§6·§16): `team.yaml` ∩ kit constants,
    /// pinned at `start`; `af policy override` reads only this.
    #[serde(default)]
    pub policy_envelope: Option<EnvelopePin>,
    /// §32.x `feat/1b-skill-index`: the nodes whose skills render as an
    /// index (value `index`); absent nodes are `inline`.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub skills_form: Map<String>,
    /// Skills skipped per node by manifest `skip_when` guards at `start`.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub skills_skipped: Map<Vec<SkippedSkill>>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SkippedSkill {
    pub name: String,
    pub reason: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct EnvelopePin {
    pub override_max: Map<u64>,
}

/// One `skills_placements` entry: `(name, sha256, inject_digest, angle|null)`.
pub type Placed = (String, String, String, Option<String>);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct GraphPin {
    pub id: String,
    pub version: u64,
    pub digest_source: String,
    pub digest_expanded: String,
    pub treatment_digest: String,
    pub subgraphs: Map<String>,
    pub node_types: Map<String>,
    /// Node prompt hashes plus reserved key `af-judge-rules.json` (U23-a judge rules pin).
    pub prompts: Map<String>,
    pub loader_format: String,
    #[serde(default)]
    pub source: Option<GraphSource>,
    /// A status name or `custom{cause, overlay}` (R14).
    pub eval_status: Value,
    pub selected_by: GraphSelectedBy,
    /// Canonical JSON of a custom v2 composition graph (`afdesk/5`); omitted for built-in graphs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub definition: Option<Value>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct GraphSource {
    pub path: String,
    pub blob_oid: String,
    pub last_commit: String,
    pub author: String,
}

/// Who chose the run's composition (display and measurement only, never a
/// gate input): `--composition`, the team pin, or an agent through
/// `start --route` (proposal work-type-router §3.4).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum GraphSelectedBy {
    Explicit,
    TeamPin,
    Agent,
}

/// `route.recorded` (proposal work-type-router §3.4): the agent's statement
/// of why it chose the run's composition, recorded once right after
/// `run.created` by `start --route`. Advice only — no handler of `next()`
/// reads it; whether the choice was right shows in the chosen graph's own
/// gates. `choice` and `considered` are routing-table ids (`<id>@<v>`),
/// `reason` is free text (≤ 512 B, the common secret check), `supersedes`
/// the UUIDv7 of an aborted run of the same repository (measurement link).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RouteRecorded {
    pub schema: u64,
    pub choice: String,
    pub considered: Vec<String>,
    pub reason: String,
    pub supersedes: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TeamPin {
    pub path: String,
    pub blob_oid: String,
    pub digest: String,
    pub kit_version_observed: String,
    pub profile_digest: String,
    pub final_policy_digest: String,
    pub override_sources: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SkillPin {
    pub sha256: String,
    pub tier: String,
    pub bytes: u64,
    pub inject: Vec<InjectFile>,
    pub available: Vec<String>,
    pub source: Map<Value>,
    pub eval_status: Value,
    pub shadows: Vec<String>,
    pub host_delivery: String,
    pub attached_to: Vec<AttachedTo>,
    pub locked: bool,
    pub shadowable: bool,
    /// §32.x `feat/1b-skill-index`: the companion files of a skill placed on
    /// an index node, copied at `bundle/skills/<name>/<path>`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<InjectFile>,
    /// Companion files left out (`{path, reason}`, `W-SKILL-FILES`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<SkippedFile>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub required_read: bool,
}

fn is_false(v: &bool) -> bool {
    !*v
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SkippedFile {
    pub path: String,
    pub reason: String,
}

/// One manifest `inject` file beyond SKILL.md (§33.9, 2026-10-28): its
/// path in the skill directory and its pinned bytes.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct InjectFile {
    pub path: String,
    pub sha256: String,
    pub bytes: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AttachedTo {
    pub path: String,
    pub cause: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProfilePin {
    pub stacks: Vec<StackPin>,
    pub policy: ProfilePolicy,
    pub detect_rules_digest: String,
    pub stacks_declaration_digest: String,
    /// v2.10: sha256 of the declaration projection `{stacks[].{id, profile,
    /// digest, root, provision_root, depends_on, gates_always}, policy}`.
    pub effective_digest: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct StackPin {
    pub id: String,
    pub profile: String,
    pub digest: String,
    pub root: String,
    pub provision_root: String,
    pub depends_on: Vec<String>,
    pub gates_always: bool,
    pub selected_by: StackSelectedBy,
    pub overrides_team: bool,
    pub ignored_overrides: Vec<String>,
    pub signals: Vec<String>,
    #[serde(default)]
    pub disagreement: Option<Value>,
    #[serde(default)]
    pub local_override_digest: Option<String>,
    /// The Gradle init scripts `start` pinned for this stack (§32.x
    /// feat/1a-gradle-home-provision); the key exists only when non-empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gradle_init: Vec<GradleInitPin>,
}

/// One pinned Gradle init script: the declared path, its `init.d` name and
/// the sha256 of the bytes copied to `bundle/gradle-init.<stack>.<name>`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct GradleInitPin {
    pub source: String,
    pub name: String,
    pub sha256: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StackSelectedBy {
    Team,
    Env,
    Explicit,
    Staging,
    Local,
    Auto,
    Fallback,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProfilePolicy {
    pub verify: ProfileVerifyPolicy,
    pub require_gates: RequireGates,
    #[serde(default)]
    pub require_gates_reason: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProfileVerifyPolicy {
    pub stacks: VerifyStacks,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum VerifyStacks {
    #[default]
    All,
    Affected,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RequireGates {
    Warn,
    Refuse,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RenderEmitted {
    pub invocation: String,
    #[serde(default)]
    pub attempt: Option<u64>,
    pub role: RenderRole,
    pub render_digest: String,
    pub prefix_digest: String,
    pub suffix_digest: String,
    pub prefix_bytes: u64,
    pub suffix_bytes: u64,
    pub est_tokens: u64,
    pub placement: Placement,
    pub delivery: Delivery,
    pub channel: RenderChannel,
    /// A reviewer render's suffix grade (§9 기록, #102 P2): `delivery` is
    /// the prefix's — the layer the skills are in. Absent on worker renders.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suffix_delivery: Option<Delivery>,
    pub render_ref: FileRef,
    pub prompt_ref: PromptRef,
    pub skills: Vec<RenderedSkill>,
    pub budget: RenderBudget,
    pub truncated: Vec<String>,
    pub kit_version: String,
    /// What the render's `Rework reasons` section carried (§34 r1 11, M5):
    /// seqs only, never the text. Absent when it carried none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rework_reasons: Option<ReworkReasons>,
    /// What a reviewer render's `Worker notes` section carried (§35 9).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_notes: Option<WorkerNotes>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule_config_sha256: Option<String>,
    /// Skills skipped on this node by `skip_when` applicability guards.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped_skills: Vec<SkippedSkill>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct WorkerNotes {
    #[serde(deserialize_with = "Option::deserialize")]
    pub handoff_seq: Option<Seq>,
    pub decisions: Vec<Seq>,
    pub rebuttals: u64,
    pub truncated: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct ReworkReasons {
    /// The `evidence.review{request-changes}` seqs, ascending.
    pub reviews: Vec<Seq>,
    /// The failing `evidence.verify` seqs, ascending.
    pub verify: Vec<Seq>,
    /// Review lines replaced by `[line withheld: secret_shaped]`.
    pub withheld_lines: u64,
    /// Whether any body or verify line was cut at the kit cap.
    pub truncated: bool,
    /// Failing case ids the verify lines named (§35 11); absent when none.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub failing_cases: u64,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RenderRole {
    Worker,
    Reviewer,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Placement {
    SystemAppend,
    UserMessage,
    SystemMessage,
    FooterAppend,
    StdoutPath,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Delivery {
    Guaranteed,
    Hook,
    Offered,
}

/// §8.3·§33.11 `session.compacting`: the host announced a compaction of a
/// session's context (Claude PreCompact). Observation only: a later
/// `session.generation` must follow before `retention` is `observed` again.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SessionCompacting {
    pub session_id: String,
    pub trigger: CompactTrigger,
    /// The ws spool line it was collected from (the collection watermark).
    pub line: u64,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CompactTrigger {
    Manual,
    Auto,
}

/// §33.2 (1)·§33.10 `session.generation`: a host session's context was
/// rebuilt (SessionStart `compact|resume` observed by `session-render`).
/// Ownership and task state never follow from it; never a `next()` input.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SessionGeneration {
    pub session_id: String,
    pub generation: u64,
    pub cause: GenerationCause,
    pub source: GenerationSource,
    /// The ws spool line it was collected from (the collection watermark).
    pub line: u64,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum GenerationCause {
    Compact,
    Resume,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum GenerationSource {
    Hook,
    Transcript,
}

/// §32.x `feat/1b-skill-index` `skill.read`: the host reported a read of a
/// pinned skill file of this run (Claude `PostToolUse` `Read`), collected by
/// `continue` from the ws spool `reads.jsonl`. An observation: never a
/// completion proof, a delivery grade or a `next()` input (#181).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SkillRead {
    pub invocation: String,
    #[serde(deserialize_with = "Option::deserialize")]
    pub attempt: Option<u64>,
    pub skill: String,
    /// The path in the skill directory (`SKILL.md`, an inject or companion file).
    pub file: String,
    pub sha256: String,
    #[serde(deserialize_with = "Option::deserialize")]
    pub offset: Option<u64>,
    #[serde(deserialize_with = "Option::deserialize")]
    pub limit: Option<u64>,
    pub coverage: ReadCoverage,
    pub line: u64,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ReadCoverage {
    Full,
    Partial,
}

/// §33.1 (2026-10-28) `render.submitted`: a channel handed the render
/// bytes of an attempt to the host (the bind hook after its stdout write,
/// a launcher after its argv/stdin write). Collected by `continue` from the
/// ws spool `renders.jsonl` (`line` = its line index). An observation, never
/// a completion proof (#181) and never a `next()` input.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RenderSubmitted {
    pub invocation: String,
    #[serde(deserialize_with = "Option::deserialize")]
    pub attempt: Option<u64>,
    pub channel: RenderChannel,
    pub bytes: u64,
    pub sha256: String,
    #[serde(deserialize_with = "Option::deserialize")]
    pub generation: Option<u64>,
    /// Which part was handed over (§33.13): the whole render, the whole
    /// render with the rework reasons' review bodies elided (§34 r1 7), the
    /// whole prefix with the criteria bodies elided too (#238), the
    /// variable suffix behind a render pointer, or the pointer alone; or
    /// one reference line to a render the session already holds in this
    /// context generation (§32.x `feat/1b-hooks-3`, R14).
    #[serde(default)]
    pub scope: SubmitScope,
    pub line: u64,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum SubmitScope {
    #[default]
    Full,
    ReasonsElided,
    SpecElided,
    Suffix,
    Pointer,
    Reference,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RenderChannel {
    Argv,
    SessionRender,
    ContinueContext,
    StdoutPath,
    /// §9 기록 (#102 P2): the launcher's request names the render file and
    /// the model has to read it (a Codex reviewer's layers).
    RequestedFileRead,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct FileRef {
    pub path: String,
    pub sha256: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PromptRef {
    #[serde(rename = "ref")]
    pub reference: String,
    pub sha256: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RenderedSkill {
    pub name: String,
    pub sha256: String,
    pub bytes: u64,
    pub cause: String,
    /// `index` when the render named the skill's pinned files instead of
    /// carrying them (§32.x `feat/1b-skill-index`); absent = inline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub form: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RenderBudget {
    pub per_node_max: u64,
    pub used: u64,
    pub over: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProviderError {
    pub call_id: String,
    pub kind: ProviderKind,
    pub category: ProviderCategory,
    #[serde(default)]
    pub retry_after_s: Option<u64>,
    #[serde(default)]
    pub request_id: Option<String>,
    pub observed_from: ObservedFrom,
    pub observed_at: String,
}

impl ProviderError {
    /// Whether the provider itself reported this as what ended the call
    /// (proposal parallel-fanout §10.5): an error result, a transcript API
    /// error or a Codex outage line. An `api_retry` is the CLI's own retry of a
    /// call that went on, and `exit_code` is the adapter's guess from a worker
    /// that started to answer and died (§5 rule (iv)) — a crash, not a
    /// provider report.
    pub fn provider_reported(&self) -> bool {
        self.observed_from.provider_reported()
    }
}

impl ObservedFrom {
    pub fn provider_reported(self) -> bool {
        matches!(self, Self::Result | Self::Transcript | Self::Stderr)
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ObservedFrom {
    Result,
    ApiRetry,
    ExitCode,
    Transcript,
    /// A Codex reviewer's stderr outage line (§35 14).
    Stderr,
}

/// Highest `cost.call` payload format supported by this kit (`format` omitted = v1, `2` = v2).
pub const COST_CALL_FORMAT: u64 = 2;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CallOrigin {
    Explicit,
    None,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EffortSource {
    CliReport,
    Unknown,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct EffectiveEffort<'a> {
    pub value: Option<&'a str>,
    pub source: EffortSource,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CostCallError {
    Corrupt(String),
    SchemaAhead(u64),
}

/// `cost.call` (§16.2): `null` means unobserved, never zero.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CostCall {
    pub call_id: String,
    pub kind: CostKind,
    /// `null` for host-session calls (the model is the user's, G-P11).
    #[serde(deserialize_with = "Option::deserialize")]
    pub model_requested: Option<String>,
    #[serde(default)]
    pub model_observed: Option<String>,
    #[serde(default)]
    pub fallback: Option<ModelFallback>,
    pub kit_version: String,
    #[serde(default)]
    pub effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort_origin: Option<CallOrigin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort_observed: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_origin: Option<CallOrigin>,
    #[serde(default)]
    pub input_tokens: Option<u64>,
    #[serde(default)]
    pub cache_creation_input_tokens: Option<u64>,
    #[serde(default)]
    pub cache_read_input_tokens: Option<u64>,
    #[serde(default)]
    pub output_tokens: Option<u64>,
    #[serde(default)]
    pub usd: Option<f64>,
    /// A provider-reported total when the token split is not reported
    /// (Codex reviewer `tokens used`, §21 2026-10-29).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_tokens: Option<u64>,
    /// Durable pre-spawn reservation (§16.3); omitted on old calls.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reserved_usd: Option<f64>,
    /// `false` on a managed worker call whose provider reports no USD
    /// (§16.2); absent everywhere else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usd_expected: Option<bool>,
    pub status: CostStatus,
    #[serde(default)]
    pub attempt: Option<u64>,
    #[serde(default)]
    pub node_invocation: Option<String>,
    #[serde(default)]
    pub started: Option<String>,
    #[serde(default)]
    pub ended: Option<String>,
}

impl CostCall {
    pub fn effective_effort_origin(&self) -> CallOrigin {
        self.effort_origin.unwrap_or_else(|| {
            if self.effort.is_some() {
                CallOrigin::Explicit
            } else {
                CallOrigin::None
            }
        })
    }

    pub fn effective_model_origin(&self) -> CallOrigin {
        self.model_origin.unwrap_or_else(|| {
            if self.model_requested.is_some() {
                CallOrigin::Explicit
            } else {
                CallOrigin::None
            }
        })
    }

    pub fn effective_effort(&self) -> EffectiveEffort<'_> {
        match self.effort_observed.as_deref() {
            Some(v) => EffectiveEffort {
                value: Some(v),
                source: EffortSource::CliReport,
            },
            None => EffectiveEffort {
                value: None,
                source: EffortSource::Unknown,
            },
        }
    }

    pub fn effort_drift(&self) -> bool {
        matches!(
            (self.effort.as_deref(), self.effort_observed.as_deref()),
            (Some(req), Some(obs)) if req != obs
        )
    }
}

pub fn parse_cost_call(payload: Value) -> Result<CostCall, CostCallError> {
    let Some(obj) = payload.as_object() else {
        return Err(CostCallError::Corrupt(
            "cost.call: payload is not an object".into(),
        ));
    };
    let v2_keys = ["effort_origin", "effort_observed", "model_origin"];
    match obj.get("format") {
        None => {
            for key in v2_keys {
                if obj.contains_key(key) {
                    return Err(CostCallError::Corrupt(alloc::format!(
                        "cost.call: legacy format without `format: 2` must not contain `{key}`"
                    )));
                }
            }
        }
        Some(raw) => {
            let Some(fmt) = raw.as_u64() else {
                return Err(CostCallError::Corrupt(
                    "cost.call: `format` must be a positive integer".into(),
                ));
            };
            if fmt > COST_CALL_FORMAT {
                return Err(CostCallError::SchemaAhead(fmt));
            }
            if fmt < COST_CALL_FORMAT {
                return Err(CostCallError::Corrupt(alloc::format!(
                    "cost.call: unsupported `format` {fmt} (omit for v1 or use {COST_CALL_FORMAT})"
                )));
            }
            for key in ["effort", "effort_origin", "effort_observed", "model_origin"] {
                if !obj.contains_key(key) {
                    return Err(CostCallError::Corrupt(alloc::format!(
                        "cost.call: format {COST_CALL_FORMAT} requires `{key}`"
                    )));
                }
            }
        }
    }
    let call: CostCall = serde_json::from_value(payload)
        .map_err(|e| CostCallError::Corrupt(alloc::format!("cost.call: {e}")))?;
    if call.format == Some(COST_CALL_FORMAT) {
        let want_effort = if call.effort.is_some() {
            CallOrigin::Explicit
        } else {
            CallOrigin::None
        };
        if call.effort_origin != Some(want_effort) {
            return Err(CostCallError::Corrupt(
                "cost.call: `effort_origin` disagrees with `effort` presence".into(),
            ));
        }
        let want_model = if call.model_requested.is_some() {
            CallOrigin::Explicit
        } else {
            CallOrigin::None
        };
        if call.model_origin != Some(want_model) {
            return Err(CostCallError::Corrupt(
                "cost.call: `model_origin` disagrees with `model_requested` presence".into(),
            ));
        }
        if call.effort_observed.as_deref() == Some("") {
            return Err(CostCallError::Corrupt(
                "cost.call: `effort_observed` must be non-empty when present".into(),
            ));
        }
    }
    Ok(call)
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CostKind {
    Worker,
    Reviewer,
    Router,
    Host,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ModelFallback {
    Overloaded,
    Retired,
    Safety,
    AliasResolution,
    Unknown,
}

/// `incomplete` is the pre-spawn record; collect confirms it (§16.2).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CostStatus {
    Incomplete,
    Observed,
    ObservedFromTranscript,
    Unobserved,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct LeaderObserved {
    pub observation_seq: u64,
    pub head: HeadMove,
    pub status_paths: Vec<String>,
    pub security_digest: String,
    /// The digest of the reported leader status (the status-axis report an
    /// `approval.leader_drift_ack` approves).
    pub report_digest: String,
    /// The HEAD-axis classification the observation computed against the
    /// last accepted observation (§7.2 (a)–(d)); absent = an allowed move.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_drift: Option<crate::taxonomy::HeadDriftKind>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct HeadMove {
    pub old: String,
    pub new: String,
    #[serde(default)]
    pub branch: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ToolchainObserved {
    pub tool: String,
    pub path: String,
    pub digest: String,
    #[serde(default)]
    pub version: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct LeaderFfSkipped {
    pub reason: LeaderFfSkipReason,
}

/// Why `leader_ff: on_done` skipped the fast-forward (design §7.4, closed
/// enum since v2.10.8 — no free text reaches the ledger here).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LeaderFfSkipReason {
    /// The leader HEAD is no longer the run's `integration_base_oid`.
    LeaderMoved,
    /// The fast-forward would carry another run's commits.
    OtherRunCommits,
    /// The `update-ref` old-OID CAS lost.
    CasLost,
    /// The leader HEAD is no branch (§32.x feat/1b-multi 3).
    DetachedHead,
    /// The leader's index or working tree could not follow without touching
    /// the user's bytes; the ref was moved back (§32.x feat/1b-multi 3).
    LeaderDirty,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ApprovalSpecItem {
    pub spec_id: String,
    pub item_digest: String,
    pub spec_rev: u64,
    pub authorized_by: AuthorizedBy,
    pub recorded_by: RecordedBy,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ApprovalLeaderDriftAck {
    pub authorized_by: AuthorizedBy,
    pub recorded_by: RecordedBy,
    pub observation_seq: u64,
    pub report_digest: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ApprovalRevisionCapAck {
    pub authorized_by: AuthorizedBy,
    pub recorded_by: RecordedBy,
    pub revision_count: u64,
    pub delta_digest: String,
}

/// `approval.findings` (proposal `figure-out-graph.md` §3.4·§4): a person's
/// `continue --approve|--reject <token>` at a figure-out `decide` node — the
/// token was bound to `display_sha256`, the digest of the report shown. A
/// reject reason is checked like every free string and kept outside the
/// ledger; the ledger holds its digest only.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ApprovalFindings {
    pub decision: ApproveOrReject,
    pub node_invocation: String,
    pub display_sha256: String,
    pub authorized_by: AuthorizedBy,
    pub recorded_by: RecordedBy,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_sha256: Option<String>,
}

/// Stage-5 `approval.<kind>{decision: approve|reject}`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ApprovalDecision {
    pub decision: ApproveOrReject,
    pub node_invocation: String,
    pub display_digest: String,
    pub authorized_by: AuthorizedBy,
    pub recorded_by: RecordedBy,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ApproveOrReject {
    Approve,
    Reject,
}

// --- the closed type set ------------------------------------------------------------------

/// One validated payload per record type. Records are parsed once per
/// read and never copied in bulk, so variant size differences are accepted.
#[derive(Clone, Debug, PartialEq)]
#[allow(clippy::large_enum_variant)]
pub enum Payload {
    CommandApplied(CommandApplied),
    RunCreated(RunCreated),
    SpecBaselined(SpecBaselined),
    SpecDeltaConfirmed(SpecDeltaConfirmed),
    SpecObserved(SpecObserved),
    SpecChecked(SpecChecked),
    PlanProposed(PlanProposed),
    PlanValidated(PlanValidated),
    PlanRejected(PlanRejected),
    TaskReady(Empty),
    WsAllocated(WsAllocated),
    WsReleased(WsReleased),
    WsObserved(WsObserved),
    WsLockCleared(WsLockCleared),
    BundleObserved(BundleObserved),
    LeaderUnmeasured(LeaderUnmeasured),
    AttemptReserved(AttemptReserved),
    AttemptCancelled(AttemptCancelled),
    WorkerStarted(WorkerStarted),
    ManagedAllocated(ManagedAllocated),
    ManagedStarted(ManagedStarted),
    ManagedStopped(ManagedStopped),
    ManagedCollected(ManagedCollected),
    ManagedApplied(ManagedApplied),
    WorkerTurnStarted(WorkerTurn),
    WorkerTurnEnded(WorkerTurn),
    WorkerExited(WorkerExited),
    EvidenceCommand(EvidenceCommand),
    EvidenceVerify(EvidenceVerify),
    EvidenceTestFirst(EvidenceTestFirst),
    EvidenceContract(EvidenceContract),
    EvidenceFindings(EvidenceFindings),
    EvidenceSpec(EvidenceSpec),
    EvidenceReview(EvidenceReview),
    EvidenceTree(EvidenceTree),
    EvidenceIntegrity(EvidenceIntegrity),
    EvidenceExec(EvidenceExec),
    EvidenceCi(EvidenceCi),
    TaskEvidenced(TaskEvidenced),
    TaskFailed(TaskFailed),
    TaskUnknown(TaskUnknown),
    TaskPublished(TaskPublished),
    IntegrationMerged(IntegrationMerged),
    IntegrationConflict(IntegrationConflict),
    FanOutJoined(Empty),
    NodeEntered(NodeEntered),
    EdgeTaken(EdgeTaken),
    NodeAdopted(NodeAdopted),
    RunBlocked(Blocked),
    RunDone(RunDone),
    RunAborted(RunAborted),
    RunPaused(RunPaused),
    RunResumed(RunResumed),
    HandoffWritten(HandoffWritten),
    PolicyPinned(crate::policy::Limits),
    PolicyOverride(PolicyOverride),
    BundlePinned(BundlePinned),
    RenderEmitted(RenderEmitted),
    RenderSubmitted(RenderSubmitted),
    SkillRead(SkillRead),
    SessionGeneration(SessionGeneration),
    SessionCompacting(SessionCompacting),
    ProviderError(ProviderError),
    CostCall(CostCall),
    LeaderObserved(LeaderObserved),
    ToolchainObserved(ToolchainObserved),
    LeaderFfSkipped(LeaderFfSkipped),
    ApprovalSpecItem(ApprovalSpecItem),
    ApprovalLeaderDriftAck(ApprovalLeaderDriftAck),
    ApprovalRevisionCapAck(ApprovalRevisionCapAck),
    ApprovalFindings(ApprovalFindings),
    ApprovalDecision(ApprovalDecision),
    DecisionOpened(DecisionOpened),
    ApprovalUserDecision(ApprovalUserDecision),
    RouteRecorded(RouteRecorded),
}

macro_rules! record_types {
    ($( $name:literal => $variant:ident ),* $(,)?) => {
        /// Every record type name of schema 1 (stage-5 `approval.<kind>` aside).
        pub const RECORD_TYPES: &[&str] = &["run.blocked", $($name),*];

        fn parse_known(kind: &str, payload: Value) -> Option<Result<Payload, String>> {
            Some(match kind {
                "run.blocked" => Blocked::from_payload(payload).map(Payload::RunBlocked),
                $($name => serde_json::from_value(payload)
                    .map(Payload::$variant)
                    .map_err(|e| alloc::format!("{e}")),)*
                _ => return None,
            })
        }
    };
}

record_types! {
    "run.created" => RunCreated,
    "spec.baselined" => SpecBaselined,
    "spec.delta_confirmed" => SpecDeltaConfirmed,
    "spec.observed" => SpecObserved,
    "spec.checked" => SpecChecked,
    "plan.proposed" => PlanProposed,
    "plan.validated" => PlanValidated,
    "plan.rejected" => PlanRejected,
    "task.ready" => TaskReady,
    "ws.allocated" => WsAllocated,
    "ws.released" => WsReleased,
    "ws.observed" => WsObserved,
    "ws.lock_cleared" => WsLockCleared,
    "bundle.observed" => BundleObserved,
    "leader.unmeasured" => LeaderUnmeasured,
    "attempt.reserved" => AttemptReserved,
    "attempt.cancelled" => AttemptCancelled,
    "worker.started" => WorkerStarted,
    "managed.allocated" => ManagedAllocated,
    "managed.started" => ManagedStarted,
    "managed.stopped" => ManagedStopped,
    "managed.collected" => ManagedCollected,
    "managed.applied" => ManagedApplied,
    "worker.turn_started" => WorkerTurnStarted,
    "worker.turn_ended" => WorkerTurnEnded,
    "worker.exited" => WorkerExited,
    "evidence.command" => EvidenceCommand,
    "evidence.verify" => EvidenceVerify,
    "evidence.test_first" => EvidenceTestFirst,
    "evidence.contract" => EvidenceContract,
    "evidence.findings" => EvidenceFindings,
    "evidence.spec" => EvidenceSpec,
    "evidence.review" => EvidenceReview,
    "evidence.tree" => EvidenceTree,
    "evidence.integrity" => EvidenceIntegrity,
    "evidence.exec" => EvidenceExec,
    "evidence.ci" => EvidenceCi,
    "task.evidenced" => TaskEvidenced,
    "task.failed" => TaskFailed,
    "task.unknown" => TaskUnknown,
    "task.published" => TaskPublished,
    "command.applied" => CommandApplied,
    "integration.merged" => IntegrationMerged,
    "integration.conflict" => IntegrationConflict,
    "fan_out.joined" => FanOutJoined,
    "node.entered" => NodeEntered,
    "edge.taken" => EdgeTaken,
    "node.adopted" => NodeAdopted,
    "run.done" => RunDone,
    "run.aborted" => RunAborted,
    "run.paused" => RunPaused,
    "run.resumed" => RunResumed,
    "handoff.written" => HandoffWritten,
    "policy.pinned" => PolicyPinned,
    "policy.override" => PolicyOverride,
    "bundle.pinned" => BundlePinned,
    "render.emitted" => RenderEmitted,
    "render.submitted" => RenderSubmitted,
    "skill.read" => SkillRead,
    "session.generation" => SessionGeneration,
    "session.compacting" => SessionCompacting,
    "provider.error" => ProviderError,
    "cost.call" => CostCall,
    "leader.observed" => LeaderObserved,
    "toolchain.observed" => ToolchainObserved,
    "leader_ff.skipped" => LeaderFfSkipped,
    "approval.spec_item" => ApprovalSpecItem,
    "approval.leader_drift_ack" => ApprovalLeaderDriftAck,
    "approval.revision_cap_ack" => ApprovalRevisionCapAck,
    "approval.findings" => ApprovalFindings,
    "decision.opened" => DecisionOpened,
    "approval.user_decision" => ApprovalUserDecision,
    "route.recorded" => RouteRecorded,
}

fn is_approval_kind(kind: &str) -> bool {
    kind.strip_prefix("approval.").is_some_and(|name| {
        !name.is_empty()
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    })
}

/// Validate `payload` against the schema of record type `kind`.
pub fn parse_payload(kind: &str, payload: Value) -> Result<Payload, String> {
    if !payload.is_object() {
        return Err(alloc::format!("{kind}: payload is not an object"));
    }
    if kind == "cost.call" {
        return parse_cost_call(payload)
            .map(Payload::CostCall)
            .map_err(|e| match e {
                CostCallError::Corrupt(detail) => detail,
                CostCallError::SchemaAhead(fmt) => {
                    alloc::format!("cost.call: schema_ahead format {fmt}")
                }
            });
    }
    let parsed = match parse_known(kind, payload.clone()) {
        Some(result) => result,
        None if is_approval_kind(kind) => serde_json::from_value(payload)
            .map(Payload::ApprovalDecision)
            .map_err(|e| alloc::format!("{e}")),
        None => return Err(alloc::format!("unknown record type {kind:?}")),
    };
    parsed.map_err(|err| alloc::format!("{kind}: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn record_type_names_are_unique_and_sorted_by_family() {
        let mut names: Vec<&str> = RECORD_TYPES.to_vec();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), RECORD_TYPES.len());
    }

    #[test]
    fn unknown_payload_keys_are_rejected() {
        let err = parse_payload("task.failed", json!({"cause": "max_turns", "x": 1})).unwrap_err();
        assert!(err.contains("unknown field"), "{err}");
        assert!(parse_payload("task.failed", json!({"cause": "max_turns"})).is_ok());
        assert!(parse_payload("task.ready", json!({"a": 1})).is_err());
        assert!(parse_payload("task.ready", json!([])).is_err());
    }

    #[test]
    fn evidence_verify_observations_are_typed_and_omitted_when_empty() {
        let mut body = json!({
            "sha": "s", "tree_hash": "t", "result": "green", "reason": null,
            "stack_id": "web", "flaky": false, "rerun_seq": null,
            "receipt": {"sha256": "digest", "bytes": 1},
        });
        let before = crate::ledger::canonical(&body);
        let round_trip = |body: &Value| {
            let Payload::EvidenceVerify(verify) =
                parse_payload("evidence.verify", body.clone()).unwrap()
            else {
                panic!("expected evidence.verify");
            };
            crate::ledger::canonical(&serde_json::to_value(verify).unwrap())
        };
        assert_eq!(round_trip(&body), before);
        body["observed"] = json!([]);
        assert_eq!(round_trip(&body), before);
        body["observed"] = json!([{"gate": "e2e", "outcome": "fail", "flaky": null}]);
        assert_eq!(round_trip(&body), crate::ledger::canonical(&body));
        body["observed"][0]["detail"] = json!("unexpected");
        assert!(parse_payload("evidence.verify", body.clone()).is_err());
        body["observed"] = json!([{"gate": "e2e", "outcome": "incomplete", "flaky": null}]);
        assert!(parse_payload("evidence.verify", body).is_err());
    }

    #[test]
    fn stage5_approval_kinds_parse_and_bad_names_do_not() {
        let body = json!({
            "decision": "approve", "node_invocation": "i9", "display_digest": "d",
            "authorized_by": {"kind": "human", "channel": "chat"},
            "recorded_by": {"kind": "agent"},
        });
        assert!(parse_payload("approval.merge", body.clone()).is_ok());
        assert!(parse_payload("approval.", body.clone()).is_err());
        assert!(parse_payload("approval.Merge", body).is_err());
    }

    #[test]
    fn findings_records_parse_closed_and_keep_pr_done_bytes() {
        let findings = json!({
            "node_invocation": "i3", "sha": "b", "blob_oid": null, "bytes": 0, "sha256": null,
            "outside_paths": 2, "unbound": ["code_changed", "missing"],
        });
        assert!(parse_payload("evidence.findings", findings.clone()).is_ok());
        let mut unknown = findings.clone();
        unknown["unbound"] = json!(["looks_fine"]);
        assert!(parse_payload("evidence.findings", unknown).is_err());
        let mut keyless = findings;
        keyless.as_object_mut().unwrap().remove("blob_oid");
        assert!(parse_payload("evidence.findings", keyless).is_err());
        let approval = json!({
            "decision": "reject", "node_invocation": "i4", "display_sha256": "d",
            "authorized_by": {"kind": "human", "channel": "chat"},
            "recorded_by": {"kind": "agent"}, "text_sha256": "t",
        });
        assert!(matches!(
            parse_payload("approval.findings", approval),
            Ok(Payload::ApprovalFindings(_))
        ));
        // The pr done keeps its bytes: no disposition key is written.
        let done: RunDone = serde_json::from_value(json!({"sha": "s"})).unwrap();
        assert_eq!(serde_json::to_value(&done).unwrap(), json!({"sha": "s"}));
        let report = RunDone {
            sha: "s".into(),
            disposition: Some(DoneDisposition::Report),
        };
        assert_eq!(
            serde_json::to_value(&report).unwrap(),
            json!({"sha": "s", "disposition": "report"})
        );
    }

    #[test]
    fn route_recorded_is_a_closed_record_and_agent_is_a_selection() {
        let route = json!({"schema": 1, "choice": "bugfix@1", "considered": ["core-stage1@1", "bugfix@1"],
            "reason": "a reproducible defect", "supersedes": null});
        let Ok(Payload::RouteRecorded(parsed)) = parse_payload("route.recorded", route.clone())
        else {
            panic!("route.recorded parses");
        };
        assert_eq!(serde_json::to_value(&parsed).unwrap(), route);
        let mut extra = route.clone();
        extra["confidence"] = json!(0.9);
        assert!(parse_payload("route.recorded", extra).is_err());
        let mut wrong = route;
        wrong["considered"] = json!("bugfix@1");
        assert!(parse_payload("route.recorded", wrong).is_err());
        assert_eq!(
            serde_json::from_value::<GraphSelectedBy>(json!("agent")).unwrap(),
            GraphSelectedBy::Agent
        );
        assert!(serde_json::from_value::<GraphSelectedBy>(json!("router")).is_err());
    }

    #[test]
    fn entry_cause_is_a_word_or_a_tagged_number() {
        let start: EntryCause = serde_json::from_value(json!("start")).unwrap();
        assert_eq!(start, EntryCause::Start);
        let inst: EntryCause = serde_json::from_value(json!({"instance": 4})).unwrap();
        assert_eq!(inst, EntryCause::Instance(4));
        assert!(serde_json::from_value::<EntryCause>(json!("instance")).is_err());
    }

    #[test]
    fn evidence_review_and_render_emitted_optional_fields_are_backward_compatible() {
        let legacy_review = json!({
            "sha": "s1",
            "tree_hash": "t1",
            "verdict": "approve",
            "reviewer": "claude",
            "angle": "correctness",
            "provenance": {
                "provider_path": "/bin/claude",
                "provider_version": "1",
                "provider_digest": "d",
                "template_digest": "td",
                "render_format": "1",
                "managed_hooks_present": null
            }
        });
        let Ok(Payload::EvidenceReview(parsed)) =
            parse_payload("evidence.review", legacy_review.clone())
        else {
            panic!("legacy evidence.review parses");
        };
        assert_eq!(parsed.coverage, None);
        assert_eq!(parsed.grounding, None);
        assert_eq!(parsed.angles, None);
        assert!(!parsed.review_limit_reached);
        assert_eq!(parsed.review_limit_reason, None);
        assert_eq!(serde_json::to_value(&parsed).unwrap(), legacy_review);

        let mut extended = legacy_review;
        extended["coverage"] = json!({
            "total": 2,
            "reviewed": 2,
            "skipped": 0,
            "unmentioned": 0,
            "excluded": 1,
            "terminal_state": "complete",
            "require_full_coverage": true
        });
        extended["grounding"] = json!({
            "findings_total": 1,
            "findings_grounded": 1,
            "findings_relocated": 0,
            "findings_ungrounded": 0,
            "contradiction_overridden": false
        });
        extended["angles"] = json!(["correctness", "security"]);
        extended["review_limit_reached"] = json!(true);
        extended["review_limit_reason"] = json!("max_budget_usd");
        let Ok(Payload::EvidenceReview(ext)) = parse_payload("evidence.review", extended.clone())
        else {
            panic!("extended evidence.review parses");
        };
        assert_eq!(serde_json::to_value(&ext).unwrap(), extended);

        let legacy_render = json!({
            "invocation": "i1",
            "attempt": null,
            "role": "reviewer",
            "render_digest": "d",
            "prefix_digest": "d",
            "suffix_digest": "d",
            "prefix_bytes": 10,
            "suffix_bytes": 20,
            "est_tokens": 5,
            "placement": "system_append",
            "delivery": "guaranteed",
            "channel": "argv",
            "render_ref": {"path": "runs/r/render/a.md", "sha256": "d"},
            "prompt_ref": {"ref": "templates/_shared/review/correctness.md", "sha256": "d"},
            "skills": [],
            "budget": {"per_node_max": 1024, "used": 0, "over": false},
            "truncated": [],
            "kit_version": "2.0.0-alpha.2"
        });
        let Ok(Payload::RenderEmitted(rem)) =
            parse_payload("render.emitted", legacy_render.clone())
        else {
            panic!("legacy render.emitted parses");
        };
        assert_eq!(rem.rule_config_sha256, None);
        assert_eq!(serde_json::to_value(&rem).unwrap(), legacy_render);
    }

    #[test]
    fn render_emitted_placement_accepts_system_message_and_nothing_unknown() {
        let render = |placement: &str| {
            json!({
                "invocation": "i1", "attempt": null, "role": "worker", "render_digest": "d",
                "prefix_digest": "d", "suffix_digest": "d", "prefix_bytes": 10, "suffix_bytes": 20,
                "est_tokens": 5, "placement": placement, "delivery": "offered", "channel": "stdout_path",
                "render_ref": {"path": "runs/r/render/a.md", "sha256": "d"},
                "prompt_ref": {"ref": "prompts/work.md", "sha256": "d"}, "skills": [],
                "budget": {"per_node_max": 1024, "used": 0, "over": false}, "truncated": [],
                "kit_version": "2.0.0-alpha.2"
            })
        };
        for placement in [
            "system_append",
            "user_message",
            "system_message",
            "footer_append",
            "stdout_path",
        ] {
            let Ok(Payload::RenderEmitted(parsed)) =
                parse_payload("render.emitted", render(placement))
            else {
                panic!("{placement} parses");
            };
            assert_eq!(serde_json::to_value(&parsed).unwrap(), render(placement));
        }
        for bad in ["system", "SystemMessage", "developer_message", ""] {
            assert!(
                parse_payload("render.emitted", render(bad)).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn cost_call_v1_v2_boundaries_origins_effective_effort_and_schema_ahead() {
        // R8: legacy v1 without `format` reads cleanly; origins derived, effective effort unknown.
        let v1_explicit = json!({
            "call_id": "c1", "kind": "reviewer", "model_requested": "claude-sonnet-5-5",
            "kit_version": "2.0.0-alpha.2", "effort": "high", "status": "observed"
        });
        let call = parse_cost_call(v1_explicit).expect("v1 explicit parses");
        assert_eq!(call.format, None);
        assert_eq!(call.effective_effort_origin(), CallOrigin::Explicit);
        assert_eq!(call.effective_model_origin(), CallOrigin::Explicit);
        assert_eq!(
            call.effective_effort(),
            EffectiveEffort {
                value: None,
                source: EffortSource::Unknown
            }
        );
        assert!(!call.effort_drift());

        let v1_none = json!({
            "call_id": "c2", "kind": "host", "model_requested": null,
            "kit_version": "2.0.0-alpha.2", "effort": null, "status": "unobserved"
        });
        let call_none = parse_cost_call(v1_none).expect("v1 none parses");
        assert_eq!(call_none.effective_effort_origin(), CallOrigin::None);
        assert_eq!(call_none.effective_model_origin(), CallOrigin::None);
        assert_eq!(call_none.effective_effort().source, EffortSource::Unknown);
        assert_eq!(call_none.effective_effort().value, None);

        // R4b, R9, R10: v2 effective effort NEVER copies requested effort; drift derived only on observed mismatch.
        let v2_unobs = json!({
            "call_id": "c3", "kind": "worker", "model_requested": "claude-sonnet-5-5",
            "kit_version": "2.0.0-alpha.2", "effort": "high", "status": "incomplete",
            "format": 2, "effort_origin": "explicit", "effort_observed": null, "model_origin": "explicit"
        });
        let c3 = parse_cost_call(v2_unobs).expect("v2 unobserved");
        assert_eq!(
            c3.effective_effort(),
            EffectiveEffort {
                value: None,
                source: EffortSource::Unknown
            }
        );
        assert!(!c3.effort_drift());

        let v2_drift = json!({
            "call_id": "c4", "kind": "reviewer", "model_requested": "claude-opus-5-5",
            "kit_version": "2.0.0-alpha.2", "effort": "high", "status": "observed",
            "format": 2, "effort_origin": "explicit", "effort_observed": "medium", "model_origin": "explicit"
        });
        let c4 = parse_cost_call(v2_drift).expect("v2 cli_report");
        assert_eq!(
            c4.effective_effort(),
            EffectiveEffort {
                value: Some("medium"),
                source: EffortSource::CliReport
            }
        );
        assert!(c4.effort_drift());

        // R14(a): format=2 missing any required v2 key -> Corrupt.
        for drop_key in ["effort", "effort_origin", "effort_observed", "model_origin"] {
            let mut m = json!({
                "call_id": "cx", "kind": "host", "model_requested": null,
                "kit_version": "x", "effort": null, "status": "incomplete",
                "format": 2, "effort_origin": "none", "effort_observed": null, "model_origin": "none"
            });
            m.as_object_mut().unwrap().remove(drop_key);
            assert!(
                matches!(parse_cost_call(m), Err(CostCallError::Corrupt(_))),
                "missing {drop_key} must be Corrupt"
            );
        }

        // R14(b): legacy v1 (no format) with any v2 key -> Corrupt.
        for bad_pair in [
            ("effort_origin", json!("none")),
            ("effort_observed", json!(null)),
            ("model_origin", json!("none")),
        ] {
            let mut m = json!({
                "call_id": "cx", "kind": "host", "model_requested": null,
                "kit_version": "x", "effort": null, "status": "incomplete"
            });
            m[bad_pair.0] = bad_pair.1;
            assert!(
                matches!(parse_cost_call(m), Err(CostCallError::Corrupt(_))),
                "v1 with {} must be Corrupt",
                bad_pair.0
            );
        }

        // R14(c): invalid format values (0, 1, -1, string, float, bool, null) -> Corrupt.
        for bad_fmt in [
            json!(0),
            json!(1),
            json!(-1),
            json!("2"),
            json!(2.5),
            json!(true),
            json!(null),
        ] {
            let m = json!({
                "call_id": "cx", "kind": "host", "model_requested": null,
                "kit_version": "x", "effort": null, "status": "incomplete",
                "format": bad_fmt, "effort_origin": "none", "effort_observed": null, "model_origin": "none"
            });
            assert!(
                matches!(parse_cost_call(m), Err(CostCallError::Corrupt(_))),
                "format={bad_fmt} must be Corrupt"
            );
        }

        // R14(d): enum/type/consistency mismatches -> Corrupt.
        for bad_case in [
            json!({"call_id": "cx", "kind": "host", "model_requested": null, "kit_version": "x", "effort": null, "status": "incomplete", "format": 2, "effort_origin": "auto", "effort_observed": null, "model_origin": "none"}),
            json!({"call_id": "cx", "kind": "host", "model_requested": null, "kit_version": "x", "effort": null, "status": "incomplete", "format": 2, "effort_origin": "explicit", "effort_observed": null, "model_origin": "none"}),
            json!({"call_id": "cx", "kind": "host", "model_requested": null, "kit_version": "x", "effort": "high", "status": "incomplete", "format": 2, "effort_origin": "none", "effort_observed": null, "model_origin": "none"}),
            json!({"call_id": "cx", "kind": "host", "model_requested": null, "kit_version": "x", "effort": null, "status": "incomplete", "format": 2, "effort_origin": "none", "effort_observed": null, "model_origin": "explicit"}),
            json!({"call_id": "cx", "kind": "worker", "model_requested": "claude-sonnet-5-5", "kit_version": "x", "effort": null, "status": "incomplete", "format": 2, "effort_origin": "none", "effort_observed": null, "model_origin": "none"}),
            json!({"call_id": "cx", "kind": "host", "model_requested": null, "kit_version": "x", "effort": null, "status": "incomplete", "format": 2, "effort_origin": "none", "effort_observed": "", "model_origin": "none"}),
        ] {
            assert!(
                matches!(
                    parse_cost_call(bad_case.clone()),
                    Err(CostCallError::Corrupt(_))
                ),
                "invalid v2 must be Corrupt: {bad_case}"
            );
        }

        // R14(e): format > COST_CALL_FORMAT -> SchemaAhead (NOT Corrupt), including in ledger::read.
        let ahead_payload = json!({
            "call_id": "c9", "kind": "host", "model_requested": null,
            "kit_version": "x", "effort": null, "status": "incomplete",
            "format": 3, "effort_origin": "none", "effort_observed": null, "model_origin": "none"
        });
        assert_eq!(
            parse_cost_call(ahead_payload.clone()),
            Err(CostCallError::SchemaAhead(3))
        );
        let run = "0192f3a4-5b6c-7000-8000-000000000099";
        let created = json!({
            "ts": "t", "type": "run.created", "run": run, "schema": 1,
            "actor": {"kind": "controller"},
            "payload": {
                "kit_version": "x", "render_format": "r", "pricing_digest": "d",
                "prompt_protocol_digest": "d", "providers": [],
                "host_compat": {"host": "claude", "registered": true, "roles": []},
                "enforcement": "none", "integration_base_oid": "a",
                "cost": {"coverage": "c"}, "security_digest": "S"
            }
        })
        .as_object()
        .unwrap()
        .clone();
        let mut bytes = crate::ledger::seal_genesis(run, created).unwrap();
        let mut next_rec = json!({
            "seq": 2, "ts": "t", "type": "cost.call", "run": run, "schema": 1,
            "actor": {"kind": "controller"}, "payload": ahead_payload,
            "prev_hash": crate::ledger::read(&bytes, run).ledger.tail_hash()
        })
        .as_object()
        .unwrap()
        .clone();
        let h =
            crate::ledger::sha256_hex(&crate::ledger::canonical(&Value::Object(next_rec.clone())));
        next_rec.insert("hash".into(), Value::String(h));
        let mut line = crate::ledger::canonical(&Value::Object(next_rec));
        line.push(b'\n');
        bytes.extend_from_slice(&line);
        let parsed = crate::ledger::read(&bytes, run);
        assert_eq!(
            parsed.error,
            Some(crate::ledger::ReadError::SchemaAhead { line: 2, schema: 3 })
        );
    }

    #[test]
    fn worker_records_are_additive_and_old_records_keep_their_bytes() {
        let round_trip = |kind: &str, body: &Value| {
            let value = match parse_payload(kind, body.clone()).unwrap() {
                Payload::RunCreated(p) => serde_json::to_value(p),
                Payload::ManagedStarted(p) => serde_json::to_value(p),
                Payload::CostCall(p) => serde_json::to_value(p),
                other => panic!("unexpected payload {other:?}"),
            };
            value.unwrap()
        };
        let mut created = json!({
            "kit_version": "x", "render_format": "r", "pricing_digest": "d",
            "prompt_protocol_digest": "d", "providers": [],
            "host_compat": {"host": "generic", "registered": true, "roles": []},
            "enforcement": "none", "integration_base_oid": "a", "cost": {"coverage": "c"},
        });
        assert!(round_trip("run.created", &created).get("worker").is_none());
        for worker in [
            json!({"provider": "p", "path": "managed", "model": "m", "model_origin": "requested"}),
            json!({"provider": "p", "path": "attached", "model": null, "model_origin": "provider_default"}),
        ] {
            created["worker"] = worker.clone();
            assert_eq!(round_trip("run.created", &created)["worker"], worker);
        }
        for (key, bad) in [
            ("path", json!("remote")),
            ("model_origin", json!("observed")),
            ("extra", json!(1)),
        ] {
            let mut damaged = created.clone();
            damaged["worker"][key] = bad;
            assert!(parse_payload("run.created", damaged).is_err(), "{key}");
        }
        created["worker"].as_object_mut().unwrap().remove("model");
        assert!(parse_payload("run.created", created).is_err());

        let mut started = json!({
            "generation": 1, "invocation": "i1", "attempt": 1, "provider": "p",
            "model_requested": "m", "provider_path": "/tool", "provider_version": "1",
            "provider_digest": "d", "argv_digest": "d", "boot_epoch": "boot",
            "namespace_dev": 1, "namespace_ino": 2, "supervisor_pid": 41, "supervisor_start": 7,
        });
        assert_eq!(round_trip("managed.started", &started), started);
        started["model_requested"] = Value::Null;
        assert_eq!(round_trip("managed.started", &started), started);
        started.as_object_mut().unwrap().remove("model_requested");
        assert!(parse_payload("managed.started", started).is_err());

        let mut call = json!({
            "call_id": "c1", "kind": "worker", "model_requested": null,
            "kit_version": "x", "effort": null, "status": "incomplete",
        });
        assert!(round_trip("cost.call", &call).get("usd_expected").is_none());
        call["usd_expected"] = json!(false);
        assert_eq!(round_trip("cost.call", &call)["usd_expected"], false);
    }

    #[test]
    fn graph_pin_definition_is_optional_and_omitted_for_builtins() {
        let builtin_json = json!({
            "id": "core-stage1",
            "version": 1,
            "digest_source": "a",
            "digest_expanded": "b",
            "treatment_digest": "c",
            "subgraphs": {},
            "node_types": {},
            "prompts": {},
            "loader_format": "1",
            "source": null,
            "eval_status": "candidate",
            "selected_by": "explicit"
        });
        let parsed: GraphPin = serde_json::from_value(builtin_json.clone()).unwrap();
        assert_eq!(parsed.definition, None);
        let serialized = serde_json::to_value(&parsed).unwrap();
        assert_eq!(serialized, builtin_json);
        assert!(serialized.get("definition").is_none());

        let def = crate::graph::core_stage1().to_value();
        let mut custom_json = builtin_json;
        custom_json["definition"] = def.clone();
        let custom: GraphPin = serde_json::from_value(custom_json).unwrap();
        assert_eq!(custom.definition, Some(def));
        assert!(
            serde_json::to_value(&custom)
                .unwrap()
                .get("definition")
                .is_some()
        );
    }
}
