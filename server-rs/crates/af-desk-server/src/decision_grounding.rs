use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use af_desk_db::DeskDb;
use serde_json::{Map, Value};

use crate::conversation_grounding::{
    CODE_INVALID_EVIDENCE, ConversationRefVerifier, ConversationScope, RefVerdict,
};

pub use crate::agy_routing::ActionProposalSpec;
use crate::decision_evidence::{
    CardEvidence, EvidenceClaim, EvidenceItem, GENUI_CONTAINER_PATHS, MAX_EVIDENCE_JSON_BYTES,
    MAX_UNVERIFIED_ITEMS, OptionClaims, Recommendation, UnverifiedItem,
    container_has_any_evidence_field, evidence_rejected_card, genui_block_allows_options,
    resolve_genui_options_key,
};
use crate::decision_grounding_scalars::{
    FILE_ADMIT_SKIP, GROUNDING_LINE_OUT_OF_RANGE, admit_grounding_file, classify_line_range,
};
use crate::file_line_check::{
    count_segment_lines, file_line_numbers_valid, normalize_file_line_path, relative_segments,
};

pub const CODE_FILE_NOT_FOUND: &str = "file_not_found";
pub const CODE_LINE_OUT_OF_RANGE: &str = "line_out_of_range";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GroundingSummary {
    pub dropped_evidence: usize,
    pub moved: usize,
    pub recommendation_removed: bool,
    pub grounding_skipped: usize,
    pub filled: usize,
    pub moved_codes: BTreeMap<&'static str, usize>,
}

impl GroundingSummary {
    fn note_moved(&mut self, code: &'static str) {
        self.moved += 1;
        *self.moved_codes.entry(code).or_insert(0) += 1;
    }

    fn merge(&mut self, other: &GroundingSummary) {
        self.dropped_evidence += other.dropped_evidence;
        self.moved += other.moved;
        self.recommendation_removed |= other.recommendation_removed;
        self.filled += other.filled;
        self.grounding_skipped += other.grounding_skipped;
        for (code, count) in &other.moved_codes {
            *self.moved_codes.entry(code).or_insert(0) += count;
        }
    }

    pub fn format_mcp_summary(&self) -> String {
        format!(
            "file_line_grounding dropped_evidence={} moved={} recommendation_removed={} skipped={}",
            self.dropped_evidence, self.moved, self.recommendation_removed, self.grounding_skipped
        )
    }
}

type LineCount = Result<usize, &'static str>;

pub struct FileLineGrounder {
    root: Option<PathBuf>,
    lines: HashMap<String, LineCount>,
    conversation: ConversationRefVerifier,
}

impl FileLineGrounder {
    pub fn new(root: Option<&Path>) -> Self {
        Self {
            root: root.and_then(|r| std::fs::canonicalize(r).ok()),
            lines: HashMap::new(),
            conversation: ConversationRefVerifier::unscoped(),
        }
    }

    pub fn with_conversation(mut self, conversation: ConversationRefVerifier) -> Self {
        self.conversation = conversation;
        self
    }

