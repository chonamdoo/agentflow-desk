//! The leader observation of `start`, `continue` and `status` (design §7.2
//! three axes, §6 `continue` 관측 단계, r2 G7).
//!
//! An observation is a boundary snapshot of the leader (HEAD on disk, the
//! status axis through the pinned git with `GIT_OPTIONAL_LOCKS=0`, the
//! security digest set) retaken only on lock contention (#112). A git that
//! does not answer is *unmeasured* — never an empty status (#111). The
//! HEAD axis is judged against the last **accepted** observation (the
//! baseline of `start`, then every recorded observation without a HEAD
//! drift): unchanged, a recorded chain of same-branch fast-forwards
//! (§7.2 (a)–(c)), and no commit of this run in between ((d)).
//!
//! `continue` records `leader.observed` only when the observation differs
//! from the latest recorded one (D-M17); `status` compares without writing.
//! The accepted snapshot itself (with the reflog offset the chain check
//! needs) is a runtime sidecar `leader/<observation_seq>.json` of the run
//! directory, written before the record — an observation helper, never a
//! Decision input.

use std::path::Path;

use af_boundary::snapshot::{self, Snapshot, Sweep};
use af_core::ledger::Record;
use af_core::record::{LeaderObserved, Payload};
use af_core::taxonomy::HeadDriftKind;
use serde_json::{Value, json};

use crate::gitctl::Ctl;
use crate::store::RunDir;

pub const SIDECAR_DIR: &str = "leader";

/// A measured leader.
#[derive(Clone, Debug)]
pub struct Measured {
    pub snapshot: Snapshot,
    pub report_digest: String,
    pub status_paths: Vec<String>,
}

/// Capture the leader; `Err(detail)` when the status axis is unmeasured.
pub fn measure(leader: &Path, common: &Path, ctl: &Ctl) -> Result<Measured, String> {
    let git = ctl.snapshot_git();
    let snapshot = snapshot::capture_retrying(leader, common, Some(&git), Sweep::Default, &[]);
    let Some(report_digest) = snapshot::status_report_digest(&snapshot) else {
        return Err(snapshot.failure.as_ref().map_or_else(
            || "git status did not answer".to_owned(),
            |f| f.detail.clone(),
        ));
    };
    let status_paths = snapshot
        .status
        .as_ref()
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default();
    Ok(Measured {
        snapshot,
        report_digest,
        status_paths,
    })
}

pub fn head_oid(snapshot: &Snapshot) -> String {
    snapshot
        .head
        .as_ref()
        .and_then(|h| h.oid.clone())
        .unwrap_or_default()
}

pub fn head_branch(snapshot: &Snapshot) -> Option<String> {
    snapshot.head.as_ref().and_then(|h| h.branch.clone())
}

/// Every recorded `leader.observed` with its seq.
pub fn observations(records: &[Record]) -> Vec<&LeaderObserved> {
    records
        .iter()
        .filter_map(|r| match &r.payload {
            Payload::LeaderObserved(o) => Some(o),
            _ => None,
        })
        .collect()
}

/// The accepted snapshot: the sidecar of the latest observation without a
/// HEAD drift. A missing or mismatching sidecar is a synthesized snapshot
/// whose reflog chain cannot be verified (only "same HEAD" passes).
pub fn accepted(dir: &RunDir, records: &[Record]) -> Option<Snapshot> {
    let observed = observations(records)
        .into_iter()
        .rev()
        .find(|o| o.head_drift.is_none())?;
    let name = format!("{}.json", observed.observation_seq);
    let stored = dir
        .read_in(SIDECAR_DIR, &name)
        .ok()
        .flatten()
        .and_then(|bytes| serde_json::from_slice::<Snapshot>(&bytes).ok())
        .filter(|s| {
            head_oid(s) == observed.head.new
                && head_branch(s) == observed.head.branch
                && s.security == observed.security_digest
        });
    Some(stored.unwrap_or_else(|| Snapshot {
        format: snapshot::FORMAT,
        head: Some(af_boundary::repo::Head {
            branch: observed.head.branch.clone(),
            oid: Some(observed.head.new.clone()).filter(|o| !o.is_empty()),
        }),
        reflog_len: u64::MAX,
        status: None,
        security: observed.security_digest.clone(),
        surface: Default::default(),
        failure: None,
    }))
}

/// The HEAD axis of `now` (§7.2 (a)–(d)). `run_branch` is the run's int ws
/// branch and `base` its `integration_base_oid`: a leader that now contains
/// commits of `base..run_branch` it did not contain at the accepted
/// observation took the run's work before DONE ((d), `run_commits`).
pub fn head_drift(
    accepted: &Snapshot,
    now: &Snapshot,
    leader: &Path,
    common: &Path,
    ctl: &Ctl,
    run_branch: Option<&str>,
    base: &str,
) -> Result<Option<HeadDriftKind>, String> {
    let git = ctl.snapshot_git();
    if let Some((kind, _)) = snapshot::head_axis(accepted, now, leader, common, Some(&git)) {
        return Ok(Some(kind));
    }
    let (old, new) = (head_oid(accepted), head_oid(now));
    if old == new || old.is_empty() || new.is_empty() {
        return Ok(None);
    }
    let Some(branch) = run_branch else {
        return Ok(None);
    };
    if ctl
        .commit_of(leader, branch)
        .map_err(|e| e.to_string())?
        .is_none()
    {
        return Ok(None);
    }
    let taken = ctl
        .rev_list(leader, &format!("{old}..{new}"))
        .map_err(|e| e.to_string())?;
    if taken.is_empty() {
        return Ok(None);
    }
    let run: std::collections::BTreeSet<String> = ctl
        .rev_list(leader, &format!("{base}..{branch}"))
        .map_err(|e| e.to_string())?
        .into_iter()
        .collect();
    Ok(taken
        .iter()
        .any(|c| run.contains(c))
        .then_some(HeadDriftKind::RunCommits))
}

/// The `leader.observed` payload of a measurement.
pub fn payload(
    observation_seq: u64,
    old_head: &str,
    measured: &Measured,
    drift: Option<HeadDriftKind>,
) -> Value {
    let mut value = json!({
        "observation_seq": observation_seq,
        "head": {
            "old": old_head,
            "new": head_oid(&measured.snapshot),
            "branch": head_branch(&measured.snapshot),
        },
        "status_paths": measured.status_paths,
        "security_digest": measured.snapshot.security,
        "report_digest": measured.report_digest,
    });
    if let Some(kind) = drift {
        value["head_drift"] = serde_json::to_value(kind).expect("enum serialises");
    }
    value
}

/// Whether a new observation differs from the latest recorded one
/// (`(head, branch, report, security, drift)`, D-M17).
pub fn differs(
    latest: Option<&LeaderObserved>,
    measured: &Measured,
    drift: Option<HeadDriftKind>,
) -> bool {
    let Some(latest) = latest else {
        return true;
    };
    latest.head.new != head_oid(&measured.snapshot)
        || latest.head.branch != head_branch(&measured.snapshot)
        || latest.report_digest != measured.report_digest
        || latest.security_digest != measured.snapshot.security
        || latest.head_drift != drift
}

/// `same | changed` of a measurement against the latest recorded one (status).
pub fn now_vs_recorded(latest: Option<&LeaderObserved>, measured: &Measured) -> &'static str {
    match latest {
        Some(latest)
            if latest.head.new == head_oid(&measured.snapshot)
                && latest.head.branch == head_branch(&measured.snapshot)
                && latest.report_digest == measured.report_digest
                && latest.security_digest == measured.snapshot.security =>
        {
            "same"
        }
        _ => "changed",
    }
}
