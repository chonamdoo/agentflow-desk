use serde_json::Value;

use crate::decision_evidence::EvidenceNormalizationSummary;
use crate::decision_grounding::GroundingSummary;

#[derive(Debug, Clone, Default)]
pub struct SessionGenuiBlocks {
    pub entries: Vec<Value>,
    pub stats: Vec<SessionBlockStats>,
}

#[derive(Debug, Clone, Default)]
pub struct SessionBlockStats {
    pub normalization: EvidenceNormalizationSummary,
    pub grounding: GroundingSummary,
}