    fn check(
        &mut self,
        item: &mut EvidenceItem,
        summary: &mut GroundingSummary,
    ) -> Option<&'static str> {
        if item.kind == "conversation_ref" {
            let quote = item.quote.as_deref().unwrap_or_default();
            return match self.conversation.verify(item.message_id.as_deref(), quote) {
                RefVerdict::Rejected(code) => Some(code),
                RefVerdict::Verified { message_id } => {
                    if item.message_id.as_deref() != Some(message_id.as_str()) {
                        item.message_id = Some(message_id);
                        summary.filled += 1;
                    }
                    None
                }
            };
        }
        if item.kind != "file_line" {
            return None;
        }
        let path = item.path.as_deref().unwrap_or_default();
        let Ok(segments) =
            normalize_file_line_path(path).and_then(|valid| relative_segments(&valid))
        else {
            return Some(CODE_FILE_NOT_FOUND);
        };
        let line = item.line.unwrap_or(0);
        if !file_line_numbers_valid(line, item.line_end) {
            return Some(CODE_FILE_NOT_FOUND);
        }
        let Some(root) = self.root.as_deref() else {
            return Some(CODE_FILE_NOT_FOUND);
        };
        let key = segments
            .iter()
            .map(|seg| seg.to_string_lossy())
            .collect::<Vec<_>>()
            .join("/");
        let admission =
            admit_grounding_file(self.lines.len() as u64, self.lines.contains_key(&key));
        if admission == FILE_ADMIT_SKIP {
            summary.grounding_skipped += 1;
            return None;
        }
        let count = match *self.lines.entry(key).or_insert_with(|| {
            count_segment_lines(&segments, Some(root)).map_err(|_| CODE_FILE_NOT_FOUND)
        }) {
            Ok(count) => count,
            Err(code) => return Some(code),
        };
        let verdict = classify_line_range(
            u64::from(line),
            u64::from(item.line_end.unwrap_or(0)),
            item.line_end.is_some(),
            count as u64,
        );
        (verdict == GROUNDING_LINE_OUT_OF_RANGE).then_some(CODE_LINE_OUT_OF_RANGE)
    }

    fn ground_claims(
        &mut self,
        claims: &mut Vec<EvidenceClaim>,
        option_id: Option<&str>,
        field: &str,
        moved: &mut Vec<UnverifiedItem>,
        summary: &mut GroundingSummary,
    ) {
        for mut claim in std::mem::take(claims) {
            let mut last_code = None;
            claim
                .evidence
                .retain_mut(|ev| match self.check(ev, summary) {
                    Some(code) => {
                        last_code = Some(code);
                        summary.dropped_evidence += 1;
                        false
                    }
                    None => true,
                });
            match last_code {
                Some(code) if claim.evidence.is_empty() => {
                    moved.push(UnverifiedItem {
                        text: claim.text,
                        option_id: option_id.map(ToString::to_string),
                        field: Some(field.to_string()),
                        origin: "host".to_string(),
                        code: Some(code.to_string()),
                    });
                    summary.note_moved(code);
                }
                _ => claims.push(claim),
            }
        }
    }

    pub fn ground_card(
        &mut self,
        options: &mut [(Option<String>, OptionClaims)],
        block_claims: &mut OptionClaims,
        evidence: &mut CardEvidence,
    ) -> GroundingSummary {
        let mut summary = GroundingSummary::default();
        let mut moved = Vec::new();
        for (option_id, claims) in options.iter_mut() {
            let id = option_id.as_deref();
            for (field, list) in [
                ("impact", &mut claims.impact),
                ("pros", &mut claims.pros),
                ("cons", &mut claims.cons),
            ] {
                self.ground_claims(list, id, field, &mut moved, &mut summary);
            }
        }
        for (field, list) in [
            ("impact", &mut block_claims.impact),
            ("pros", &mut block_claims.pros),
            ("cons", &mut block_claims.cons),
        ] {
            self.ground_claims(list, None, field, &mut moved, &mut summary);
        }
        if let Some(rec) = evidence.recommendation.as_mut() {
            let before = rec.evidence.len();
            rec.evidence
                .retain_mut(|ev| self.check(ev, &mut summary).is_none());
            let dropped = before - rec.evidence.len();
            summary.dropped_evidence += dropped;
            if dropped > 0 && rec.evidence.is_empty() {
                moved.push(UnverifiedItem {
                    text: rec.reason.clone(),
                    option_id: Some(rec.option_id.clone()),
                    field: Some("recommendation".to_string()),
                    origin: "host".to_string(),
                    code: Some(CODE_INVALID_EVIDENCE.to_string()),
                });
                summary.note_moved(CODE_INVALID_EVIDENCE);
                summary.recommendation_removed = true;
                evidence.recommendation = None;
            }
        }
        evidence.unverified.extend(moved);
        if evidence.unverified.len() > MAX_UNVERIFIED_ITEMS {
            let extra = (evidence.unverified.len() - MAX_UNVERIFIED_ITEMS) as u32;
            evidence.unverified.truncate(MAX_UNVERIFIED_ITEMS);
            evidence.unverified_overflow = evidence.unverified_overflow.saturating_add(extra);
        }
        summary
    }

    pub(crate) fn ground_action_proposal(
        &mut self,
        spec: &mut ActionProposalSpec,
    ) -> GroundingSummary {
        let mut options: Vec<(Option<String>, OptionClaims)> = spec
            .options
            .iter_mut()
            .map(|opt| {
                (
                    Some(opt.option_id.clone()),
                    OptionClaims {
                        impact: std::mem::take(&mut opt.impact),
                        pros: std::mem::take(&mut opt.pros),
                        cons: std::mem::take(&mut opt.cons),
                    },
                )
            })
            .collect();
        let mut evidence = spec.evidence.take().map(|b| *b).unwrap_or_default();
        let summary = self.ground_card(&mut options, &mut OptionClaims::default(), &mut evidence);
        spec.evidence_summary.extra.grounding = summary.clone();
        evidence.grounding_skipped = summary.grounding_skipped as u32;
        for (opt, (_, claims)) in spec.options.iter_mut().zip(options) {
            opt.impact = claims.impact;
            opt.pros = claims.pros;
            opt.cons = claims.cons;
        }
        let oversize = serde_json::to_vec(&evidence)
            .map_or(true, |bytes| bytes.len() > MAX_EVIDENCE_JSON_BYTES);
        spec.evidence = if oversize {
            Some(Box::new(evidence_rejected_card()))
        } else {
            (!evidence.is_empty()).then(|| Box::new(evidence))
        };
        spec.grounded = true;
        summary
    }

    pub fn ground_genui_block(&mut self, block: &mut Value) -> GroundingSummary {
        let allow_options = genui_block_allows_options(block);
        let mut total = GroundingSummary::default();
        for path in GENUI_CONTAINER_PATHS {
            let Some(container) = container_at(block, path) else {
                continue;
            };
            if container_has_any_evidence_field(container, allow_options) {
                total.merge(&self.ground_genui_container(container, allow_options));
            } else {
                container.remove("groundingSkipped");
            }
        }
        total
    }

    fn ground_genui_container(
        &mut self,
        container: &mut Map<String, Value>,
        allow_options: bool,
    ) -> GroundingSummary {
        let options_key = resolve_genui_options_key(container, allow_options);
        let mut options: Vec<(Option<String>, OptionClaims)> = Vec::new();
        if let Some(key) = options_key
            && let Some(Value::Array(opts)) = container.get(key)
        {
            for opt in opts {
                let obj = opt.as_object();
                let id = obj
                    .and_then(|o| o.get("id"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
                options.push((id, claims_from_map(obj)));
            }
        }
        let mut block_claims = claims_from_map(Some(container));
        let mut evidence = CardEvidence {
            recommendation: container
                .get("recommendation")
                .and_then(|v| serde_json::from_value::<Recommendation>(v.clone()).ok()),
            unverified: container
                .get("unverified")
                .and_then(|v| serde_json::from_value::<Vec<UnverifiedItem>>(v.clone()).ok())
                .unwrap_or_default(),
            unverified_overflow: container
                .get("unverifiedOverflow")
                .and_then(Value::as_u64)
                .map_or(0, |n| n.min(u64::from(u32::MAX)) as u32),
            grounding_skipped: 0,
            triangulation: None,
        };
        let summary = self.ground_card(&mut options, &mut block_claims, &mut evidence);
        if summary.grounding_skipped > 0 {
            container.insert(
                "groundingSkipped".to_string(),
                Value::Number(summary.grounding_skipped.into()),
            );
        } else {
            container.remove("groundingSkipped");
        }
        if summary.dropped_evidence == 0 && summary.filled == 0 {
            return summary;
        }
        if let Some(key) = options_key
            && let Some(Value::Array(opts)) = container.get_mut(key)
        {
            for (opt, (_, claims)) in opts.iter_mut().zip(options) {
                if let Some(obj) = opt.as_object_mut() {
                    write_claims(obj, &claims);
                }
            }
        }
        write_claims(container, &block_claims);
        match &evidence.recommendation {
            Some(rec) => {
                if let Ok(val) = serde_json::to_value(rec) {
                    container.insert("recommendation".to_string(), val);
                }
            }
            None => {
                container.remove("recommendation");
            }
        }
        if evidence.unverified.is_empty() {
            container.remove("unverified");
        } else if let Ok(val) = serde_json::to_value(&evidence.unverified) {
            container.insert("unverified".to_string(), val);
        }
        if evidence.unverified_overflow > 0 {
            container.insert(
                "unverifiedOverflow".to_string(),
                Value::Number(evidence.unverified_overflow.into()),
            );
        }
        summary
    }
}

pub fn container_at<'a>(root: &'a mut Value, path: &[&str]) -> Option<&'a mut Map<String, Value>> {
    let mut cur = root;
    for key in path {
        cur = cur.as_object_mut()?.get_mut(*key)?;
    }
    cur.as_object_mut()
}

