use std::io::Read;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::recording::{Evidence, Operation, digest, validate_binding};
use super::{
    LiveSurfaceDriver, ReplayError, Tier, TraceTargetDescriptor, UiSurfaceDriver, relocate_target,
    verify_delta_anchors,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplaySummary {
    pub operations_executed: usize,
    pub touched_targets: Vec<TraceTargetDescriptor>,
}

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
        self.replay_with_driver(bytes, expected_commit_sha, true, driver)
            .await
            .map(|summary| summary.operations_executed)
    }

    pub async fn replay_with_driver<D: UiSurfaceDriver>(
        &self,
        bytes: &[u8],
        expected_commit_sha: Option<&str>,
        strict_element_binding: bool,
        driver: &mut D,
    ) -> Result<ReplaySummary, ReplayError> {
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
                    check_strict_target_binding(
                        strict_element_binding,
                        target,
                        &nodes[index],
                        tier,
                    )?;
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
                    let after_nodes = driver.observe().await?;
                    check_strict_delta_anchors(strict_element_binding, anchors, after_nodes)?;
                    verify_delta_anchors(anchors, after_nodes).map_err(ReplayError::Assertion)?;
                }
                Operation::Assert { assertion } => {
                    if let Some(target) = strict_assertion_target(assertion) {
                        let (index, tier) = relocate_target(target, nodes).map_err(|e| {
                            ReplayError::Assertion(format!("targetDescriptor: {e:?}"))
                        })?;
                        check_strict_target_binding(
                            strict_element_binding,
                            target,
                            &nodes[index],
                            tier,
                        )?;
                    }
                    if let super::UiAssertion::AnchorsHold { anchors } = assertion {
                        check_strict_delta_anchors(strict_element_binding, anchors, nodes)?;
                    }
                    collect_assertion_targets(assertion, &mut touched_targets);
                    assertion.verify(nodes).map_err(ReplayError::Assertion)?
                }
            }
        }
        Ok(ReplaySummary {
            operations_executed: evidence.entries.len(),
            touched_targets,
        })
    }
}

fn check_strict_target_binding(
    strict_element_binding: bool,
    target: &TraceTargetDescriptor,
    node: &super::SemanticNode,
    tier: Tier,
) -> Result<(), ReplayError> {
    if strict_element_binding
        && !target.test_id.is_empty()
        && (tier != Tier::Strict || node.test_id != target.test_id)
    {
        return Err(ReplayError::Assertion(format!(
            "UI_WRONG_ELEMENT: expected test_id '{}' got '{}'",
            target.test_id, node.test_id
        )));
    }
    Ok(())
}

fn check_strict_delta_anchors(
    strict_element_binding: bool,
    anchors: &super::DeltaAnchors,
    nodes: &[super::SemanticNode],
) -> Result<(), ReplayError> {
    if !strict_element_binding {
        return Ok(());
    }
    for (idx, anchor) in anchors.end_anchors.iter().enumerate() {
        if anchor.target.test_id.is_empty() {
            continue;
        }
        let (node_idx, tier) = relocate_target(&anchor.target, nodes)
            .map_err(|e| ReplayError::Assertion(format!("endAnchors[{idx}]: {e:?}")))?;
        check_strict_target_binding(true, &anchor.target, &nodes[node_idx], tier)?;
    }
    Ok(())
}

fn strict_assertion_target(assertion: &super::UiAssertion) -> Option<&TraceTargetDescriptor> {
    match assertion {
        super::UiAssertion::Exists { target } | super::UiAssertion::TextEquals { target, .. } => {
            Some(target)
        }
        super::UiAssertion::NotExists { .. } | super::UiAssertion::AnchorsHold { .. } => None,
    }
}

