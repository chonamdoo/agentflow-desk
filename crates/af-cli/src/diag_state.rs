use std::fs;
use std::path::Path;

use af_core::graph::Kind;
use af_core::ledger::Record;
use af_core::record::{ManagedStopped, Payload};
use af_core::{Blocked, Decision, Verdict};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthoritativeSource {
    RunLedger,
    ControlLedger,
    AbortIntent,
    AbortedJson,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticClassification {
    ReplayConsistentContractSatisfied,
    ReplayConsistentContractPending,
    ReplayDivergent,
    IntegrityDamaged,
    EnvUnavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecoveryClassification {
    NotApplicable,
    NormalRecovery,
    StalledRecovery,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RootCause {
    EnvUnavailable,
    CodeDefect,
    IntegrityDamaged,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StateDiagnosis {
    pub authoritative_source: AuthoritativeSource,
    pub source_path: String,
    pub source_seq: Option<u64>,
    pub source_hash: Option<String>,
    pub pinned_graph: Option<String>,
    pub work_sha: Option<String>,
    pub expected_contract: String,
    pub actual_edge: String,
    pub actual_reason: String,
    pub diagnostic_classification: DiagnosticClassification,
    pub recovery_classification: RecoveryClassification,
    pub recorded_verify_status: Option<String>,
    pub confirmed_root_cause: RootCause,
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostAbsenceVerdict {
    ConfirmedHookNotInvoked,
    HookSpawnFailed,
    HostUnobserved,
    NoConclusion,
}

#[cfg(test)]
pub fn classify_host_absence(
    host_tool_completed: bool,
    host_audit_hook_invoked: Option<bool>,
    host_spawn_error: bool,
    has_diag_events: bool,
) -> HostAbsenceVerdict {
    if host_spawn_error {
        return HostAbsenceVerdict::HookSpawnFailed;
    }
    if host_tool_completed && host_audit_hook_invoked == Some(false) {
        return HostAbsenceVerdict::ConfirmedHookNotInvoked;
    }
    if !host_tool_completed && !has_diag_events {
        return HostAbsenceVerdict::HostUnobserved;
    }
    HostAbsenceVerdict::NoConclusion
}

pub fn refused_receipt_reason(s: &ManagedStopped) -> Option<&'static str> {
    if s.interrupted {
        Some("receipt_interrupted")
    } else if s.escaped {
        Some("receipt_escaped")
    } else if s.output_truncated {
        Some("receipt_output_truncated")
    } else if s.spawn_errno.is_some() {
        Some("receipt_spawn_errno")
    } else {
        None
    }
}

fn branch_resolved(records: &[Record], task: &str, attempt: u64) -> bool {
    records.iter().any(|r| {
        r.task.as_deref() == Some(task)
            && r.attempt == Some(attempt)
            && matches!(
                r.payload,
                Payload::TaskFailed(_) | Payload::TaskPublished(_) | Payload::TaskUnknown(_)
            )
    })
}

pub fn classify_recovery_contrast(
    records: &[Record],
) -> (RecoveryClassification, Option<&'static str>) {
    let state = af_core::next::fold(records);
    let decision = state.decide();
    let is_fanout = state
        .graph()
        .is_some_and(|g| g.graph.nodes.iter().any(|n| n.kind == Kind::FanOut));
    if !is_fanout || decision != Decision::Blocked(Blocked::UnknownUnresolved) {
        return (RecoveryClassification::NotApplicable, None);
    }
    if af_core::recovery::managed_unknown(records) {
        return (RecoveryClassification::NotApplicable, None);
    }

    let mut collectible = false;
    let mut refused_reason: Option<&'static str> = None;

    for r in records {
        let Payload::ManagedAllocated(a) = &r.payload else {
            continue;
        };
        let Some(task) = r.task.as_deref() else {
            continue;
        };
        if branch_resolved(records, task, a.attempt) {
            continue;
        }
        let latest = records.iter().rev().find_map(|s| match &s.payload {
            Payload::ManagedAllocated(x) if s.task.as_deref() == Some(task) => Some(x.attempt),
            _ => None,
        }) == Some(a.attempt);
        if !latest || state.generation_kept(task, r.seq) != Some(true) {
            continue;
        }
        for s in records {
            if s.task.as_deref() != Some(task) {
                continue;
            }
            if let Payload::ManagedStopped(ms) = &s.payload
                && ms.quiescent
                && ms.attempt == a.attempt
                && ms.invocation == a.invocation
                && ms.generation == a.generation
            {
                if ms.collector_accepts() {
                    collectible = true;
                } else if refused_reason.is_none() {
                    refused_reason = refused_receipt_reason(ms);
                }
            }
        }
    }

    if !collectible && let Some(reason) = refused_reason {
        return (RecoveryClassification::StalledRecovery, Some(reason));
    }
    if collectible {
        return (RecoveryClassification::NormalRecovery, None);
    }
    (RecoveryClassification::NotApplicable, None)
}

fn latest_verify_status(records: &[Record]) -> Option<String> {
    records.iter().rev().find_map(|r| match &r.payload {
        Payload::EvidenceVerify(v) => Some(
            serde_json::to_value(v.result)
                .ok()
                .and_then(|x| x.as_str().map(str::to_owned))
                .unwrap_or_else(|| "unknown".to_owned()),
        ),
        _ => None,
    })
}

fn latest_work_sha(records: &[Record]) -> Option<String> {
    records
        .iter()
        .rev()
        .find_map(|r| match &r.payload {
            Payload::EvidenceTree(t) => Some(t.sha.clone()),
            _ => None,
        })
        .or_else(|| {
            records.iter().find_map(|r| match &r.payload {
                Payload::RunCreated(c) => Some(c.integration_base_oid.clone()),
                _ => None,
            })
        })
}

fn pinned_graph(records: &[Record]) -> Option<String> {
    records.iter().find_map(|r| match &r.payload {
        Payload::BundlePinned(b) => Some(format!("{}@{}", b.graph.id, b.graph.version)),
        _ => None,
    })
}

fn actual_edge_of(records: &[Record], decision: &Decision, verify_status: Option<&str>) -> String {
    match decision {
        Decision::Blocked(
            Blocked::LeaderHeadDrift { .. } | Blocked::LeaderStatusDrift | Blocked::IntMoved,
        ) => return "tree_drift_detected".to_owned(),
        Decision::Blocked(Blocked::DoneUnmet { missing }) => {
            if missing.iter().any(|m| m.contains("stale")) {
                return "done.stale".to_owned();
            }
            return "done.unverified".to_owned();
        }
        Decision::Blocked(Blocked::VerifyInvalid) => return "verify.error".to_owned(),
        Decision::Blocked(Blocked::GateUnavailable) => return "verify.fail".to_owned(),
        _ => {}
    }
    match verify_status {
        Some("fail" | "unavailable") => return "verify.fail".to_owned(),
        Some("error" | "invalid") => return "verify.error".to_owned(),
        _ => {}
    }
    if let Some(edge) = records.iter().rev().find_map(|r| match &r.payload {
        Payload::EdgeTaken(e) => Some(e.key.clone()),
        _ => None,
    }) {
        return match edge.as_str() {
            "exited" | "joined" => edge,
            _ => "step.transition".to_owned(),
        };
    }
    "none".to_owned()
}

pub fn diagnose_run_state(
    common: &Path,
    run: &str,
    ledger_bytes: Option<&[u8]>,
    decision_override: Option<&Decision>,
    replay_verdict: Option<Verdict>,
    env_unavailable_evidence: bool,
) -> StateDiagnosis {
    let run_dir = common.join("agent-flow").join("runs").join(run);
    let aborted_json_path = run_dir.join("aborted.json");
    let abort_intent_path = run_dir.join("abort.intent");
    let has_aborted_json =
        fs::symlink_metadata(&aborted_json_path).is_ok_and(|m| m.file_type().is_file());
    let has_abort_intent =
        fs::symlink_metadata(&abort_intent_path).is_ok_and(|m| m.file_type().is_file());

    let (auth_source, source_path) = if has_aborted_json {
        (
            AuthoritativeSource::AbortedJson,
            format!("agent-flow/runs/{run}/aborted.json"),
        )
    } else if has_abort_intent {
        (
            AuthoritativeSource::AbortIntent,
            format!("agent-flow/runs/{run}/abort.intent"),
        )
    } else {
        (
            AuthoritativeSource::RunLedger,
            format!("agent-flow/runs/{run}/ledger.jsonl"),
        )
    };

    let bytes_storage;
    let raw = match ledger_bytes {
        Some(b) => b,
        None => {
            bytes_storage = af_install::fsutil::read_regular(&run_dir.join("ledger.jsonl"))
                .ok()
                .flatten()
                .unwrap_or_default();
            &bytes_storage
        }
    };

    let read = af_core::read(raw, run);
    let records = &read.ledger.records;
    let computed_decision = af_core::decide_read(&read);
    let decision = decision_override.unwrap_or(&computed_decision);
    let source_seq = records.last().map(|r| r.seq);
    let source_hash = records.last().map(|r| r.hash.clone());
    let work_sha = latest_work_sha(records);
    let graph = pinned_graph(records);
    let verify_status = latest_verify_status(records);
    let (recovery_classification, stalled_reason) = classify_recovery_contrast(records);

    let is_integrity = read.error.is_some()
        || matches!(
            decision,
            Decision::Blocked(
                Blocked::LedgerCorrupt | Blocked::SchemaAhead | Blocked::BundleInvalid
            )
        );
    let is_env_blocked = env_unavailable_evidence
        || matches!(
            decision,
            Decision::Blocked(
                Blocked::Io
                    | Blocked::GateUnavailable
                    | Blocked::ExecUnavailable
                    | Blocked::ReviewUnavailable
                    | Blocked::ProviderUnavailable { .. }
            )
        );

    let confirmed_root_cause = if is_integrity {
        RootCause::IntegrityDamaged
    } else if is_env_blocked {
        RootCause::EnvUnavailable
    } else if verify_status.as_deref() == Some("fail")
        || matches!(
            decision,
            Decision::Blocked(Blocked::DoneUnmet { .. } | Blocked::AttemptCap | Blocked::ReworkCap)
        )
    {
        RootCause::CodeDefect
    } else {
        RootCause::Unknown
    };

    let diagnostic_classification = if replay_verdict == Some(Verdict::Diverged) {
        DiagnosticClassification::ReplayDivergent
    } else if is_integrity {
        DiagnosticClassification::IntegrityDamaged
    } else if is_env_blocked {
        DiagnosticClassification::EnvUnavailable
    } else if matches!(decision, Decision::Done) {
        DiagnosticClassification::ReplayConsistentContractSatisfied
    } else {
        DiagnosticClassification::ReplayConsistentContractPending
    };

    let expected_contract = if is_integrity {
        "schema_valid"
    } else if matches!(
        decision,
        Decision::Blocked(Blocked::LeaderHeadDrift { .. } | Blocked::LeaderStatusDrift)
    ) {
        "tree_clean_before_step"
    } else if stalled_reason.is_some()
        || matches!(decision, Decision::Blocked(Blocked::UnknownUnresolved))
    {
        "receipt_matched"
    } else if matches!(
        decision,
        Decision::Done
            | Decision::Verify { .. }
            | Decision::Blocked(Blocked::DoneUnmet { .. } | Blocked::GateUnavailable)
    ) || verify_status.is_some()
    {
        "verify_green_before_done"
    } else {
        "none"
    };

    let actual_reason = if let Some(sr) = stalled_reason {
        sr.to_owned()
    } else {
        match decision {
            Decision::Blocked(b) => match b {
                Blocked::Io => "io",
                Blocked::DriftUnmeasured => "drift_unmeasured",
                Blocked::SchemaErrorCap { .. } => "schema_error_cap",
                Blocked::BundleInvalid => "bundle_invalid",
                Blocked::GateUnavailable => "gate_unavailable",
                Blocked::ProviderUnavailable { .. } => "provider_unavailable",
                Blocked::LedgerCorrupt => "ledger_corrupt",
                Blocked::LeaderHeadDrift { .. }
                | Blocked::LeaderStatusDrift
                | Blocked::IntMoved => "tree_drift_detected",
                _ => {
                    if verify_status.as_deref() == Some("fail") {
                        "test_failed"
                    } else {
                        "none"
                    }
                }
            },
            _ => {
                if verify_status.as_deref() == Some("fail") {
                    "test_failed"
                } else {
                    "none"
                }
            }
        }
        .to_owned()
    };

    let actual_edge = actual_edge_of(records, decision, verify_status.as_deref());

    StateDiagnosis {
        authoritative_source: auth_source,
        source_path,
        source_seq,
        source_hash,
        pinned_graph: graph,
        work_sha,
        expected_contract: expected_contract.to_owned(),
        actual_edge,
        actual_reason,
        diagnostic_classification,
        recovery_classification,
        recorded_verify_status: verify_status,
        confirmed_root_cause,
    }
}