fn claims_from_map(map: Option<&Map<String, Value>>) -> OptionClaims {
    let list = |key: &str| -> Vec<EvidenceClaim> {
        map.and_then(|m| m.get(key))
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default()
    };
    OptionClaims {
        impact: list("impact"),
        pros: list("pros"),
        cons: list("cons"),
    }
}

fn write_claims(map: &mut Map<String, Value>, claims: &OptionClaims) {
    for (key, list) in [
        ("impact", &claims.impact),
        ("pros", &claims.pros),
        ("cons", &claims.cons),
    ] {
        match serde_json::to_value(list) {
            Ok(val) if !list.is_empty() => {
                map.insert(key.to_string(), val);
            }
            _ => {
                map.remove(key);
            }
        }
    }
}

pub async fn ground_in_blocking<T, F>(
    root: Option<PathBuf>,
    conversation: ConversationScope,
    value: &mut T,
    apply: F,
) -> GroundingSummary
where
    T: Clone + Send + 'static,
    F: Fn(&mut FileLineGrounder, &mut T) -> GroundingSummary + Copy + Send + 'static,
{
    let mut owned = value.clone();
    let joined = tokio::task::spawn_blocking(move || {
        let mut grounder = FileLineGrounder::new(root.as_deref())
            .with_conversation(ConversationRefVerifier::new(conversation));
        let summary = apply(&mut grounder, &mut owned);
        (owned, summary)
    })
    .await;
    match joined {
        Ok((grounded, summary)) => {
            *value = grounded;
            summary
        }
        Err(_) => apply(&mut FileLineGrounder::new(None), value),
    }
}