fn collect_assertion_targets(assertion: &super::UiAssertion, out: &mut Vec<TraceTargetDescriptor>) {
    match assertion {
        super::UiAssertion::Exists { target }
        | super::UiAssertion::NotExists { target }
        | super::UiAssertion::TextEquals { target, .. } => out.push(target.clone()),
        super::UiAssertion::AnchorsHold { anchors } => {
            for anchor in &anchors.end_anchors {
                out.push(anchor.target.clone());
            }
            for gone in &anchors.gone_anchors {
                out.push(gone.clone());
            }
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui_core::{DeltaAnchors, SemanticNode, SnapshotFixtureDriver, UiAssertion};

    #[tokio::test]
    async fn anchors_hold_only_bundle_counts_one_executed_operation() {
        let commit = "a".repeat(40);
        let node: SemanticNode = serde_json::from_value(serde_json::json!({
            "surface": "web",
            "kind": "status",
            "testId": "save-status",
            "text": "Saved"
        }))
        .expect("node");
        let empty_anchors = DeltaAnchors {
            end_anchors: vec![],
            gone_anchors: vec![],
        };
        let op = Operation::Assert {
            assertion: UiAssertion::AnchorsHold {
                anchors: empty_anchors,
            },
        };
        let mut evidence = Evidence {
            lease_id: "lease-anchors".into(),
            commit_sha: commit.clone(),
            nodes: vec![node.clone()],
            logs: vec![],
            entries: vec![],
        };
        let seed = evidence.seed();
        let sha256 = digest(&(&seed, &op));
        evidence.entries.push(super::super::recording::Entry {
            operation: op,
            sha256,
        });
        let bytes = serde_json::to_vec(&evidence).expect("json");
        let step = CachedUiStep {
            cache_sha256: af_redact::sha256_hex(&bytes),
            lease_id: "lease-anchors".into(),
            commit_sha: commit.clone(),
            session_id: None,
        };
        let mut driver = SnapshotFixtureDriver::new(vec![node]);
        let summary = step
            .replay_with_driver(&bytes, Some(&commit), true, &mut driver)
            .await
            .expect("anchors hold replay");
        assert_eq!(summary.operations_executed, 1);
        assert!(summary.touched_targets.is_empty());
    }

    #[tokio::test]
    async fn anchors_hold_strict_binding_rejects_drifted_end_anchor_test_id() {
        let commit = "b".repeat(40);
        let recorded_node: SemanticNode = serde_json::from_value(serde_json::json!({
            "surface": "web",
            "kind": "status",
            "testId": "save-status",
            "label": "Save Status",
            "text": "Saved"
        }))
        .expect("recorded node");
        let drifted_node: SemanticNode = serde_json::from_value(serde_json::json!({
            "surface": "web",
            "kind": "status",
            "testId": "wrong-status",
            "label": "Save Status",
            "text": "Saved"
        }))
        .expect("drifted node");
        let target = TraceTargetDescriptor::from_nodes(std::slice::from_ref(&recorded_node), 0)
            .expect("target");
        let anchors = DeltaAnchors {
            end_anchors: vec![crate::ui_core::Anchor {
                target,
                text: Some("Saved".into()),
                value: None,
                label: Some("Save Status".into()),
                focused: false,
                disabled: false,
                selected: false,
                checked: None,
            }],
            gone_anchors: vec![],
        };
        let op = Operation::Assert {
            assertion: UiAssertion::AnchorsHold { anchors },
        };
        let mut evidence = Evidence {
            lease_id: "lease-anchors-strict".into(),
            commit_sha: commit.clone(),
            nodes: vec![recorded_node],
            logs: vec![],
            entries: vec![],
        };
        let seed = evidence.seed();
        let sha256 = digest(&(&seed, &op));
        evidence.entries.push(super::super::recording::Entry {
            operation: op,
            sha256,
        });
        let bytes = serde_json::to_vec(&evidence).expect("json");
        let step = CachedUiStep {
            cache_sha256: af_redact::sha256_hex(&bytes),
            lease_id: "lease-anchors-strict".into(),
            commit_sha: commit.clone(),
            session_id: None,
        };
        let mut drifted_driver = SnapshotFixtureDriver::new(vec![drifted_node]);
        let err = step
            .replay_with_driver(&bytes, Some(&commit), true, &mut drifted_driver)
            .await
            .expect_err("drifted end_anchor test_id must fail under strict binding");
        assert!(
            matches!(err, ReplayError::Assertion(ref m) if m.contains("UI_WRONG_ELEMENT")),
            "{err:?}"
        );
    }
}
