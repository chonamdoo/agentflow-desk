use std::collections::{HashMap, HashSet};

use af_desk_db::pm_swarm::HomeTargetBinding;
use af_desk_db::{DbError, DeskDb, ProjectRecord};
use chrono::NaiveDate;
use serde_json::{Value, json};

pub const HOME_TURN_CONTEXT_MAX_BYTES: usize = 256;
pub const AMBIGUOUS_PROJECT_TARGET_KIND: &str = "ambiguous_project_target";
pub const AMBIGUOUS_CANDIDATE_OPTION_PREFIX: &str = "cand_";
const AMBIGUOUS_CANDIDATES_MAX: usize = 20;

pub fn truncate_utf8(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn sanitize_name(raw: &str) -> String {
    raw.chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn format_home_turn_context(
    utc_date: NaiveDate,
    project_names: &[String],
    fleet_counter: Option<&str>,
) -> String {
    let cleaned: Vec<String> = project_names
        .iter()
        .map(|raw| sanitize_name(raw))
        .filter(|name| !name.is_empty())
        .collect();
    let head = format!(
        "[Turn Context]\nCurrent UTC date: {}.\nRegistered projects: {}",
        utc_date.format("%Y-%m-%d"),
        cleaned.len()
    );
    let tail = ". Use get_project_brief for details.";
    let counter = fleet_counter
        .map(sanitize_name)
        .filter(|line| !line.is_empty())
        .map(|line| {
            let room = HOME_TURN_CONTEXT_MAX_BYTES.saturating_sub(head.len() + tail.len() + 1);
            format!("\n{}", truncate_utf8(&line, room))
        })
        .unwrap_or_default();
    let budget = HOME_TURN_CONTEXT_MAX_BYTES - counter.len();
    let mut names = String::new();
    let mut listed = 0usize;
    for name in &cleaned {
        let sep = if listed == 0 { " (" } else { ", " };
        let more = cleaned.len() - listed - 1;
        let reserve = if more > 0 { ", …)".len() } else { ")".len() };
        if head.len() + names.len() + sep.len() + name.len() + reserve + tail.len() > budget {
            break;
        }
        names.push_str(sep);
        names.push_str(name);
        listed += 1;
    }
    if listed > 0 {
        names.push_str(if listed < cleaned.len() {
            ", …)"
        } else {
            ")"
        });
    }
    let full = format!("{head}{names}{tail}");
    format!("{}{counter}", truncate_utf8(&full, budget))
}

pub fn raw_message_sha256(text: &str) -> String {
    af_desk_db::write::sha256_lower_hex(text.as_bytes())
}

pub fn message_text(body: &Value) -> Option<&str> {
    body.get("input")
        .and_then(|v| v.get("text"))
        .or_else(|| body.get("text"))
        .or_else(|| body.get("content"))
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AmbiguityReason {
    NoMatch,
    MultipleMatches,
    ReleasedName,
}

impl AmbiguityReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NoMatch => "no_match",
            Self::MultipleMatches => "multiple_matches",
            Self::ReleasedName => "released_name",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetCandidate {
    pub project_id: String,
    pub name: String,
    pub target_epoch: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TargetResolution {
    Exact(TargetCandidate),
    Ambiguous {
        reason: AmbiguityReason,
        candidates: Vec<TargetCandidate>,
    },
}

fn candidate(project: &ProjectRecord) -> TargetCandidate {
    TargetCandidate {
        project_id: project.id.clone(),
        name: project.name.clone(),
        target_epoch: project.created_at.clone(),
    }
}

pub fn resolve_named_target(
    db: &DeskDb,
    name: &str,
    visible: impl Fn(&str) -> bool,
) -> Result<TargetResolution, DbError> {
    let mut matches = db.find_active_projects_by_name(name)?;
    matches.retain(|project| visible(&project.id));
    if let [only] = matches.as_slice() {
        return Ok(TargetResolution::Exact(candidate(only)));
    }
    if matches.len() > 1 {
        return Ok(TargetResolution::Ambiguous {
            reason: AmbiguityReason::MultipleMatches,
            candidates: matches.iter().map(candidate).collect(),
        });
    }
    let wanted = name.trim().to_lowercase();
    let released = db
        .list_projects(true)?
        .iter()
        .any(|p| p.archived_at.is_some() && p.matches_normalized_target(&wanted) && visible(&p.id));
    let candidates = db
        .list_projects(false)?
        .iter()
        .filter(|p| visible(&p.id))
        .take(AMBIGUOUS_CANDIDATES_MAX)
        .map(candidate)
        .collect();
    Ok(TargetResolution::Ambiguous {
        reason: if released {
            AmbiguityReason::ReleasedName
        } else {
            AmbiguityReason::NoMatch
        },
        candidates,
    })
}

fn ambiguity_surface_title(reason: AmbiguityReason) -> &'static str {
    match reason {
        AmbiguityReason::MultipleMatches => {
            "같은 이름의 프로젝트가 여러 개 있어요. 요청을 전달할 프로젝트를 선택해 주세요."
        }
        AmbiguityReason::ReleasedName => {
            "이미 정리된 프로젝트 이름이에요. 활성 프로젝트 중에서 선택해 주세요."
        }
        AmbiguityReason::NoMatch => {
            "일치하는 프로젝트를 찾지 못했어요. 요청을 전달할 프로젝트를 아래에서 선택해 주세요."
        }
    }
}

fn clean_surface_text(raw: &str) -> Option<String> {
    let stripped = af_redact::strip_untrusted_control_and_bidi_chars(raw, false);
    let trimmed = stripped.trim();
    if trimmed.is_empty() {
        return None;
    }
    if crate::agy_routing::redact_clean_text(trimmed) != trimmed {
        return None;
    }
    Some(trimmed.to_string())
}

fn ambiguous_target_choice_surface(
    reason: AmbiguityReason,
    candidates: &[TargetCandidate],
) -> Option<Value> {
    if candidates.is_empty() {
        return None;
    }
    let mut seen_targets = HashSet::with_capacity(candidates.len());
    let mut cleaned = Vec::with_capacity(candidates.len());
    let mut name_counts: HashMap<String, usize> = HashMap::new();
    let mut name_id_counts: HashMap<(String, String), usize> = HashMap::new();
    for candidate in candidates {
        if !seen_targets.insert((
            candidate.project_id.as_str(),
            candidate.target_epoch.as_str(),
        )) {
            return None;
        }
        let title = clean_surface_text(&candidate.name)?;
        let project_id = clean_surface_text(&candidate.project_id)?;
        let target_epoch = clean_surface_text(&candidate.target_epoch)?;
        let lowered = title.to_lowercase();
        *name_counts.entry(lowered.clone()).or_insert(0) += 1;
        *name_id_counts
            .entry((lowered, project_id.clone()))
            .or_insert(0) += 1;
        cleaned.push((title, project_id, target_epoch));
    }
    let mut seen_labels = HashSet::with_capacity(cleaned.len());
    let mut options = Vec::with_capacity(cleaned.len());
    for (index, (title, project_id, target_epoch)) in cleaned.into_iter().enumerate() {
        let lowered = title.to_lowercase();
        let subtitle = if name_counts.get(&lowered).copied().unwrap_or(0) > 1 {
            if name_id_counts
                .get(&(lowered.clone(), project_id.clone()))
                .copied()
                .unwrap_or(0)
                > 1
            {
                Some(format!("{project_id} · {target_epoch}"))
            } else {
                Some(project_id)
            }
        } else {
            None
        };
        if !seen_labels.insert((lowered, subtitle.clone().unwrap_or_default())) {
            return None;
        }
        let mut option = json!({
            "id": format!("{AMBIGUOUS_CANDIDATE_OPTION_PREFIX}{index}"),
            "title": title,
        });
        if let Some(sub) = subtitle
            && let Some(obj) = option.as_object_mut()
        {
            obj.insert("subtitle".to_string(), Value::String(sub));
        }
        options.push(option);
    }
    let block = json!({
        "kind": "choice_list",
        "title": ambiguity_surface_title(reason),
        "options": options,
    });
    crate::session_genui::choice_list_a2ui_surface(&block)
}

pub fn ambiguous_target_card(
    binding: &HomeTargetBinding,
    reason: AmbiguityReason,
    candidates: &[TargetCandidate],
) -> Value {
    let mut card = json!({
        "kind": AMBIGUOUS_PROJECT_TARGET_KIND,
        "bindingId": binding.binding_id,
        "homeMessageId": binding.home_message_id,
        "reason": reason.as_str(),
        "candidates": candidates
            .iter()
            .map(|c| json!({
                "projectId": c.project_id,
                "name": c.name,
                "targetEpoch": c.target_epoch,
            }))
            .collect::<Vec<_>>(),
        "wakes": 0,
    });
    if let Some(surface) = ambiguous_target_choice_surface(reason, candidates)
        && let Some(obj) = card.as_object_mut()
    {
        obj.insert("a2ui".to_string(), surface);
    }
    card
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 8).expect("date")
    }

    #[test]
    fn home_targets_resolve_legacy_slug_and_alias_until_archived() {
        let db =
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("db");
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at)
                 VALUES ('old', 'local', 'Original', ?1, '/old', '2026-01-01', '2026-01-01')",
                ["\tLeGaCy 이름 "],
            )?;
            Ok(())
        })
        .expect("seed legacy project");
        let old = db.get_project("old").expect("old");
        let wire = json!(old);
        let alias = wire["slug"].as_str().expect("alias");
        let targets = ["  legacy 이름 ", alias];
        for target in targets {
            assert_eq!(
                resolve_named_target(&db, target, |_| true).expect("active"),
                TargetResolution::Exact(candidate(&old))
            );
        }
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE projects SET archived_at = '2026-01-02' WHERE id = 'old'",
                [],
            )?;
            Ok(())
        })
        .expect("archive project");
        for target in targets {
            assert_eq!(
                resolve_named_target(&db, target, |_| true).expect("archived"),
                TargetResolution::Ambiguous {
                    reason: AmbiguityReason::ReleasedName,
                    candidates: Vec::new(),
                }
            );
        }
    }

    #[test]
    fn home_turn_context_stays_within_budget_for_many_long_multibyte_names() {
        let names: Vec<String> = (0..50)
            .map(|i| format!("프로젝트-{i}-{}", "가나다라마바사".repeat(8)))
            .collect();
        let ctx = format_home_turn_context(date(), &names, None);
        assert!(ctx.len() <= HOME_TURN_CONTEXT_MAX_BYTES, "{}", ctx.len());
        assert!(ctx.starts_with("[Turn Context]\nCurrent UTC date: 2026-12-08."));
        assert!(ctx.contains("Registered projects: 50"));
        assert!(std::str::from_utf8(ctx.as_bytes()).is_ok());
    }

    #[test]
    fn home_turn_context_lists_all_names_when_they_fit() {
        let names = vec!["Alpha".to_string(), "Beta\nInjected".to_string()];
        let ctx = format_home_turn_context(date(), &names, None);
        assert!(ctx.contains("Registered projects: 2 (Alpha, Beta Injected)."));
        assert!(!ctx.contains("Beta\nInjected"));
        let empty = format_home_turn_context(date(), &[], None);
        assert!(empty.contains("Registered projects: 0."));
        assert!(empty.len() <= HOME_TURN_CONTEXT_MAX_BYTES);
    }

    #[test]
    fn home_turn_context_ignores_blank_names() {
        let names = vec!["Alpha".to_string(), "   ".to_string(), String::new()];
        let ctx = format_home_turn_context(date(), &names, None);
        assert!(ctx.contains("Registered projects: 1 (Alpha)."));
        assert!(!ctx.contains('…'));
        let blanks = vec![" ".to_string(), "\n".to_string()];
        assert!(
            format_home_turn_context(date(), &blanks, None).contains("Registered projects: 0.")
        );
    }

    #[test]
    fn home_turn_context_marks_omitted_names() {
        let names: Vec<String> = (0..40).map(|i| format!("project-number-{i:02}")).collect();
        let ctx = format_home_turn_context(date(), &names, None);
        assert!(ctx.contains(", …)"));
        assert!(ctx.len() <= HOME_TURN_CONTEXT_MAX_BYTES);
    }

    const COUNTER: &str =
        "fleet=50 active=50 conflict_blocked=100 needs_you=100 ready_to_merge=100 stale=50";

    #[test]
    fn home_turn_context_appends_counter_line_within_budget() {
        let names: Vec<String> = (0..50).map(|i| format!("project-number-{i:02}")).collect();
        let ctx = format_home_turn_context(date(), &names, Some(COUNTER));
        assert!(ctx.len() <= HOME_TURN_CONTEXT_MAX_BYTES, "{}", ctx.len());
        assert!(ctx.ends_with(&format!("\n{COUNTER}")), "{ctx}");
        assert!(ctx.contains("Registered projects: 50"));
        assert!(ctx.contains(", …)"));
        let few = vec!["Alpha".to_string()];
        let small = format_home_turn_context(date(), &few, Some(COUNTER));
        assert!(small.contains("(Alpha)."));
        assert!(small.ends_with(COUNTER));
    }

    #[test]
    fn home_turn_context_truncates_oversized_counter_on_char_boundary() {
        let huge = "가".repeat(400);
        let ctx = format_home_turn_context(date(), &["Alpha".to_string()], Some(&huge));
        assert!(ctx.len() <= HOME_TURN_CONTEXT_MAX_BYTES, "{}", ctx.len());
        assert!(ctx.contains("Registered projects: 1"));
        assert!(std::str::from_utf8(ctx.as_bytes()).is_ok());
        let blank = format_home_turn_context(date(), &["Alpha".to_string()], Some("  \n "));
        assert_eq!(
            blank,
            format_home_turn_context(date(), &["Alpha".to_string()], None)
        );
    }

    #[test]
    fn truncate_utf8_never_splits_a_char() {
        let text = "가나다";
        assert_eq!(truncate_utf8(text, 4), "가");
        assert_eq!(truncate_utf8(text, 0), "");
        assert_eq!(truncate_utf8(text, 9), text);
    }

    #[test]
    fn message_text_reads_known_keys_and_rejects_blank() {
        assert_eq!(message_text(&json!({ "content": "hi" })), Some("hi"));
        assert_eq!(
            message_text(&json!({ "input": { "text": "yo" } })),
            Some("yo")
        );
        assert_eq!(message_text(&json!({ "content": "  " })), None);
        assert_eq!(raw_message_sha256("abc").len(), 64);
    }

    fn sample_binding() -> HomeTargetBinding {
        HomeTargetBinding {
            binding_id: "hb-test-1".to_string(),
            home_message_id: "hm-test-1".to_string(),
            target_project_id: None,
            target_epoch: None,
            request_id: "req-test-1".to_string(),
            raw_sha256: raw_message_sha256("check status"),
            status: af_desk_db::pm_swarm::BindingStatus::PendingConfirmation,
            candidates: Vec::new(),
            turn_count: 0,
            wake_estop_epoch: None,
            consumed_at: None,
            created_at: "2026-12-21T00:00:00Z".to_string(),
            updated_at: "2026-12-21T00:00:00Z".to_string(),
        }
    }

    #[test]
    fn ambiguous_target_card_attaches_server_choice_surface_with_synthetic_keys() {
        let binding = sample_binding();
        let candidates = vec![
            TargetCandidate {
                project_id: "p-storefront".to_string(),
                name: "Storefront".to_string(),
                target_epoch: "2026-12-01T00:00:00Z".to_string(),
            },
            TargetCandidate {
                project_id: "p-billing".to_string(),
                name: "Billing".to_string(),
                target_epoch: "2026-12-02T00:00:00Z".to_string(),
            },
        ];
        let card = ambiguous_target_card(&binding, AmbiguityReason::NoMatch, &candidates);
        assert_eq!(card["kind"], AMBIGUOUS_PROJECT_TARGET_KIND);
        assert_eq!(card["bindingId"], "hb-test-1");
        assert_eq!(card["homeMessageId"], "hm-test-1");
        assert_eq!(card["reason"], "no_match");
        assert_eq!(card["wakes"], 0);
        assert_eq!(card["candidates"].as_array().map(Vec::len), Some(2));
        let surface = &card["a2ui"];
        assert_eq!(surface["catalogId"], crate::session_genui::A2UI_CATALOG_ID);
        assert_eq!(surface["root"], "root");
        assert_eq!(surface["dataModel"]["selectedChoice"], "");
        let components = surface["components"].as_array().expect("components");
        let node = |id: &str| components.iter().find(|c| c["id"] == id).expect("node");
        assert_eq!(node("list")["children"], json!(["cand_0", "cand_1"]));
        assert_eq!(node("pick_cand_0")["optionId"], "cand_0");
        assert_eq!(node("pick_cand_1")["optionId"], "cand_1");
        assert_eq!(node("t_cand_0")["text"], "Storefront");
        assert_eq!(node("t_cand_1")["text"], "Billing");
        assert!(components.iter().all(|c| c["id"] != "s_cand_0"));
        assert_eq!(node("confirm")["action"]["event"]["name"], "choice.submit");
        assert_eq!(
            components
                .iter()
                .filter(|c| c.get("action").is_some())
                .count(),
            1
        );
    }

    #[test]
    fn ambiguous_target_card_distinguishes_duplicate_candidate_names() {
        let binding = sample_binding();
        let candidates = vec![
            TargetCandidate {
                project_id: "p-dup-1".to_string(),
                name: "SharedApp".to_string(),
                target_epoch: "2026-12-01T00:00:00Z".to_string(),
            },
            TargetCandidate {
                project_id: "p-dup-2".to_string(),
                name: "sharedapp".to_string(),
                target_epoch: "2026-12-02T00:00:00Z".to_string(),
            },
        ];
        let card = ambiguous_target_card(&binding, AmbiguityReason::MultipleMatches, &candidates);
        let components = card["a2ui"]["components"].as_array().expect("components");
        let node = |id: &str| components.iter().find(|c| c["id"] == id).expect("node");
        assert_eq!(node("pick_cand_0")["optionId"], "cand_0");
        assert_eq!(node("pick_cand_1")["optionId"], "cand_1");
        assert_eq!(node("t_cand_0")["text"], "SharedApp");
        assert_eq!(node("t_cand_1")["text"], "sharedapp");
        assert_eq!(node("s_cand_0")["text"], "p-dup-1");
        assert_eq!(node("s_cand_1")["text"], "p-dup-2");
    }

    #[test]
    fn ambiguous_target_card_omits_surface_when_empty_unsafe_or_duplicate_target() {
        let binding = sample_binding();
        let empty = ambiguous_target_card(&binding, AmbiguityReason::ReleasedName, &[]);
        assert_eq!(empty["kind"], AMBIGUOUS_PROJECT_TARGET_KIND);
        assert!(empty.get("a2ui").is_none());

        let unsafe_name = vec![TargetCandidate {
            project_id: "p-xss".to_string(),
            name: "<script>alert(1)</script>".to_string(),
            target_epoch: "2026-12-01T00:00:00Z".to_string(),
        }];
        let unsafe_card = ambiguous_target_card(&binding, AmbiguityReason::NoMatch, &unsafe_name);
        assert_eq!(unsafe_card["candidates"][0]["projectId"], "p-xss");
        assert!(unsafe_card.get("a2ui").is_none());

        let duplicate_target = vec![
            TargetCandidate {
                project_id: "p-same".to_string(),
                name: "Same".to_string(),
                target_epoch: "2026-12-01T00:00:00Z".to_string(),
            },
            TargetCandidate {
                project_id: "p-same".to_string(),
                name: "Same".to_string(),
                target_epoch: "2026-12-01T00:00:00Z".to_string(),
            },
        ];
        let dup_card = ambiguous_target_card(
            &binding,
            AmbiguityReason::MultipleMatches,
            &duplicate_target,
        );
        assert!(dup_card.get("a2ui").is_none());
    }
}