pub async fn ground_genui_block_in(
    root: Option<PathBuf>,
    conversation: ConversationScope,
    block: &mut Value,
) -> GroundingSummary {
    ground_in_blocking(
        root,
        conversation,
        block,
        FileLineGrounder::ground_genui_block,
    )
    .await
}

pub(crate) fn proposal_project_id(spec: &ActionProposalSpec) -> Option<String> {
    let mut found: Option<&str> = None;
    for opt in &spec.options {
        let pid = opt
            .params
            .as_ref()
            .and_then(|p| p.get("projectId"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let Some(pid) = pid {
            match found {
                None => found = Some(pid),
                Some(prev) if prev == pid => {}
                Some(_) => return None,
            }
        }
    }
    found.map(ToString::to_string)
}

#[derive(Clone)]
pub struct RoomGroundingScope {
    db: Arc<DeskDb>,
    data_dir: PathBuf,
    room_id: String,
    pub history: Option<Arc<[String]>>,
}

impl std::fmt::Debug for RoomGroundingScope {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RoomGroundingScope")
            .field("room_id", &self.room_id)
            .finish()
    }
}

impl PartialEq for RoomGroundingScope {
    fn eq(&self, other: &Self) -> bool {
        self.room_id == other.room_id && self.data_dir == other.data_dir
    }
}

impl Eq for RoomGroundingScope {}

impl RoomGroundingScope {
    pub fn new(db: Arc<DeskDb>, data_dir: PathBuf, room_id: String) -> Self {
        Self {
            db,
            data_dir,
            room_id,
            history: None,
        }
    }

    fn resolve_root(&self, project_id: Option<&str>) -> PathBuf {
        crate::registered_repo::registered_repo_root(&self.db, project_id).unwrap_or_else(|| {
            crate::workspace_isolation::planned_room_workspace_dir(
                &self.data_dir,
                Some(&self.room_id),
            )
        })
    }

    pub async fn ground(&self, spec: &mut ActionProposalSpec) -> GroundingSummary {
        if spec.grounded {
            return GroundingSummary::default();
        }
        let project_id = proposal_project_id(spec);
        let scope = self.clone();
        let mut owned = spec.clone();
        let joined = tokio::task::spawn_blocking(move || {
            let root = scope.resolve_root(project_id.as_deref());
            let mut grounder =
                FileLineGrounder::new(Some(&root)).with_conversation(ConversationRefVerifier::new(
                    ConversationScope::room(Arc::clone(&scope.db), &scope.room_id),
                ));
            let summary = grounder.ground_action_proposal(&mut owned);
            (owned, summary)
        })
        .await;
        match joined {
            Ok((grounded, summary)) => {
                *spec = grounded;
                summary
            }
            Err(_) => FileLineGrounder::new(None).ground_action_proposal(spec),
        }
    }
}

#[cfg(test)]
fn ground_file_line_evidence(
    options: &mut [(Option<String>, OptionClaims)],
    block_claims: &mut OptionClaims,
    evidence: &mut CardEvidence,
    root: &Path,
) -> GroundingSummary {
    FileLineGrounder::new(Some(root)).ground_card(options, block_claims, evidence)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agy_routing::{redact_clean_text, validate_action_proposal};
    use crate::decision_evidence::normalize_genui_block_agent_input;
    use crate::decision_grounding_scalars::MAX_GROUNDING_FILES_PER_TURN;
    use crate::file_line_check::MAX_EVIDENCE_CHECK_FILE_BYTES;
    use crate::session_genui::build_session_genui_blocks;
    use serde_json::json;
    use std::fs;

    struct TempRoot(PathBuf);

    impl TempRoot {
        pub fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("af-grounding-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(&dir).expect("create temp root");
            Self(dir)
        }

        fn write(&self, rel: &str, content: &[u8]) {
            let path = self.0.join(rel);
            fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
            fs::write(path, content).expect("write file");
        }
    }

    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn file_claim(text: &str, path: &str, line: u32, line_end: Option<u32>) -> EvidenceClaim {
        EvidenceClaim {
            text: text.to_string(),
            evidence: vec![EvidenceItem {
                kind: "file_line".to_string(),
                path: Some(path.to_string()),
                line: Some(line),
                line_end,
                ..EvidenceItem::default()
            }],
        }
    }

    pub fn ground(
        claims: Vec<EvidenceClaim>,
        rec_evidence: Option<Vec<EvidenceItem>>,
        root: &Path,
    ) -> (OptionClaims, CardEvidence, GroundingSummary) {
        let mut options = vec![(
            Some("a".to_string()),
            OptionClaims {
                impact: claims,
                ..OptionClaims::default()
            },
        )];
        let mut evidence = CardEvidence {
            recommendation: rec_evidence.map(|evidence| Recommendation {
                option_id: "a".to_string(),
                reason: "작다".to_string(),
                evidence,
            }),
            ..CardEvidence::default()
        };
        let summary = ground_file_line_evidence(
            &mut options,
            &mut OptionClaims::default(),
            &mut evidence,
            root,
        );
        (options.remove(0).1, evidence, summary)
    }

    #[test]
    fn t1_existing_file_and_line_is_kept() {
        let root = TempRoot::new();
        root.write("src/lib.rs", b"a\nb\nc\n");
        let (claims, evidence, summary) = ground(
            vec![file_claim("ok", "src/lib.rs", 3, Some(3))],
            None,
            &root.0,
        );
        assert_eq!(claims.impact.len(), 1);
        assert!(evidence.unverified.is_empty());
        assert_eq!(summary, GroundingSummary::default());
    }

    #[test]
    fn t1_missing_file_moves_claim_with_file_not_found() {
        let root = TempRoot::new();
        let (claims, evidence, summary) = ground(
            vec![file_claim("gone", "src/none.rs", 1, None)],
            None,
            &root.0,
        );
        assert!(claims.impact.is_empty());
        assert_eq!(evidence.unverified.len(), 1);
        assert_eq!(
            evidence.unverified[0].code.as_deref(),
            Some("file_not_found")
        );
        assert_eq!(evidence.unverified[0].origin, "host");
        assert_eq!(evidence.unverified[0].option_id.as_deref(), Some("a"));
        assert_eq!(evidence.unverified[0].field.as_deref(), Some("impact"));
        assert_eq!((summary.dropped_evidence, summary.moved), (1, 1));
    }

    #[test]
    fn t1_line_beyond_count_or_line_end_is_out_of_range() {
        let root = TempRoot::new();
        root.write("f.rs", b"a\nb\nc");
        let (claims, evidence, _) = ground(
            vec![
                file_claim("past", "f.rs", 4, None),
                file_claim("range", "f.rs", 1, Some(4)),
                file_claim("last", "f.rs", 3, Some(3)),
            ],
            None,
            &root.0,
        );
        assert_eq!(claims.impact.len(), 1);
        assert_eq!(claims.impact[0].text, "last");
        assert_eq!(evidence.unverified.len(), 2);
        assert!(
            evidence
                .unverified
                .iter()
                .all(|u| u.code.as_deref() == Some("line_out_of_range"))
        );
    }

    #[test]
    fn t1_trailing_newline_does_not_add_a_line() {
        let root = TempRoot::new();
        root.write("f.rs", b"a\nb\n");
        let (claims, evidence, _) =
            ground(vec![file_claim("third", "f.rs", 3, None)], None, &root.0);
        assert!(claims.impact.is_empty());
        assert_eq!(
            evidence.unverified[0].code.as_deref(),
            Some("line_out_of_range")
        );
    }

    #[cfg(unix)]
    #[test]
    fn t1_symlink_escaping_root_is_file_not_found() {
        let root = TempRoot::new();
        let outside = TempRoot::new();
        outside.write("secret.txt", b"x\n");
        std::os::unix::fs::symlink(outside.0.join("secret.txt"), root.0.join("link.txt"))
            .expect("symlink");
        let (claims, evidence, _) = ground(
            vec![file_claim("escape", "link.txt", 1, None)],
            None,
            &root.0,
        );
        assert!(claims.impact.is_empty());
        assert_eq!(
            evidence.unverified[0].code.as_deref(),
            Some("file_not_found")
        );
    }

    #[test]
    fn t1_oversize_file_is_file_not_found() {
        let root = TempRoot::new();
        root.write(
            "big.txt",
            &vec![b'\n'; (MAX_EVIDENCE_CHECK_FILE_BYTES + 1) as usize],
        );
        root.write(
            "edge.txt",
            &vec![b'\n'; MAX_EVIDENCE_CHECK_FILE_BYTES as usize],
        );
        let (claims, evidence, _) = ground(
            vec![
                file_claim("big", "big.txt", 1, None),
                file_claim("edge", "edge.txt", 1, None),
            ],
            None,
            &root.0,
        );
        assert_eq!(claims.impact.len(), 1);
        assert_eq!(claims.impact[0].text, "edge");
        assert_eq!(
            evidence.unverified[0].code.as_deref(),
            Some("file_not_found")
        );
    }

    #[test]
    fn t1_directory_is_not_a_regular_file() {
        let root = TempRoot::new();
        fs::create_dir_all(root.0.join("src")).expect("mkdir");
        let (claims, evidence, _) = ground(vec![file_claim("dir", "src", 1, None)], None, &root.0);
        assert!(claims.impact.is_empty());
        assert_eq!(
            evidence.unverified[0].code.as_deref(),
            Some("file_not_found")
        );
    }

    #[test]
    fn t1_files_past_cap_are_skipped_and_kept() {
        let root = TempRoot::new();
        let mut claims = Vec::new();
        for n in 0..(MAX_GROUNDING_FILES_PER_TURN as usize + 1) {
            root.write(&format!("f{n}.rs"), b"a\n");
            claims.push(file_claim(&format!("c{n}"), &format!("f{n}.rs"), 1, None));
        }
        let mut grounder = FileLineGrounder::new(Some(&root.0));
        let mut options = vec![(
            Some("a".to_string()),
            OptionClaims {
                impact: claims.clone(),
                ..OptionClaims::default()
            },
        )];
        let summary = grounder.ground_card(
            &mut options,
            &mut OptionClaims::default(),
            &mut CardEvidence::default(),
        );
        assert_eq!(summary.grounding_skipped, 1);
        assert_eq!(options[0].1.impact.len(), claims.len());

        let missing: Vec<EvidenceClaim> = (0..=MAX_GROUNDING_FILES_PER_TURN as usize)
            .map(|n| file_claim(&format!("m{n}"), &format!("missing{n}.rs"), 1, None))
            .collect();
        let (kept, evidence, summary) = ground(missing, None, &root.0);
        assert_eq!(summary.grounding_skipped, 1);
        assert_eq!(kept.impact.len(), 1);
        assert_eq!(summary.moved, MAX_GROUNDING_FILES_PER_TURN as usize);
        assert_eq!(evidence.unverified.len(), MAX_UNVERIFIED_ITEMS);
        assert_eq!(
            evidence.unverified_overflow as usize,
            MAX_GROUNDING_FILES_PER_TURN as usize - MAX_UNVERIFIED_ITEMS
        );
    }

    #[test]
    fn room_card_carries_grounding_skipped_past_the_file_cap() {
        let root = TempRoot::new();
        let total = MAX_GROUNDING_FILES_PER_TURN as usize + 1;
        for n in 0..total {
            root.write(&format!("f{n}.rs"), b"a\n");
        }
        let room_input = json!({
            "reason": "r",
            "options": [{ "optionId": "a", "actionKind": "dismiss", "label": "A" }]
        });
        let mut spec = validate_action_proposal(&room_input).expect("room proposal");
        spec.options[0].impact = (0..total)
            .map(|n| file_claim(&format!("c{n}"), &format!("f{n}.rs"), 1, None))
            .collect();
        let summary = FileLineGrounder::new(Some(&root.0)).ground_action_proposal(&mut spec);
        assert_eq!(summary.grounding_skipped, 1);
        let evidence = spec.evidence.expect("skipped count alone keeps evidence");
        assert_eq!(evidence.grounding_skipped, 1);
        assert_eq!(
            serde_json::to_value(&*evidence).expect("json")["groundingSkipped"],
            1
        );
        let mut clean = validate_action_proposal(&room_input).expect("room proposal");
        FileLineGrounder::new(Some(&root.0)).ground_action_proposal(&mut clean);
        assert!(clean.evidence.is_none());
    }

    #[test]
    fn t1_unchecked_paths_do_not_use_the_file_cap() {
        let root = TempRoot::new();
        root.write("f.rs", b"a\n");
        let mut claims: Vec<EvidenceClaim> = (0..=MAX_GROUNDING_FILES_PER_TURN as usize)
            .map(|n| file_claim(&format!("bad{n}"), &format!(".env.n{n}"), 1, None))
            .collect();
        claims.insert(0, file_claim("real", "f.rs", 5, None));
        let (kept, evidence, summary) = ground(claims, None, &root.0);
        assert_eq!(summary.grounding_skipped, 0);
        assert!(kept.impact.is_empty());
        assert!(
            evidence
                .unverified
                .iter()
                .any(|u| u.text == "real" && u.code.as_deref() == Some("line_out_of_range"))
        );
    }

    #[test]
    fn t1_equivalent_relative_paths_share_one_cache_slot() {
        let root = TempRoot::new();
        root.write("src/a.rs", b"a\nb\n");
        let mut grounder = FileLineGrounder::new(Some(&root.0));
        let mut summary = GroundingSummary::default();
        for path in ["src/a.rs", "./src/a.rs", "src/./a.rs", "src//a.rs"] {
            let mut item = EvidenceItem {
                kind: "file_line".to_string(),
                path: Some(path.to_string()),
                line: Some(2),
                ..EvidenceItem::default()
            };
            assert_eq!(grounder.check(&mut item, &mut summary), None, "{path}");
        }
        assert_eq!(grounder.lines.len(), 1);
    }

    #[test]
    fn injected_grounding_skipped_is_removed_when_nothing_was_skipped() {
        let root = TempRoot::new();
        root.write("f.rs", b"a\n");
        let evidence_option = json!({
            "id": "a",
            "title": "A",
            "impact": [{ "text": "c", "evidence": [{ "kind": "file_line", "path": "f.rs", "line": 1 }] }]
        });
        for mut block in [
            json!({ "kind": "choice_list", "groundingSkipped": 99, "content": { "groundingSkipped": 99, "options": [{ "id": "a", "title": "A" }] } }),
            json!({ "kind": "choice_list", "groundingSkipped": 99, "content": { "groundingSkipped": 99, "options": [evidence_option.clone()] } }),
            json!({ "kind": "choice_list", "groundingSkipped": 99, "payload": { "groundingSkipped": 99, "options": [evidence_option] } }),
        ] {
            let before = block.to_string();
            let summary = FileLineGrounder::new(Some(&root.0)).ground_genui_block(&mut block);
            assert_eq!(summary.grounding_skipped, 0);
            assert!(!block.to_string().contains("groundingSkipped"), "{before}");
        }
    }

    #[test]
    fn t1_claim_with_surviving_evidence_stays() {
        let root = TempRoot::new();
        let mut claim = file_claim("mixed", "none.rs", 1, None);
        claim.evidence.push(EvidenceItem {
            kind: "link".to_string(),
            url: Some("https://example.com".to_string()),
            ..EvidenceItem::default()
        });
        let (claims, evidence, summary) = ground(vec![claim], None, &root.0);
        assert_eq!(claims.impact[0].evidence.len(), 1);
        assert!(evidence.unverified.is_empty());
        assert_eq!((summary.dropped_evidence, summary.moved), (1, 0));
    }

    #[test]
    fn t1_recommendation_losing_all_evidence_is_removed_as_invalid() {
        let root = TempRoot::new();
        root.write("f.rs", b"a\n");
        let item = |path: &str| EvidenceItem {
            kind: "file_line".to_string(),
            path: Some(path.to_string()),
            line: Some(1),
            ..EvidenceItem::default()
        };
        let (_, evidence, summary) = ground(Vec::new(), Some(vec![item("gone.rs")]), &root.0);
        assert!(evidence.recommendation.is_none());
        assert!(summary.recommendation_removed);
        assert_eq!(evidence.unverified.len(), 1);
        assert_eq!(
            evidence.unverified[0].code.as_deref(),
            Some("invalid_evidence")
        );
        assert_eq!(
            evidence.unverified[0].field.as_deref(),
            Some("recommendation")
        );

        let (_, evidence, summary) = ground(
            Vec::new(),
            Some(vec![item("gone.rs"), item("f.rs")]),
            &root.0,
        );
        assert_eq!(evidence.recommendation.expect("kept").evidence.len(), 1);
        assert!(!summary.recommendation_removed);
    }

    fn shared_card_input() -> Value {
        json!({
            "options": [{
                "id": "a",
                "title": "A",
                "impact": [{ "text": "ok", "evidence": [{ "kind": "file_line", "path": "src/lib.rs", "line": 2 }] }],
                "pros": [{ "text": "gone", "evidence": [{ "kind": "file_line", "path": "src/none.rs", "line": 1 }] }],
                "cons": [{ "text": "far", "evidence": [{ "kind": "file_line", "path": "src/lib.rs", "line": 9 }] }]
            }],
            "recommendation": { "optionId": "a", "reason": "작다", "evidence": [{ "kind": "file_line", "path": "src/none.rs", "line": 1 }] }
        })
    }

    #[test]
    fn t3_room_bot_and_session_paths_agree_on_unverified() {
        let root = TempRoot::new();
        root.write("src/lib.rs", b"a\nb\nc\n");
        let input = shared_card_input();

        let mut room_input = input.clone();
        let option = room_input["options"][0].as_object_mut().expect("option");
        option.remove("id");
        option.remove("title");
        option.insert("optionId".to_string(), json!("a"));
        option.insert("actionKind".to_string(), json!("dismiss"));
        option.insert("label".to_string(), json!("A"));
        room_input["reason"] = json!("r");
        let mut spec = validate_action_proposal(&room_input).expect("room proposal");
        FileLineGrounder::new(Some(&root.0)).ground_action_proposal(&mut spec);
        let room_unverified = spec.evidence.expect("room evidence").unverified;

        let mut bot_block =
            json!({ "kind": "choice_list", "title": "t", "content": input.clone() });
        normalize_genui_block_agent_input(&mut bot_block, &redact_clean_text);
        FileLineGrounder::new(Some(&root.0)).ground_genui_block(&mut bot_block);
        let bot_unverified: Vec<UnverifiedItem> =
            serde_json::from_value(bot_block["content"]["unverified"].clone())
                .expect("bot unverified");

        let text = format!(
            "x\n```a2ui\n{}\n```",
            json!({ "kind": "choice_list", "title": "t", "content": input })
        );
        let mut grounder = FileLineGrounder::new(Some(&root.0));
        let blocks = build_session_genui_blocks(&text, &mut grounder).entries;
        let session_unverified: Vec<UnverifiedItem> =
            serde_json::from_value(blocks[0]["block"]["content"]["unverified"].clone())
                .expect("session unverified");

        assert_eq!(room_unverified.len(), 3);
        assert_eq!(room_unverified, bot_unverified);
        assert_eq!(room_unverified, session_unverified);
        assert!(bot_block["content"].get("recommendation").is_none());
        assert!(
            blocks[0]["block"]["content"]
                .get("recommendation")
                .is_none()
        );
    }
    #[test]
    fn scalar_gates_match_production_limits() {
        use crate::decision_grounding_scalars::*;
        assert_eq!(classify_line_range(3, 0, false, 3), GROUNDING_OK);
        assert_eq!(
            classify_line_range(4, 0, false, 3),
            GROUNDING_LINE_OUT_OF_RANGE
        );
        assert_eq!(
            classify_line_range(1, 4, true, 3),
            GROUNDING_LINE_OUT_OF_RANGE
        );
        assert_eq!(classify_line_range(1, 9, false, 3), GROUNDING_OK);
        assert!(fence_closes(true, 3, true, 5));
        assert!(!fence_closes(true, 4, true, 3));
        assert!(!fence_closes(true, 3, false, 3));
        assert_eq!(admit_grounding_file(31, false), FILE_ADMIT_CHECK);
        assert_eq!(admit_grounding_file(32, false), FILE_ADMIT_SKIP);
        assert_eq!(admit_grounding_file(32, true), FILE_ADMIT_CACHED);
        assert!(admit_genui_block(7, 0, MAX_GENUI_BLOCKS_BYTES));
        assert!(!admit_genui_block(8, 0, 1));
        assert!(!admit_genui_block(0, 1, MAX_GENUI_BLOCKS_BYTES));
        assert!(!admit_genui_block(0, 0, MAX_GENUI_BLOCKS_BYTES + 1));
        assert!(!admit_genui_block(0, u64::MAX, 1));
    }
}
