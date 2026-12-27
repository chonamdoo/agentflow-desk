use crate::judge::{GateDecision, GateGuards, judge};
use crate::manifest::ReviewManifest;
use crate::rounds::RoundState;
use crate::sha256_hex;
use crate::submission::{
    Finding, ReviewSubmission, Verdict, normalize_model_family, parse_submission_json,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const DIRECTORY_ENV: &str = "AFDESK_FACTORY_EVIDENCE_DIR";

pub fn private_directory(path: &Path, project: &Path) -> Result<PathBuf, &'static str> {
    if !path.is_absolute() {
        return Err("absolute_evidence_directory_required");
    }
    let meta = path
        .symlink_metadata()
        .map_err(|_| "missing_evidence_directory")?;
    if !meta.is_dir() {
        return Err("invalid_evidence_directory");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o077 != 0 {
            return Err("private_evidence_directory_required");
        }
    }
    let root = path
        .canonicalize()
        .map_err(|_| "invalid_evidence_directory")?;
    if root.starts_with(
        project
            .canonicalize()
            .map_err(|_| "invalid_project_directory")?,
    ) {
        return Err("evidence_directory_inside_project");
    }
    Ok(root)
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Target {
    project: String,
    run: String,
    head: String,
}

fn digest(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()) && s.bytes().any(|b| b != b'0')
}

impl Target {
    pub fn new(project: &str, run: &str, head: &str) -> Result<Self, &'static str> {
        if [project, run].iter().any(|s| {
            s.trim().is_empty()
                || s.trim() != *s
                || s.len() > 256
                || s.chars().any(char::is_control)
        }) || !matches!(head.len(), 40 | 64)
            || !head.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err("invalid_evidence_target");
        }
        Ok(Self {
            project: project.into(),
            run: run.into(),
            head: head.to_ascii_lowercase(),
        })
    }

    pub fn path(&self, root: &Path) -> PathBuf {
        let key = sha256_hex(format!("{}\0{}\0{}", self.project, self.run, self.head).as_bytes());
        root.join(format!("{key}.json"))
    }

    pub fn accepts(&self, bytes: &[u8]) -> bool {
        if bytes.len() > 8192 {
            return false;
        }
        let Ok(receipt) = serde_json::from_slice::<Receipt>(bytes) else {
            return false;
        };
        let Ok(checksum) = receipt.checksum() else {
            return false;
        };
        checksum == receipt.checksum
            && receipt.schema == "af-local-readiness/1"
            && &receipt.target == self
            && receipt.regressions > 0
            && receipt.reviews.head == self.head
            && receipt.reviews.submissions[0] != receipt.reviews.submissions[1]
            && receipt.reviews.submissions.iter().all(|s| digest(s))
            && digest(&receipt.reviews.manifest)
            && digest(&receipt.report)
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reviews {
    head: String,
    manifest: String,
    submissions: [String; 2],
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    schema: String,
    target: Target,
    regressions: usize,
    reviews: Reviews,
    report: String,
    checksum: String,
}

impl Receipt {
    fn checksum(&self) -> Result<String, &'static str> {
        serde_json::to_vec(&(
            &self.schema,
            &self.target,
            self.regressions,
            &self.reviews,
            &self.report,
        ))
        .map(|bytes| sha256_hex(&bytes))
        .map_err(|_| "receipt_encoding")
    }
}

impl Reviews {
    pub fn receipt(
        self,
        target: Target,
        regressions: usize,
        report: &[u8],
    ) -> Result<Vec<u8>, &'static str> {
        if regressions == 0 || report.is_empty() || self.head != target.head {
            return Err("missing_or_mismatched_execution");
        }
        let mut receipt = Receipt {
            schema: "af-local-readiness/1".into(),
            target,
            regressions,
            reviews: self,
            report: sha256_hex(report),
            checksum: String::new(),
        };
        receipt.checksum = receipt.checksum()?;
        serde_json::to_vec(&receipt).map_err(|_| "receipt_encoding")
    }
}

