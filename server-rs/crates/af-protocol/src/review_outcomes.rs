use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Serialize, Deserialize)]
pub struct ReviewBucket {
    pub eligible: u64,
    pub direct: u64,
    pub upper: u64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ReviewStats {
    pub small: ReviewBucket,
    pub large: ReviewBucket,
    pub pending: u64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ReviewFeedback {
    pub true_defect: u64,
    pub false_positive: u64,
    pub non_reviewable_escape: u64,
    pub unclear: u64,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OwnerVerdict {
    TrueDefect,
    FalsePositive,
    NonReviewableEscape,
    Unclear,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ReviewCandidate {
    pub origin: String,
    pub fix: String,
    pub days: f64,
    pub via_inner_merge: bool,
    pub owner_verdict: Option<OwnerVerdict>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ModelRun<S> {
    pub provider: String,
    pub model: String,
    pub run: String,
    pub at: u64,
    pub score: S,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ModelScores<S> {
    pub project: String,
    pub seal: String,
    pub models: BTreeMap<String, ModelRun<S>>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ProjectReviewOutcomes<S> {
    pub at: u64,
    pub head: String,
    pub stats: ReviewStats,
    pub feedback: ReviewFeedback,
    pub needs_case: u64,
    pub links_checked: u64,
    pub review_score: Option<S>,
    pub model_scores: Option<ModelScores<S>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub candidates: Option<Vec<ReviewCandidate>>,
}
