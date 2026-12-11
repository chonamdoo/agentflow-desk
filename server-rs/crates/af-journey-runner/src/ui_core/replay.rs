use std::io::Read;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::recording::{Evidence, Operation, digest, sanitize_nodes, secure_values};
use super::{
    SemanticNode, SnapshotFixtureDriver, UiSurfaceDriver, relocate_target, verify_delta_anchors,
};

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CachedUiStep {
    pub cache_sha256: String,
    pub lease_id: String,
    pub commit_sha: String,
    pub nodes: Option<Vec<SemanticNode>>,
}

pub(super) const MAX_BUNDLE_BYTES: usize = 20 * 1024 * 1024;

impl CachedUiStep {
    pub fn run(&self, directory: &Path) -> Result<usize, String> {
        if self.cache_sha256.len() != 64
            || !self.cache_sha256.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err("invalid cache_sha256".into());
        }
        let path = directory.join(format!("{}.json", self.cache_sha256));
        let file = std::fs::File::open(path).map_err(|_| "UI_CACHE_MISS")?;
        let mut bytes = Vec::new();
        file.take(MAX_BUNDLE_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "unreadable UI cache")?;
        self.replay(&bytes)
    }

    pub fn replay(&self, bytes: &[u8]) -> Result<usize, String> {
        if bytes.len() > MAX_BUNDLE_BYTES || af_redact::sha256_hex(bytes) != self.cache_sha256 {
            return Err("evidence digest mismatch".into());
        }
        let evidence: Evidence = serde_json::from_slice(bytes).map_err(|_| "invalid evidence")?;
        if evidence.lease_id != self.lease_id
            || evidence.commit_sha != self.commit_sha
            || evidence.entries.is_empty()
        {
            return Err("evidence binding mismatch or empty recording".into());
        }
        let mut previous = evidence.seed();
        for entry in &evidence.entries {
            if digest(&(&previous, &entry.operation)) != entry.sha256 {
                return Err("evidence chain mismatch".into());
            }
            previous.clone_from(&entry.sha256);
        }
        let nodes = match &self.nodes {
            Some(observed) => {
                let mut nodes = observed.clone();
                sanitize_nodes(&mut nodes, &secure_values(observed));
                nodes
            }
            None => evidence.nodes,
        };
        let mut driver = SnapshotFixtureDriver::new(nodes);
        for entry in &evidence.entries {
            match &entry.operation {
                Operation::Act {
                    target,
                    action,
                    anchors,
                } => {
                    let (index, _) =
                        relocate_target(target, driver.nodes()).map_err(|e| format!("{e:?}"))?;
                    driver.act(index, action)?;
                    verify_delta_anchors(anchors, driver.nodes())?;
                }
                Operation::Assert { assertion } => assertion.verify(driver.nodes())?,
            }
        }
        Ok(evidence.entries.len())
    }
}

pub fn strict_journey(
    spec: &crate::schema::JourneySpec,
    directory: &Path,
) -> Result<usize, String> {
    use crate::schema::{JourneyTier, StepSpec, StepTier};
    if !spec.tiers.contains(&JourneyTier::T0Fake) {
        return Err("strict replay requires T0_fake".into());
    }
    let mut count = 0;
    for step in &spec.steps {
        let ui_only = StepSpec {
            id: step.id.clone(),
            tier: step.tier,
            actor: step.actor.clone(),
            intent: step.intent.clone(),
            ui: step.ui.clone(),
            ..StepSpec::default()
        };
        if step.tier == StepTier::T1
            || serde_json::to_value(step).unwrap() != serde_json::to_value(ui_only).unwrap()
        {
            return Err("strict replay requires UI-only T0 steps".into());
        }
        let Some(crate::schema::UiStep::Cached(cached)) = &step.ui else {
            return Err("missing cached UI step".into());
        };
        count += cached.run(directory)?;
    }
    Ok(count)
}