pub fn review_pair(manifest: &ReviewManifest, inputs: [&str; 2]) -> Result<Reviews, &'static str> {
    review_pair_with_round_state(manifest, inputs, &RoundState::default())
}

pub fn review_pair_with_round_state(
    manifest: &ReviewManifest,
    inputs: [&str; 2],
    round_state: &RoundState,
) -> Result<Reviews, &'static str> {
    if !round_state.check_invariants().is_empty() {
        return Err("round_state_invariant_violation");
    }
    let count = manifest.reviewable_paths().len();
    if count == 0 || !(1..=crate::rounds::MAX_REVIEW_ROUNDS).contains(&manifest.round) {
        return Err("expected_full_review");
    }
    let sha = manifest.canonical_sha256();
    let parse = |raw: &str| -> Result<ReviewSubmission, &'static str> {
        #[derive(Deserialize)]
        struct Binding {
            manifest_sha256: String,
        }
        let binding =
            serde_json::from_str::<Binding>(raw).map_err(|_| "missing_manifest_digest")?;
        if binding.manifest_sha256 != sha {
            return Err("stale_manifest");
        }
        let sub = parse_submission_json(raw).map_err(|_| "invalid_review")?;
        let result = judge(manifest, &sub, round_state, &GateGuards::default());
        if sub.round != manifest.round
            || sub.reviewer.session.trim().is_empty()
            || sub.escalate.is_some()
            || !result.author_self_close_blocked.is_empty()
            || result.decision != GateDecision::Accept
            || result.effective_verdict != Verdict::Approve
            || result.coverage.reviewed != count
            || result.coverage.skipped > 0
            || sub.findings.iter().any(Finding::blocks_unresolved_approval)
        {
            return Err("review_requires_action");
        }
        Ok(sub)
    };
    let a = parse(inputs[0])?;
    let b = parse(inputs[1])?;
    let left = normalize_model_family(&a.reviewer.model);
    let right = normalize_model_family(&b.reviewer.model);
    if left.is_empty()
        || right.is_empty()
        || left == right
        || a.reviewer.session.trim() == b.reviewer.session.trim()
    {
        return Err("independent_reviews_required");
    }
    Ok(Reviews {
        head: manifest.head_sha.to_ascii_lowercase(),
        manifest: sha,
        submissions: inputs.map(|raw| sha256_hex(raw.as_bytes())),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::{ManifestBuildInput, build_manifest};
    use crate::policy::GatePolicy;
    use serde_json::{Value, json};
    fn manifest() -> ReviewManifest {
        build_manifest(&ManifestBuildInput {
            base_sha: &"b".repeat(40),
            range_base_sha: &"b".repeat(40),
            head_sha: &"a".repeat(40),
            round: 1,
            diff_text: "diff --git a/src/file.rs b/src/file.rs\n--- a/src/file.rs\n+++ b/src/file.rs\n@@ -1 +1 @@\n-old\n+new\n",
            expected_paths: None,
            diff_truncated: false,
            policy: &GatePolicy::default(),
            policy_sha256: None,
        })
    }
    fn review(m: &ReviewManifest, id: &str) -> Value {
        json!({"reviewer":{"provider":id,"model":id,"session":id},"head_sha":m.head_sha,"manifest_sha256":m.canonical_sha256(),"round":m.round,"verdict":"approve","coverage":[{"path":"src/file.rs","state":{"status":"reviewed"}}]})
    }
    #[test]
    fn independence_is_separate_from_approval_and_coverage() {
        let m = manifest();
        let a = review(&m, "alpha").to_string();
        let mut b = review(&m, "beta");
        let check = |v: &Value| review_pair(&m, [&a, &v.to_string()]);
        check(&b).unwrap();
        for (key, bad) in [
            ("head_sha", json!("wrong")),
            ("round", json!(2)),
            ("coverage", json!([])),
            ("manifest_sha256", json!("obsolete")),
            ("verdict", json!("request_changes")),
            (
                "findings",
                json!([{"severity":"major","message":"incorrect output"}]),
            ),
        ] {
            let mut other = b.clone();
            other[key] = bad;
            assert!(check(&other).is_err(), "{key}");
        }
        b["reviewer"]["session"] = json!("alpha");
        assert_eq!(check(&b).unwrap_err(), "independent_reviews_required");
        b["reviewer"]["session"] = json!("another");
        b["reviewer"]["model"] = json!("vendor/alpha");
        assert_eq!(check(&b).unwrap_err(), "independent_reviews_required");
    }
    #[test]
    fn later_reviews_must_match_the_bound_round_and_cap() {
        for round in 0..=4 {
            let mut m = manifest();
            m.round = round;
            let a = review(&m, "alpha").to_string();
            let mut b = review(&m, "beta");
            assert_eq!(
                review_pair(&m, [&a, &b.to_string()]).is_ok(),
                (1..=3).contains(&round)
            );
            b["round"] = json!(round + 1);
            assert!(review_pair(&m, [&a, &b.to_string()]).is_err());
        }
    }
    #[test]
    fn reject_crossed_target_empty_run_and_incomplete_receipts() {
        let mut m = manifest();
        m.head_sha.make_ascii_uppercase();
        let reviews = || {
            review_pair(
                &m,
                [
                    &review(&m, "alpha").to_string(),
                    &review(&m, "beta").to_string(),
                ],
            )
            .unwrap()
        };
        let target = || Target::new("desk", "r1", &m.head_sha).unwrap();
        assert!(reviews().receipt(target(), 0, b"report").is_err());
        let raw = reviews().receipt(target(), 1, b"report").unwrap();
        assert!(target().accepts(&raw));
        assert!(!target().accepts(&raw[..raw.len() - 1]));
        for wrong in [
            Target::new("other", "r1", &m.head_sha),
            Target::new("desk", "r2", &m.head_sha),
            Target::new("desk", "r1", &"c".repeat(40)),
        ] {
            assert!(!wrong.unwrap().accepts(&raw));
        }
        let mut value: Value = serde_json::from_slice(&raw).unwrap();
        value["regressions"] = json!(2);
        assert!(!target().accepts(&serde_json::to_vec(&value).unwrap()));
        value["regressions"] = json!(0);
        assert!(!target().accepts(&serde_json::to_vec(&value).unwrap()));
    }

    #[test]
    fn review_pair_enforces_round_state_invariants_i3_and_i9() {
        use crate::rounds::{MAX_REJECTIONS_PER_ROUND, RoundStage};
        use crate::submission::{
            FindingCloser, FindingKind, FindingOutcome, FindingRecord, FindingState, Lens,
            Severity, Side, compute_finding_id,
        };

        let m = manifest();
        let a = review(&m, "alpha").to_string();
        let b = review(&m, "beta").to_string();

        let valid_state = RoundState {
            stage: RoundStage::Reviewing,
            current_head_sha: Some(m.head_sha.clone()),
            manifest_head_sha: Some(m.head_sha.clone()),
            round: 1,
            opened_rounds: 1,
            rejections_in_round: 0,
            ..RoundState::default()
        };
        assert!(review_pair_with_round_state(&m, [&a, &b], &valid_state).is_ok());

        let too_many_rejections = RoundState {
            rejections_in_round: MAX_REJECTIONS_PER_ROUND + 1,
            ..valid_state.clone()
        };
        assert_eq!(
            review_pair_with_round_state(&m, [&a, &b], &too_many_rejections).unwrap_err(),
            "round_state_invariant_violation"
        );

        let too_many_rounds = RoundState {
            opened_rounds: crate::rounds::MAX_REVIEW_ROUNDS + 1,
            ..valid_state.clone()
        };
        assert_eq!(
            review_pair_with_round_state(&m, [&a, &b], &too_many_rounds).unwrap_err(),
            "round_state_invariant_violation"
        );

        let round_gt_opened = RoundState {
            round: 2,
            opened_rounds: 1,
            ..valid_state.clone()
        };
        assert_eq!(
            review_pair_with_round_state(&m, [&a, &b], &round_gt_opened).unwrap_err(),
            "round_state_invariant_violation"
        );

        let fid = compute_finding_id(&Finding {
            severity: Severity::Blocking,
            kind: FindingKind::Defect,
            lens: Lens::Bug,
            path: Some("src/file.rs".into()),
            line: Some(1),
            side: Side::New,
            snippet: None,
            class: None,
            message: "null deref".into(),
        });
        let open_blocking = FindingRecord {
            finding_id: fid.clone(),
            path: Some("src/file.rs".into()),
            severity: Severity::Blocking,
            kind: FindingKind::Defect,
            lens: Lens::Bug,
            first_round: 1,
            age: Default::default(),
            corroborated_by: 1,
            state: FindingState::Open,
            outcome: None,
            closed_by: None,
            reason_sha256: None,
            repeats: 0,
        };

        let invalid_closed = FindingRecord {
            state: FindingState::Closed,
            outcome: Some(FindingOutcome::ReviewerWrong),
            closed_by: Some(FindingCloser::Author),
            ..open_blocking.clone()
        };
        let i9_closed_state = RoundState {
            closed_findings: vec![invalid_closed],
            ..valid_state.clone()
        };
        assert_eq!(
            review_pair_with_round_state(&m, [&a, &b], &i9_closed_state).unwrap_err(),
            "round_state_invariant_violation"
        );

        let i9_open_state = RoundState {
            open_findings: vec![open_blocking],
            ..valid_state.clone()
        };
        assert_eq!(
            review_pair_with_round_state(&m, [&a, &b], &i9_open_state).unwrap_err(),
            "review_requires_action"
        );

        let mut reviewer_accepted_a = review(&m, "alpha");
        reviewer_accepted_a["responses"] = json!([{
            "finding_id": fid,
            "accepted": true,
            "outcome": "intentional",
            "reason_sha256": "deadbeef"
        }]);
        let mut self_close = review(&m, "beta");
        self_close["responses"] = json!([{
            "finding_id": fid,
            "accepted": false,
            "outcome": "reviewer_wrong",
            "reason_sha256": "deadbeef"
        }]);
        let self_close_sub = parse_submission_json(&self_close.to_string()).unwrap();
        let self_close_report = judge(&m, &self_close_sub, &i9_open_state, &GateGuards::default());
        assert_eq!(
            self_close_report.author_self_close_blocked,
            vec![fid.clone()]
        );
        assert_eq!(
            review_pair_with_round_state(
                &m,
                [&reviewer_accepted_a.to_string(), &self_close.to_string()],
                &i9_open_state
            )
            .unwrap_err(),
            "review_requires_action"
        );

        let mut at_rej_cap = valid_state;
        at_rej_cap.rejections_in_round = MAX_REJECTIONS_PER_ROUND;
        at_rej_cap.open_findings = i9_open_state.open_findings.clone();
        assert_eq!(
            review_pair_with_round_state(&m, [&a, &b], &at_rej_cap).unwrap_err(),
            "review_requires_action"
        );

        let mut reviewer_accepted_b = review(&m, "beta");
        reviewer_accepted_b["responses"] = json!([{
            "finding_id": fid,
            "accepted": true,
            "outcome": "intentional",
            "reason_sha256": "deadbeef"
        }]);
        assert_eq!(
            review_pair_with_round_state(
                &m,
                [&a, &reviewer_accepted_b.to_string()],
                &i9_open_state
            )
            .unwrap_err(),
            "review_requires_action"
        );
        assert!(
            review_pair_with_round_state(
                &m,
                [
                    &reviewer_accepted_a.to_string(),
                    &reviewer_accepted_b.to_string()
                ],
                &i9_open_state
            )
            .is_ok()
        );
    }
}
