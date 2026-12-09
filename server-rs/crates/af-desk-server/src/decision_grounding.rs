use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::agy_routing::ActionProposalSpec;
use crate::decision_evidence::{
    CardEvidence, EvidenceClaim, EvidenceItem, GENUI_CONTAINER_PATHS, MAX_UNVERIFIED_ITEMS,
    OptionClaims, Recommendation, UnverifiedItem, container_has_any_evidence_field,
    genui_block_allows_options, resolve_genui_options_key,
};

pub const MAX_GROUNDING_FILE_BYTES: u64 = 4 * 1024 * 1024;
pub const MAX_GROUNDING_FILES_PER_TURN: usize = 32;
pub const CODE_FILE_NOT_FOUND: &str = "file_not_found";
pub const CODE_LINE_OUT_OF_RANGE: &str = "line_out_of_range";
const CODE_INVALID_EVIDENCE: &str = "invalid_evidence";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GroundingSummary {
    pub dropped_evidence: usize,
    pub moved: usize,
    pub recommendation_removed: bool,
    pub grounding_skipped: usize,
}

impl GroundingSummary {
    fn merge(&mut self, other: &GroundingSummary) {
        self.dropped_evidence += other.dropped_evidence;
        self.moved += other.moved;
        self.recommendation_removed |= other.recommendation_removed;
        self.grounding_skipped += other.grounding_skipped;
    }
}

type LineCount = Result<usize, &'static str>;

pub struct FileLineGrounder {
    root: Option<PathBuf>,
    lines: HashMap<String, LineCount>,
}

fn count_lines(canonical_root: &Path, rel: &str) -> LineCount {
    let canonical = fs::canonicalize(canonical_root.join(rel)).map_err(|_| CODE_FILE_NOT_FOUND)?;
    if !canonical.starts_with(canonical_root) {
        return Err(CODE_FILE_NOT_FOUND);
    }
    let meta = fs::metadata(&canonical).map_err(|_| CODE_FILE_NOT_FOUND)?;
    if !meta.is_file() || meta.len() > MAX_GROUNDING_FILE_BYTES {
        return Err(CODE_FILE_NOT_FOUND);
    }
    let mut buf = Vec::new();
    File::open(&canonical)
        .and_then(|f| f.take(MAX_GROUNDING_FILE_BYTES + 1).read_to_end(&mut buf))
        .map_err(|_| CODE_FILE_NOT_FOUND)?;
    if buf.len() as u64 > MAX_GROUNDING_FILE_BYTES {
        return Err(CODE_FILE_NOT_FOUND);
    }
    let newlines = buf.iter().filter(|b| **b == b'\n').count();
    let unterminated = buf.last().is_some_and(|b| *b != b'\n');
    Ok(newlines + usize::from(unterminated))
}

impl FileLineGrounder {
    pub fn new(root: &Path) -> Self {
        Self {
            root: fs::canonicalize(root).ok(),
            lines: HashMap::new(),
        }
    }

