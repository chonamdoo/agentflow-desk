use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

use serde_json::Value;

use crate::anchors::TrustAnchors;
use crate::applier::AfApplier;
use crate::cache;
use crate::client::{self, SkillEntry};
use crate::clock::now_ms;
use crate::config::SyncConfig;
use crate::error::SyncError;
use crate::paths::CachePaths;
use crate::state::{AcceptedChannel, AppliedRelease, ErrorRecord, RejectedRelease, SyncState};
use crate::transport::McpTransport;
use crate::verify::{
    self, VerifiedChannel, VerifiedRelease, check_bytes, check_files_match_manifest,
    check_manifest_limits, verify_release_envelope,
};

#[derive(Debug, Default, Clone, PartialEq)]
pub struct CycleReport {
    pub revision: Option<u64>,
    pub applied: Vec<String>,
    pub removed: Vec<String>,
    pub rejected: Vec<RejectedRelease>,
    pub fault: Option<String>,
}

pub struct SyncEngine {
    paths: CachePaths,
    anchors: TrustAnchors,
    applier: Arc<dyn AfApplier>,
}

struct Prepared {
    name: String,
    version: String,
    dir: PathBuf,
    envelope: PathBuf,
}

fn split_release(release: &str) -> Option<(&str, &str)> {
    release.split_once('@')
}

fn rejection(release: &str, reason: impl Into<String>) -> RejectedRelease {
    RejectedRelease {
        release: release.to_string(),
        reason: reason.into(),
    }
}

fn error_record(err: &SyncError, at_ms: u64) -> ErrorRecord {
    ErrorRecord {
        code: err.code().to_string(),
        message: err.to_string(),
        at_ms,
    }
}

impl SyncEngine {
    pub fn new(paths: CachePaths, anchors: TrustAnchors, applier: Arc<dyn AfApplier>) -> Self {
        Self {
            paths,
            anchors,
            applier,
        }
    }

    pub fn run_once(&self, config: &SyncConfig, transport: &mut dyn McpTransport) -> CycleReport {
        let mut report = CycleReport::default();
        let mut state = match SyncState::load(&self.paths) {
            Ok(state) => state,
            Err(err) => {
                report.fault = Some(err.to_string());
                return report;
            }
        };
        let outcome = self.cycle(config, transport, &mut state, &mut report);
        self.finish(&mut state, &mut report, outcome);
        report
    }

    pub fn record_failure(&self, err: SyncError) -> CycleReport {
        let mut report = CycleReport::default();
        match SyncState::load(&self.paths) {
            Ok(mut state) => self.finish(&mut state, &mut report, Err(err)),
            Err(load_err) => report.fault = Some(load_err.to_string()),
        }
        report
    }

    fn finish(
        &self,
        state: &mut SyncState,
        report: &mut CycleReport,
        outcome: Result<(), SyncError>,
    ) {
        let now = now_ms();
        state.last_sync_at_ms = Some(now);
        match outcome {
            Err(err) => {
                if let SyncError::Rejected { .. } = err {
                    report.rejected.push(rejection("channel", err.to_string()));
                }
                state.last_error = Some(error_record(&err, now));
                report.fault = Some(err.to_string());
            }
            Ok(()) if report.rejected.is_empty() => {
                state.last_error = None;
                state.last_ok_at_ms = Some(now);
            }
            Ok(()) => {
                let first = &report.rejected[0];
                let message = format!("{}: {}", first.release, first.reason);
                state.last_error = Some(ErrorRecord {
                    code: "release_rejected".to_string(),
                    message: message.clone(),
                    at_ms: now,
                });
                report.fault = Some(message);
            }
        }
        state.rejected = report.rejected.clone();
        if let Err(err) = state.save(&self.paths) {
            report.fault = Some(err.to_string());
        }
    }

    fn cycle(
        &self,
        config: &SyncConfig,
        transport: &mut dyn McpTransport,
        state: &mut SyncState,
        report: &mut CycleReport,
    ) -> Result<(), SyncError> {
        if let Some(reason) = self.anchors.refusal() {
            return Err(SyncError::rejected("no_trusted_key", reason));
        }
        let snapshot = client::list_all(transport)?;
        let channel = verify::verify_channel(&snapshot, &self.anchors, &config.channel)?;
        state.ttl_ms = Some(snapshot.ttl_ms);
        let revoked_ever = accept_revision(state, &config.channel, &channel)?;
        report.revision = Some(channel.revision);
        self.apply_revocations(state, &revoked_ever, report);
        let baseline = report.rejected.len();
        let wanted = self.wanted(state, &channel, &revoked_ever, &snapshot, report);
        let prepared = self.prepare_all(transport, &channel, wanted, report);
        if report.rejected.len() == baseline {
            for release in prepared {
                self.put(config, state, &release, report);
            }
        }
        self.collect_garbage(state, &channel, &revoked_ever, report);
        Ok(())
    }

