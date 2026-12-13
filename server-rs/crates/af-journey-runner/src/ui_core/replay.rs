use std::io::Read;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::recording::{Evidence, Operation, digest, validate_binding};
use super::{
    LiveSurfaceDriver, ReplayError, Tier, TraceTargetDescriptor, UiSurfaceDriver, relocate_target,
    verify_delta_anchors,
};

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CachedUiStep {
    pub cache_sha256: String,
    pub lease_id: String,
    pub commit_sha: String,
    pub session_id: Option<String>,
}

pub(super) const MAX_BUNDLE_BYTES: usize = 20 * 1024 * 1024;

impl CachedUiStep {
    pub fn validate(&self) -> Result<(), String> {
        if let Some(id) = &self.session_id
            && !super::live::is_session_id(id)
            && !id.strip_prefix("$VAR_").is_some_and(|name| {
                !name.is_empty()
                    && name
                        .bytes()
                        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
            })
        {
            return Err("invalid QA session_id".into());
        }
        validate_binding(&self.lease_id, &self.commit_sha, Some(&self.cache_sha256))
    }

    pub async fn run(
        &self,
        directory: &Path,
        driver: &mut LiveSurfaceDriver,
    ) -> Result<usize, ReplayError> {
        self.run_for_build(directory, None, driver).await
    }

    pub async fn run_for_build(
        &self,
        directory: &Path,
        expected_commit_sha: Option<&str>,
        driver: &mut LiveSurfaceDriver,
    ) -> Result<usize, ReplayError> {
        self.validate().map_err(ReplayError::Harness)?;
        let path = directory.join(format!("{}.json", self.cache_sha256));
        let file =
            std::fs::File::open(path).map_err(|_| ReplayError::Harness("UI_CACHE_MISS".into()))?;
        let mut bytes = Vec::new();
        file.take(MAX_BUNDLE_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| ReplayError::Harness("unreadable UI cache".into()))?;
        self.replay_for_build(&bytes, expected_commit_sha, driver)
            .await
    }

    pub async fn replay(
        &self,
        bytes: &[u8],
        driver: &mut LiveSurfaceDriver,
    ) -> Result<usize, ReplayError> {
        self.replay_for_build(bytes, None, driver).await
    }

    pub async fn replay_for_build(
        &self,
        bytes: &[u8],
        expected_commit_sha: Option<&str>,
        driver: &mut LiveSurfaceDriver,
    ) -> Result<usize, ReplayError> {
        self.replay_with_driver(bytes, expected_commit_sha, false, driver)
            .await
            .map(|targets| targets.len())
    }

    pub async fn replay_with_driver<D: UiSurfaceDriver>(
        &self,
        bytes: &[u8],
        expected_commit_sha: Option<&str>,
        strict_element_binding: bool,
        driver: &mut D,
    ) -> Result<Vec<TraceTargetDescriptor>, ReplayError> {
        self.validate().map_err(ReplayError::Harness)?;
        if let Some(expected) = expected_commit_sha {
            validate_binding(&self.lease_id, expected, None).map_err(ReplayError::Harness)?;
            if self.commit_sha != expected {
                return Err(ReplayError::Harness("UI_BUILD_MISMATCH".into()));
            }
        }
        if bytes.len() > MAX_BUNDLE_BYTES || af_redact::sha256_hex(bytes) != self.cache_sha256 {
            return Err(ReplayError::Harness("evidence digest mismatch".into()));
        }
        let evidence: Evidence = serde_json::from_slice(bytes)
            .map_err(|_| ReplayError::Harness("invalid evidence".into()))?;
        if evidence.lease_id != self.lease_id
            || evidence.commit_sha != self.commit_sha
            || evidence.entries.is_empty()
        {
            return Err(ReplayError::Harness(
                "evidence binding mismatch or empty recording".into(),
            ));
        }
        if let Some(expected) = expected_commit_sha
            && evidence.commit_sha != expected
        {
            return Err(ReplayError::Harness("UI_BUILD_MISMATCH".into()));
        }
        let mut previous = evidence.seed();
        for entry in &evidence.entries {
            if digest(&(&previous, &entry.operation)) != entry.sha256 {
                return Err(ReplayError::Harness("evidence chain mismatch".into()));
            }
            previous.clone_from(&entry.sha256);
        }
        let mut first_action = true;
        let mut touched_targets = Vec::with_capacity(evidence.entries.len());
        for entry in &evidence.entries {
            let nodes = driver.observe().await?;
            match &entry.operation {
                Operation::Act {
                    target,
                    action,
                    anchors,
                } => {
                    let (index, tier) = relocate_target(target, nodes)
                        .map_err(|e| ReplayError::Assertion(format!("{e:?}")))?;
                    if strict_element_binding
                        && !target.test_id.is_empty()
                        && (tier != Tier::Strict || nodes[index].test_id != target.test_id)
                    {
                        return Err(ReplayError::Assertion(format!(
                            "UI_WRONG_ELEMENT: expected test_id '{}' got '{}'",
                            target.test_id, nodes[index].test_id
                        )));
                    }
                    if first_action && let Ok((old, _)) = relocate_target(target, &evidence.nodes) {
                        let start = &evidence.nodes[old];
                        let live = &nodes[index];
                        if start.value != live.value
                            || start.checked != live.checked
                            || start.selected != live.selected
                            || start.disabled != live.disabled
                        {
                            return Err(ReplayError::Harness("UI_START_STATE_MISMATCH".into()));
                        }
                    }
                    first_action = false;
                    touched_targets.push(target.clone());
                    driver.apply(index, action).await?;
                    verify_delta_anchors(anchors, driver.observe().await?)
                        .map_err(ReplayError::Assertion)?;
                }
                Operation::Assert { assertion } => {
                    if let Some(target) = assertion_target(assertion) {
                        touched_targets.push(target.clone());
                    }
                    assertion.verify(nodes).map_err(ReplayError::Assertion)?
                }
            }
        }
        Ok(touched_targets)
    }
}

fn assertion_target(assertion: &super::UiAssertion) -> Option<&TraceTargetDescriptor> {
    match assertion {
        super::UiAssertion::Exists { target }
        | super::UiAssertion::NotExists { target }
        | super::UiAssertion::TextEquals { target, .. } => Some(target),
        super::UiAssertion::AnchorsHold { .. } => None,
    }
}

pub async fn strict_journey(
    spec: &crate::schema::JourneySpec,
    directory: &Path,
) -> Result<usize, ReplayError> {
    strict_journey_for_build(spec, directory, None).await
}

pub async fn strict_journey_for_build(
    spec: &crate::schema::JourneySpec,
    directory: &Path,
    expected_commit_sha: Option<&str>,
) -> Result<usize, ReplayError> {
    use crate::schema::{JourneyTier, StepSpec, StepTier};
    if !spec.tiers.contains(&JourneyTier::T0Fake) {
        return Err(ReplayError::Harness(
            "strict replay requires T0_fake".into(),
        ));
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
            return Err(ReplayError::Harness(
                "strict replay requires UI-only T0 steps".into(),
            ));
        }
        let Some(crate::schema::UiStep::Cached(cached)) = &step.ui else {
            return Err(ReplayError::Harness("missing cached UI step".into()));
        };
        count += cached
            .run_for_build(
                directory,
                expected_commit_sha,
                &mut LiveSurfaceDriver::configured_for(cached.session_id.as_deref()),
            )
            .await?;
    }
    Ok(count)
}
