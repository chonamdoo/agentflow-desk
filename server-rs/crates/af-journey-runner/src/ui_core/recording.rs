use af_redact::RedactedText;
use serde::{Deserialize, Serialize};

use super::{
    Action, CompactSnapshot, DeltaAnchors, LogRing, RedactedNode, SemanticNode,
    SnapshotFixtureDriver, TraceTargetDescriptor, UiAssertion, UiSurfaceDriver,
    compute_delta_anchors, nodes_from_dom, relocate_target,
};

#[derive(Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Operation {
    Act {
        target: TraceTargetDescriptor,
        action: Action,
        anchors: DeltaAnchors,
    },
    Assert {
        assertion: UiAssertion,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Entry {
    pub operation: Operation,
    pub sha256: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Evidence {
    pub lease_id: String,
    pub commit_sha: String,
    pub nodes: Vec<SemanticNode>,
    pub logs: Vec<String>,
    pub entries: Vec<Entry>,
}

impl Evidence {
    pub(super) fn seed(&self) -> String {
        digest(&(
            "afdesk.qa.v1",
            &self.lease_id,
            &self.commit_sha,
            &self.nodes,
            &self.logs,
        ))
    }
}

pub(super) fn digest(value: &impl Serialize) -> String {
    af_redact::sha256_hex(serde_json::json!(value).to_string().as_bytes())
}

pub fn validate_binding(lease: &str, commit: &str, cache: Option<&str>) -> Result<(), String> {
    let lower_hex = |s: &str| {
        s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    };
    if lease.is_empty()
        || lease.len() > 128
        || !lease
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        || RedactedText::try_from_clean(lease).is_err()
    {
        return Err("invalid lease_id".into());
    }
    if !matches!(commit.len(), 40 | 64) || !lower_hex(commit) {
        return Err("invalid commit_sha".into());
    }
    if cache.is_some_and(|key| key.len() != 64 || !lower_hex(key)) {
        return Err("invalid cache_sha256".into());
    }
    Ok(())
}

fn mask(text: &str, secrets: &[String]) -> String {
    if secrets.iter().any(|secret| text.contains(secret)) {
        return "[REDACTED]".into();
    }
    RedactedText::redact(text).into_inner()
}

pub(super) fn secure_values(nodes: &[SemanticNode]) -> Vec<String> {
    let mut secrets: Vec<_> = nodes
        .iter()
        .filter(|n| n.secure)
        .flat_map(|n| [&n.value, &n.text])
        .filter(|v| !v.is_empty() && *v != "[REDACTED]")
        .cloned()
        .collect();
    secrets.sort_by_key(|v| std::cmp::Reverse(v.len()));
    secrets.dedup();
    secrets
}

pub(super) fn sanitize_nodes(nodes: &mut [SemanticNode], secrets: &[String]) {
    let substrings: Vec<_> = secrets
        .iter()
        .filter(|s| s.chars().count() >= 4)
        .cloned()
        .collect();
    for n in nodes {
        for field in [&mut n.kind, &mut n.test_id]
            .into_iter()
            .chain(n.container.iter_mut())
        {
            *field = mask(field, &substrings);
        }
        if secrets.contains(&n.value) {
            n.value = "[REDACTED]".into();
        }
        for field in [&mut n.label, &mut n.value, &mut n.placeholder, &mut n.text] {
            *field = mask(field, &substrings);
        }
        if n.secure {
            n.value = "[REDACTED]".into();
            n.text = "[REDACTED]".into();
        }
    }
}

fn mask_log_lines(logs: &str, secrets: &[String]) -> String {
    let mut hidden = vec![false; logs.len()];
    for secret in secrets.iter().filter(|s| s.chars().count() >= 4) {
        for (start, _) in logs.match_indices(secret) {
            hidden[start..start + secret.len()].fill(true);
        }
    }
    if !hidden.contains(&true) {
        return logs.to_owned();
    }
    let original = af_redact::scan_secret_spans(logs);
    if original.fail_closed {
        return "[REDACTED]".into();
    }
    let mut ranges = Vec::new();
    let mut offset = 0;
    for line in logs.split_inclusive('\n') {
        let end = offset + line.len();
        if hidden[offset..end].contains(&true) {
            ranges.push((
                offset,
                offset + line.strip_suffix('\n').unwrap_or(line).len(),
                true,
            ));
        }
        offset = end;
    }
    ranges.extend(original.spans.into_iter().map(|s| (s.start, s.end, false)));
    ranges.sort_unstable();
    let mut ranges = ranges.into_iter().peekable();
    let mut masked = String::with_capacity(logs.len());
    let mut copied = 0;
    while let Some((start, mut end, mut has_registered_value)) = ranges.next() {
        while let Some(next) = ranges.next_if(|next| next.0 < end) {
            end = end.max(next.1);
            has_registered_value |= next.2;
        }
        masked.push_str(&logs[copied..start]);
        if has_registered_value {
            masked.push_str("[REDACTED]");
        } else {
            masked.push_str(&af_redact::redacted_marker(&logs[start..end]));
        }
        copied = end;
    }
    masked.push_str(&logs[copied..]);
    masked
}

fn sanitize_logs(logs: &str, secrets: &[String]) -> LogRing {
    let mut ring = LogRing::default();
    let redacted = RedactedText::redact(&mask_log_lines(logs, secrets));
    for line in redacted.as_str().lines() {
        ring.append(&format!("{line}\n"));
    }
    ring
}

pub struct UiRecording {
    driver: SnapshotFixtureDriver,
    live: Option<super::LiveSurfaceDriver>,
    evidence: Evidence,
    secrets: Vec<String>,
    bundle_bytes: usize,
    logs: LogRing,
    page_offset: Option<usize>,
    selectors: Option<std::collections::BTreeSet<String>>,
}

impl UiRecording {
    pub fn start(
        lease_id: String,
        commit_sha: String,
        mut nodes: Vec<SemanticNode>,
        logs: &str,
    ) -> Result<Self, String> {
        validate_binding(&lease_id, &commit_sha, None)?;
        let secrets = secure_values(&nodes);
        if secrets.iter().any(|s| {
            lease_id == *s
                || commit_sha == *s
                || (s.chars().count() >= 4 && (lease_id.contains(s) || commit_sha.contains(s)))
        }) {
            return Err("sensitive evidence binding".into());
        }
        sanitize_nodes(&mut nodes, &secrets);
        let logs = sanitize_logs(logs, &secrets);
        let driver = SnapshotFixtureDriver::new(nodes.clone());
        let evidence = Evidence {
            lease_id,
            commit_sha,
            nodes,
            logs: logs
                .select(0, None, usize::MAX)
                .lines
                .into_iter()
                .map(|line| line.text.clone())
                .collect(),
            entries: Vec::new(),
        };
        let bundle_bytes = serde_json::to_vec(&evidence)
            .expect("serializable evidence")
            .len();
        if bundle_bytes > super::replay::MAX_BUNDLE_BYTES {
            return Err("evidence size limit".into());
        }
        Ok(Self {
            driver,
            live: None,
            evidence,
            secrets,
            bundle_bytes,
            logs,
            page_offset: None,
            selectors: None,
        })
    }

    pub async fn start_live(
        lease: String,
        commit: String,
        session: Option<&str>,
    ) -> Result<Self, String> {
        Self::start_with_live_driver(
            lease,
            commit,
            super::LiveSurfaceDriver::configured_for(session),
        )
        .await
    }

    pub async fn start_with_live_driver(
        lease: String,
        commit: String,
        mut live: super::LiveSurfaceDriver,
    ) -> Result<Self, String> {
        validate_binding(&lease, &commit, None)?;
        let nodes = live.observe().await.map_err(|e| e.to_string())?.to_vec();
        let mut recording = Self::start(lease, commit, nodes, "")?;
        recording.live = Some(live);
        Ok(recording)
    }

    async fn refresh(&mut self) -> Result<(), String> {
        if let Some(driver) = &mut self.live {
            self.driver = SnapshotFixtureDriver::new(
                driver.observe().await.map_err(|e| e.to_string())?.to_vec(),
            );
        }
        Ok(())
    }

    pub fn from_dom(
        lease_id: String,
        commit_sha: String,
        dom: &serde_json::Value,
        logs: &str,
    ) -> Result<Self, String> {
        Self::start(
            lease_id,
            commit_sha,
            nodes_from_dom(dom).map_err(|_| "invalid DOM snapshot")?,
            logs,
        )
    }

    pub fn use_feature_map(&mut self, repo: &std::path::Path) -> Result<(), String> {
        let source = std::fs::read_to_string(repo.join("docs/qa/desk-feature-map.md"))
            .map_err(|_| "cannot read desk feature map")?;
        self.selectors = Some(
            source
                .split('`')
                .skip(1)
                .step_by(2)
                .map(str::to_owned)
                .collect(),
        );
        Ok(())
    }

    pub fn logs(&self, since: u64, filter: Option<&str>, max_lines: usize) -> super::LogPage<'_> {
        self.logs.select(since, filter, max_lines)
    }

    pub async fn page(&mut self, offset: Option<usize>) -> Result<CompactSnapshot, String> {
        self.refresh().await?;
        self.page_offset = offset;
        self.snapshot()
    }

    pub fn snapshot(&self) -> Result<CompactSnapshot, String> {
        self.snapshot_of(self.driver.nodes())
    }

    fn snapshot_of(&self, nodes: &[SemanticNode]) -> Result<CompactSnapshot, String> {
        let nodes = nodes
            .iter()
            .cloned()
            .map(RedactedNode::from_safe)
            .collect::<Vec<_>>();
        super::compact_snapshot::snapshot_page(&nodes, self.page_offset).map_err(str::to_owned)
    }

    fn target(&self, reference: &str) -> Result<TraceTargetDescriptor, String> {
        let target = self
            .snapshot()?
            .refs
            .remove(reference)
            .ok_or("unknown snapshot reference")?;
        if let Some(map) = &self.selectors
            && let Some(selector) = target.surface.selector(&target.test_id)
            && !map.contains(&selector)
        {
            return Err("selector absent from desk feature map".into());
        }
        Ok(target)
    }

    fn append(&mut self, operation: Operation) -> Result<(), String> {
        let previous = self
            .evidence
            .entries
            .last()
            .map(|e| e.sha256.clone())
            .unwrap_or_else(|| self.evidence.seed());
        let entry = Entry {
            sha256: digest(&(&previous, &operation)),
            operation,
        };
        let bytes = serde_json::to_vec(&entry)
            .expect("serializable evidence entry")
            .len()
            + usize::from(!self.evidence.entries.is_empty());
        if self.bundle_bytes + bytes > super::replay::MAX_BUNDLE_BYTES {
            return Err("evidence size limit".into());
        }
        self.bundle_bytes += bytes;
        self.evidence.entries.push(entry);
        Ok(())
    }

    pub async fn act(
        &mut self,
        reference: &str,
        action: Action,
    ) -> Result<CompactSnapshot, String> {
        let target = self.target(reference)?;
        self.refresh().await?;
        let before = self.driver.nodes();
        let (index, _) = relocate_target(&target, before).map_err(|e| format!("{e:?}"))?;
        match &action {
            Action::Fill { value } | Action::Select { value } | Action::Press { key: value }
                if before[index].secure
                    || self.secrets.iter().any(|secret| {
                        value == secret || (secret.chars().count() >= 4 && value.contains(secret))
                    })
                    || RedactedText::try_from_clean(value).is_err() =>
            {
                return Err("sensitive input cannot be recorded".into());
            }
            _ => {}
        }
        let next = if let Some(driver) = &mut self.live {
            driver
                .apply(index, &action)
                .await
                .map_err(|e| e.to_string())?;
            SnapshotFixtureDriver::new(driver.observe().await.map_err(|e| e.to_string())?.to_vec())
        } else {
            let mut next = SnapshotFixtureDriver::new(before.to_vec());
            next.act(index, &action)?;
            next
        };
        let anchors = compute_delta_anchors(before, next.nodes()).map_err(|e| format!("{e:?}"))?;
        let snapshot = self.snapshot_of(next.nodes())?;
        self.append(Operation::Act {
            target,
            action,
            anchors,
        })?;
        self.driver = next;
        Ok(snapshot)
    }

    pub async fn assert_ref(
        &mut self,
        reference: &str,
        expected_text: Option<String>,
    ) -> Result<(), String> {
        let target = self.target(reference)?;
        self.refresh().await?;
        let assertion = match expected_text {
            Some(text) => UiAssertion::TextEquals { target, text },
            None => UiAssertion::Exists { target },
        };
        assertion.verify(self.driver.nodes())?;
        self.append(Operation::Assert { assertion })
    }

    pub fn bundle(&self) -> Result<String, String> {
        if self.evidence.entries.is_empty() {
            return Err("empty recording".into());
        }
        serde_json::to_string(&self.evidence).map_err(|_| "invalid recording".into())
    }
}