    fn apply_revocations(
        &self,
        state: &mut SyncState,
        revoked_ever: &BTreeSet<String>,
        report: &mut CycleReport,
    ) {
        for release in revoked_ever {
            if state.revocations_done.contains(release) {
                continue;
            }
            let Some((name, _)) = split_release(release) else {
                continue;
            };
            let applied_from = state
                .applied
                .get(name)
                .map(|applied| applied.release.clone());
            match applied_from {
                Some(other) if other != *release => {
                    state.revocations_done.push(release.clone());
                }
                Some(_) => self.remove_revoked(state, release, name, true, report),
                None => self.remove_revoked(state, release, name, false, report),
            }
        }
    }

    fn remove_revoked(
        &self,
        state: &mut SyncState,
        release: &str,
        name: &str,
        recorded: bool,
        report: &mut CycleReport,
    ) {
        let outcome = self.applier.remove(name);
        let removed = matches!(
            &outcome,
            Ok(done) if done.succeeded_with(&["removed", "absent"])
        );
        if removed {
            if matches!(&outcome, Ok(done) if done.status().as_deref() == Some("removed")) {
                let reason = if recorded { "revoked" } else { "lag_removal" };
                state.record_removal(release, reason, now_ms());
            }
            state.applied.remove(name);
            report.removed.push(release.to_string());
        } else {
            let reason = match outcome {
                Ok(done) => done.failure_reason(),
                Err(reason) => reason,
            };
            report.rejected.push(rejection(
                release,
                format!("revoked, but removal failed: {reason}"),
            ));
        }
        if removed || !recorded {
            state.revocations_done.push(release.to_string());
        }
    }

    fn collect_garbage(
        &self,
        state: &SyncState,
        channel: &VerifiedChannel,
        revoked_ever: &BTreeSet<String>,
        report: &mut CycleReport,
    ) {
        let keep = |release: &str| {
            !revoked_ever.contains(release)
                && (channel.retained.contains(release)
                    || channel
                        .active
                        .iter()
                        .any(|(name, version)| format!("{name}@{version}") == release)
                    || state
                        .applied
                        .values()
                        .any(|applied| applied.release == release))
        };
        let outcome = cache::cached_releases(&self.paths).and_then(|cached| {
            for (name, version) in cached {
                if !keep(&format!("{name}@{version}")) {
                    cache::remove_release(&self.paths, &name, &version)?;
                }
            }
            cache::prune_blobs(&self.paths).map(|_| ())
        });
        if let Err(err) = outcome {
            report
                .rejected
                .push(rejection("cache", format!("cleanup failed: {err}")));
        }
    }

    fn wanted(
        &self,
        state: &SyncState,
        channel: &VerifiedChannel,
        revoked_ever: &BTreeSet<String>,
        snapshot: &client::ListSnapshot,
        report: &mut CycleReport,
    ) -> Vec<(String, String, SkillEntry)> {
        let served: BTreeMap<(String, String), &SkillEntry> = snapshot
            .skills
            .iter()
            .filter_map(|entry| entry.identity().map(|identity| (identity, entry)))
            .collect();
        let mut wanted = Vec::new();
        for (name, version) in &channel.active {
            let release = format!("{name}@{version}");
            if revoked_ever.contains(&release) {
                report.rejected.push(rejection(
                    &release,
                    "this release is revoked and is never applied again",
                ));
                continue;
            }
            if state
                .applied
                .get(name)
                .is_some_and(|applied| applied.release == release)
            {
                continue;
            }
            match served.get(&(name.clone(), version.clone())) {
                Some(entry) => wanted.push((name.clone(), version.clone(), (*entry).clone())),
                None => report.rejected.push(rejection(
                    &release,
                    not_served_reason(&release, &snapshot.excluded),
                )),
            }
        }
        wanted
    }

    fn prepare_all(
        &self,
        transport: &mut dyn McpTransport,
        channel: &VerifiedChannel,
        wanted: Vec<(String, String, SkillEntry)>,
        report: &mut CycleReport,
    ) -> Vec<Prepared> {
        let mut prepared = Vec::new();
        for (name, version, entry) in wanted {
            match self.prepare(transport, channel, &name, &version, &entry) {
                Ok(release) => prepared.push(release),
                Err(err) => report
                    .rejected
                    .push(rejection(&format!("{name}@{version}"), err.to_string())),
            }
        }
        prepared
    }

    fn prepare(
        &self,
        transport: &mut dyn McpTransport,
        channel: &VerifiedChannel,
        name: &str,
        version: &str,
        entry: &SkillEntry,
    ) -> Result<Prepared, SyncError> {
        let listed = verify_release_envelope(entry, name, version, &self.anchors)?;
        let files = &listed.envelope.manifest.files;
        check_manifest_limits(files)?;
        check_files_match_manifest(entry, files)?;
        if !self.cache_holds(name, version, &listed)? {
            self.download(transport, channel, entry, name, version, &listed)?;
        }
        Ok(Prepared {
            name: name.to_string(),
            version: version.to_string(),
            dir: self.paths.release_dir(name, version),
            envelope: self.paths.release_envelope(name, version),
        })
    }