    fn check(
        &mut self,
        item: &EvidenceItem,
        summary: &mut GroundingSummary,
    ) -> Option<&'static str> {
        if item.kind != "file_line" {
            return None;
        }
        let path = item.path.as_deref()?;
        if !self.lines.contains_key(path) {
            if self.lines.len() >= MAX_GROUNDING_FILES_PER_TURN {
                summary.grounding_skipped += 1;
                return None;
            }
            let counted = match &self.root {
                Some(root) => count_lines(root, path),
                None => Err(CODE_FILE_NOT_FOUND),
            };
            self.lines.insert(path.to_string(), counted);
        }
        match self.lines.get(path)? {
            Err(code) => Some(code),
            Ok(count) => {
                let beyond = |n: Option<u32>| n.is_some_and(|n| n as usize > *count);
                (beyond(item.line) || beyond(item.line_end)).then_some(CODE_LINE_OUT_OF_RANGE)
            }
        }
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
            claim.evidence.retain(|ev| match self.check(ev, summary) {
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
                    summary.moved += 1;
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
                .retain(|ev| self.check(ev, &mut summary).is_none());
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
                summary.moved += 1;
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
        for (opt, (_, claims)) in spec.options.iter_mut().zip(options) {
            opt.impact = claims.impact;
            opt.pros = claims.pros;
            opt.cons = claims.cons;
        }
        spec.evidence = (!evidence.is_empty()).then(|| Box::new(evidence));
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
            triangulation: None,
        };
        let summary = self.ground_card(&mut options, &mut block_claims, &mut evidence);
        if summary.dropped_evidence == 0 {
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

pub async fn ground_genui_block_blocking(root: PathBuf, block: &mut Value) {
    let mut owned = block.clone();
    let done = tokio::task::spawn_blocking(move || {
        FileLineGrounder::new(&root).ground_genui_block(&mut owned);
        owned
    })
    .await;
    if let Ok(grounded) = done {
        *block = grounded;
    }
}

pub fn ground_file_line_evidence(
    options: &mut [(Option<String>, OptionClaims)],
    block_claims: &mut OptionClaims,
    evidence: &mut CardEvidence,
    root: &Path,
) -> GroundingSummary {
    FileLineGrounder::new(root).ground_card(options, block_claims, evidence)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agy_routing::{redact_clean_text, validate_action_proposal};
    use crate::decision_evidence::normalize_genui_block_agent_input;
    use crate::session_genui::build_session_genui_blocks;
    use serde_json::json;

    struct TempRoot(PathBuf);

    impl TempRoot {
        fn new() -> Self {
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

    fn ground(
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
            &vec![b'\n'; (MAX_GROUNDING_FILE_BYTES + 1) as usize],
        );
        root.write("edge.txt", &vec![b'\n'; MAX_GROUNDING_FILE_BYTES as usize]);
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
        for n in 0..(MAX_GROUNDING_FILES_PER_TURN + 1) {
            root.write(&format!("f{n}.rs"), b"a\n");
            claims.push(file_claim(&format!("c{n}"), &format!("f{n}.rs"), 1, None));
        }
        let mut grounder = FileLineGrounder::new(&root.0);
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

        let missing: Vec<EvidenceClaim> = (0..=MAX_GROUNDING_FILES_PER_TURN)
            .map(|n| file_claim(&format!("m{n}"), &format!("missing{n}.rs"), 1, None))
            .collect();
        let (kept, evidence, summary) = ground(missing, None, &root.0);
        assert_eq!(summary.grounding_skipped, 1);
        assert_eq!(kept.impact.len(), 1);
        assert_eq!(summary.moved, MAX_GROUNDING_FILES_PER_TURN);
        assert_eq!(evidence.unverified.len(), MAX_UNVERIFIED_ITEMS);
        assert_eq!(
            evidence.unverified_overflow as usize,
            MAX_GROUNDING_FILES_PER_TURN - MAX_UNVERIFIED_ITEMS
        );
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
        FileLineGrounder::new(&root.0).ground_action_proposal(&mut spec);
        let room_unverified = spec.evidence.expect("room evidence").unverified;

        let mut bot_block =
            json!({ "kind": "choice_list", "title": "t", "content": input.clone() });
        normalize_genui_block_agent_input(&mut bot_block, &redact_clean_text);
        FileLineGrounder::new(&root.0).ground_genui_block(&mut bot_block);
        let bot_unverified: Vec<UnverifiedItem> =
            serde_json::from_value(bot_block["content"]["unverified"].clone())
                .expect("bot unverified");

        let text = format!(
            "x\n```a2ui\n{}\n```",
            json!({ "kind": "choice_list", "title": "t", "content": input })
        );
        let mut grounder = FileLineGrounder::new(&root.0);
        let blocks = build_session_genui_blocks(&text, Some(&mut grounder));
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
}
