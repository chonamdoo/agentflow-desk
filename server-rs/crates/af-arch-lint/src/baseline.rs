use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::glob::normalize_posix_path;
use crate::schema::{ArchViolation, BASELINE_SCHEMA_VERSION};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BaselineEntry {
    pub rule_id: String,
    pub path: String,
    pub fingerprint: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchBaseline {
    pub schema_version: String,
    pub entries: Vec<BaselineEntry>,
    pub sha256: String,
}

impl ArchBaseline {
    pub fn from_entries(mut entries: Vec<BaselineEntry>) -> Self {
        for entry in &mut entries {
            entry.path = normalize_posix_path(&entry.path);
        }
        entries.sort();
        entries.dedup();
        let sha256 = compute_entries_digest(&entries);
        Self {
            schema_version: BASELINE_SCHEMA_VERSION.to_string(),
            entries,
            sha256,
        }
    }

    pub fn from_violations(violations: &[ArchViolation]) -> Self {
        let entries: Vec<BaselineEntry> = violations
            .iter()
            .map(|v| BaselineEntry {
                rule_id: v.rule_id.clone(),
                path: normalize_posix_path(&v.path),
                fingerprint: v.fingerprint.clone(),
            })
            .collect();
        Self::from_entries(entries)
    }

    pub fn empty() -> Self {
        Self::from_entries(Vec::new())
    }

    pub fn verify_integrity(&self) -> Result<(), String> {
        if self.schema_version != BASELINE_SCHEMA_VERSION {
            return Err(format!(
                "invalid baseline schemaVersion '{}' (expected '{BASELINE_SCHEMA_VERSION}')",
                self.schema_version
            ));
        }
        let expected = compute_entries_digest(&self.entries);
        if self.sha256 != expected {
            return Err(format!(
                "baseline sha256 mismatch (stored {}, computed {expected})",
                self.sha256
            ));
        }
        Ok(())
    }

    pub fn contains_violation(&self, violation: &ArchViolation) -> bool {
        let needle = BaselineEntry {
            rule_id: violation.rule_id.clone(),
            path: normalize_posix_path(&violation.path),
            fingerprint: violation.fingerprint.clone(),
        };
        self.entries.binary_search(&needle).is_ok()
    }

    pub fn prune(&self, active_violations: &[ArchViolation]) -> (Self, usize) {
        let active: BTreeSet<BaselineEntry> = active_violations
            .iter()
            .map(|v| BaselineEntry {
                rule_id: v.rule_id.clone(),
                path: normalize_posix_path(&v.path),
                fingerprint: v.fingerprint.clone(),
            })
            .collect();
        let kept: Vec<BaselineEntry> = self
            .entries
            .iter()
            .filter(|e| active.contains(*e))
            .cloned()
            .collect();
        let removed = self.entries.len().saturating_sub(kept.len());
        (Self::from_entries(kept), removed)
    }

    pub fn added_entries_compared_to(&self, previous: &Self) -> Vec<BaselineEntry> {
        let prev_set: BTreeSet<&BaselineEntry> = previous.entries.iter().collect();
        self.entries
            .iter()
            .filter(|e| !prev_set.contains(*e))
            .cloned()
            .collect()
    }

    pub fn to_pretty_json(&self) -> Result<String, String> {
        let mut s = serde_json::to_string_pretty(self)
            .map_err(|err| format!("failed to serialize baseline: {err}"))?;
        s.push('\n');
        Ok(s)
    }
}

pub fn load_baseline(path: &Path) -> Result<ArchBaseline, String> {
    let raw = fs::read_to_string(path)
        .map_err(|err| format!("failed to read baseline {}: {err}", path.display()))?;
    parse_baseline_json(&raw)
}

pub fn parse_baseline_json(raw: &str) -> Result<ArchBaseline, String> {
    let mut baseline: ArchBaseline = serde_json::from_str(raw)
        .map_err(|err| format!("failed to parse baseline JSON: {err}"))?;
    baseline.verify_integrity()?;
    for entry in &mut baseline.entries {
        entry.path = normalize_posix_path(&entry.path);
    }
    baseline.entries.sort();
    baseline.entries.dedup();
    Ok(baseline)
}

pub fn compute_entries_digest(entries: &[BaselineEntry]) -> String {
    let mut sorted = entries.to_vec();
    for entry in &mut sorted {
        entry.path = normalize_posix_path(&entry.path);
    }
    sorted.sort();
    sorted.dedup();
    let mut hasher = Sha256::new();
    for entry in &sorted {
        hasher.update(entry.rule_id.as_bytes());
        hasher.update(b"\0");
        hasher.update(entry.path.as_bytes());
        hasher.update(b"\0");
        hasher.update(entry.fingerprint.as_bytes());
        hasher.update(b"\n");
    }
    format!("{:x}", hasher.finalize())
}