    fn cache_holds(
        &self,
        name: &str,
        version: &str,
        listed: &VerifiedRelease,
    ) -> Result<bool, SyncError> {
        let Some(bytes) = cache::read_cached_envelope(&self.paths, name, version) else {
            return Ok(false);
        };
        let Ok(cached) = af_skill_bundle::store::signing::ReleaseEnvelope::parse(&bytes) else {
            return Ok(false);
        };
        if cached.verify(self.anchors.keys()).is_err() {
            return Ok(false);
        }
        if cached.manifest != listed.envelope.manifest {
            return Err(SyncError::rejected(
                "release_changed",
                format!("{name}@{version} no longer matches the copy verified earlier"),
            ));
        }
        Ok(cache::release_dir_is_intact(
            &self.paths.release_dir(name, version),
            &cached.manifest.files,
        ))
    }

    fn download(
        &self,
        transport: &mut dyn McpTransport,
        channel: &VerifiedChannel,
        listed_entry: &SkillEntry,
        name: &str,
        version: &str,
        listed: &VerifiedRelease,
    ) -> Result<(), SyncError> {
        let fetched = client::get_skill(transport, &listed_entry.uri)?;
        if fetched.revision != channel.revision {
            return Err(SyncError::rejected(
                "revision_changed",
                format!(
                    "the channel moved from revision {} to {} during the sync",
                    channel.revision, fetched.revision
                ),
            ));
        }
        let got = verify_release_envelope(&fetched.entry, name, version, &self.anchors)?;
        if got.envelope.manifest != listed.envelope.manifest {
            return Err(SyncError::rejected(
                "release_mismatch",
                "skills/get and skills/list disagree about the signed release",
            ));
        }
        let files = &got.envelope.manifest.files;
        check_files_match_manifest(&fetched.entry, files)?;
        let mut verified = Vec::with_capacity(files.len());
        for resource in &fetched.entry.resources {
            let rel = fetched.entry.rel_path(resource)?.to_string();
            let signed = files.iter().find(|file| file.path == rel).ok_or_else(|| {
                SyncError::rejected("manifest_mismatch", format!("{rel} is not signed"))
            })?;
            let bytes = client::read_resource(transport, &resource.uri)?;
            check_bytes(&rel, &bytes, signed)?;
            verified.push((signed.sha256.clone(), bytes));
        }
        for (sha256, bytes) in &verified {
            cache::store_blob(&self.paths, sha256, bytes)?;
        }
        cache::materialize(&self.paths, name, version, files, &got.envelope_bytes)?;
        Ok(())
    }

    fn put(
        &self,
        config: &SyncConfig,
        state: &mut SyncState,
        release: &Prepared,
        report: &mut CycleReport,
    ) {
        let label = format!("{}@{}", release.name, release.version);
        match self
            .applier
            .put(&release.name, &release.dir, &release.envelope)
        {
            Ok(outcome) if outcome.succeeded_with(&["put", "same"]) => {
                state.applied.insert(
                    release.name.clone(),
                    AppliedRelease {
                        release: label.clone(),
                        server: config.server_id(),
                        at_ms: now_ms(),
                    },
                );
                report.applied.push(label);
            }
            Ok(outcome) => report
                .rejected
                .push(rejection(&label, outcome.failure_reason())),
            Err(reason) => report.rejected.push(rejection(&label, reason)),
        }
    }
}

fn not_served_reason(release: &str, excluded: &[Value]) -> String {
    let code = excluded
        .iter()
        .find(|entry| entry["release"] == release)
        .and_then(|entry| entry["code"].as_str());
    match code {
        Some(code) => format!("the server withheld this active release ({code})"),
        None => "the server does not serve this active release".to_string(),
    }
}

fn accept_revision(
    state: &mut SyncState,
    channel_name: &str,
    channel: &VerifiedChannel,
) -> Result<BTreeSet<String>, SyncError> {
    let mut revoked_ever: BTreeSet<String> = BTreeSet::new();
    if let Some(accepted) = state.channels.get(channel_name) {
        revoked_ever.extend(accepted.revoked_ever.iter().cloned());
        if channel.revision < accepted.revision {
            return Err(SyncError::rejected(
                "rollback",
                format!(
                    "channel revision {} is lower than the last accepted revision {}",
                    channel.revision, accepted.revision
                ),
            ));
        }
        if channel.revision == accepted.revision {
            if accepted.conflicted || channel.state_digest != accepted.state_digest {
                return Err(SyncError::rejected(
                    "revision_conflict",
                    format!(
                        "revision {} differs from the state accepted for that revision",
                        channel.revision
                    ),
                ));
            }
            return Ok(revoked_ever);
        }
    }
    revoked_ever.extend(channel.revoked.iter().cloned());
    state.channels.insert(
        channel_name.to_string(),
        AcceptedChannel {
            revision: channel.revision,
            state_digest: channel.state_digest.clone(),
            signer: channel.signer.clone(),
            active: channel.active.clone(),
            revoked: channel.revoked.iter().cloned().collect(),
            revoked_ever: revoked_ever.iter().cloned().collect(),
            conflicted: false,
            accepted_at_ms: now_ms(),
        },
    );
    Ok(revoked_ever)
}
