use af_desk_db::pm_swarm::HomeTargetBinding;
use af_desk_db::{DbError, DeskDb, ProjectRecord};
use chrono::NaiveDate;
use serde_json::{Value, json};

pub const HOME_TURN_CONTEXT_MAX_BYTES: usize = 256;
pub const TRIAGE_PAGE_MAX_BYTES: usize = 4096;
pub const TRIAGE_PAGE_MAX_ROWS: usize = 20;
pub const AMBIGUOUS_PROJECT_TARGET_KIND: &str = "ambiguous_project_target";
const AMBIGUOUS_CANDIDATES_MAX: usize = 20;
const TRIAGE_CURSOR_PREFIX: &str = "v1:";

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

pub fn format_home_turn_context(utc_date: NaiveDate, project_names: &[String]) -> String {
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
    let tail = ". Use get_project_brief with a project name for details.";
    let mut names = String::new();
    let mut listed = 0usize;
    for name in &cleaned {
        let sep = if listed == 0 { " (" } else { ", " };
        let more = cleaned.len() - listed - 1;
        let reserve = if more > 0 { ", …)".len() } else { ")".len() };
        if head.len() + names.len() + sep.len() + name.len() + reserve + tail.len()
            > HOME_TURN_CONTEXT_MAX_BYTES
        {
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
    truncate_utf8(&full, HOME_TURN_CONTEXT_MAX_BYTES).to_string()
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

pub fn resolve_named_target(db: &DeskDb, name: &str) -> Result<TargetResolution, DbError> {
    let matches = db.find_active_projects_by_name(name)?;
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
    let released = db.list_projects(true)?.iter().any(|p| {
        p.archived_at.is_some()
            && (p.name.trim().to_lowercase() == wanted || p.slug.to_lowercase() == wanted)
    });
    let candidates = db
        .list_projects(false)?
        .iter()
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

pub fn ambiguous_target_card(
    binding: &HomeTargetBinding,
    reason: AmbiguityReason,
    candidates: &[TargetCandidate],
) -> Value {
    json!({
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
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum TriagePriority {
    Blocked = 0,
    NeedsYou = 1,
    ReadyToMerge = 2,
    Stale = 3,
    Other = 4,
}

impl TriagePriority {
    pub fn of(status: &str) -> Self {
        match status {
            "conflict" | "blocked" => Self::Blocked,
            "needs_you" => Self::NeedsYou,
            "ready_to_merge" => Self::ReadyToMerge,
            "stale" | "lock_stuck" => Self::Stale,
            _ => Self::Other,
        }
    }

    fn rank(self) -> u8 {
        self as u8
    }

    fn from_rank(rank: u8) -> Option<Self> {
        [
            Self::Blocked,
            Self::NeedsYou,
            Self::ReadyToMerge,
            Self::Stale,
            Self::Other,
        ]
        .into_iter()
        .find(|p| p.rank() == rank)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TriageRow {
    pub key: String,
    pub status: String,
    pub row: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TriagePage {
    pub rows: Vec<Value>,
    pub next_cursor: Option<String>,
    pub bytes: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidTriageCursor;

fn encode_cursor(priority: TriagePriority, key: &str) -> String {
    format!("{TRIAGE_CURSOR_PREFIX}{}:{key}", priority.rank())
}

fn decode_cursor(cursor: &str) -> Result<(TriagePriority, &str), InvalidTriageCursor> {
    let rest = cursor
        .strip_prefix(TRIAGE_CURSOR_PREFIX)
        .ok_or(InvalidTriageCursor)?;
    let (rank, key) = rest.split_once(':').ok_or(InvalidTriageCursor)?;
    let rank: u8 = rank.parse().map_err(|_| InvalidTriageCursor)?;
    let priority = TriagePriority::from_rank(rank).ok_or(InvalidTriageCursor)?;
    Ok((priority, key))
}

fn oversized_stub(row: &TriageRow) -> Value {
    json!({
        "key": truncate_utf8(&row.key, 128),
        "status": truncate_utf8(&row.status, 32),
        "oversized": true,
    })
}

pub fn paginate_triage(
    mut rows: Vec<TriageRow>,
    cursor: Option<&str>,
) -> Result<TriagePage, InvalidTriageCursor> {
    rows.sort_by(|a, b| {
        (TriagePriority::of(&a.status), a.key.as_str())
            .cmp(&(TriagePriority::of(&b.status), b.key.as_str()))
    });
    let start = match cursor {
        None => 0,
        Some(raw) => {
            let (priority, key) = decode_cursor(raw)?;
            rows.partition_point(|r| {
                (TriagePriority::of(&r.status), r.key.as_str()) <= (priority, key)
            })
        }
    };
    let mut out = Vec::new();
    let mut bytes = 2usize;
    let mut last: Option<(TriagePriority, &str)> = None;
    let mut consumed = start;
    for row in &rows[start..] {
        if out.len() == TRIAGE_PAGE_MAX_ROWS {
            break;
        }
        let mut value = row.row.clone();
        let mut len = serde_json::to_string(&value).map_or(usize::MAX, |s| s.len());
        if len + 2 > TRIAGE_PAGE_MAX_BYTES {
            value = oversized_stub(row);
            len = serde_json::to_string(&value).map_or(0, |s| s.len());
        }
        let sep = usize::from(!out.is_empty());
        if bytes + sep + len > TRIAGE_PAGE_MAX_BYTES {
            break;
        }
        bytes += sep + len;
        out.push(value);
        last = Some((TriagePriority::of(&row.status), row.key.as_str()));
        consumed += 1;
    }
    let next_cursor = (consumed < rows.len())
        .then(|| last.map(|(p, k)| encode_cursor(p, k)))
        .flatten();
    Ok(TriagePage {
        rows: out,
        next_cursor,
        bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 8).expect("date")
    }

    #[test]
    fn home_turn_context_stays_within_budget_for_many_long_multibyte_names() {
        let names: Vec<String> = (0..50)
            .map(|i| format!("프로젝트-{i}-{}", "가나다라마바사".repeat(8)))
            .collect();
        let ctx = format_home_turn_context(date(), &names);
        assert!(ctx.len() <= HOME_TURN_CONTEXT_MAX_BYTES, "{}", ctx.len());
        assert!(ctx.starts_with("[Turn Context]\nCurrent UTC date: 2026-12-08."));
        assert!(ctx.contains("Registered projects: 50"));
        assert!(std::str::from_utf8(ctx.as_bytes()).is_ok());
    }

    #[test]
    fn home_turn_context_lists_all_names_when_they_fit() {
        let names = vec!["Alpha".to_string(), "Beta\nInjected".to_string()];
        let ctx = format_home_turn_context(date(), &names);
        assert!(ctx.contains("Registered projects: 2 (Alpha, Beta Injected)."));
        assert!(!ctx.contains("Beta\nInjected"));
        let empty = format_home_turn_context(date(), &[]);
        assert!(empty.contains("Registered projects: 0."));
        assert!(empty.len() <= HOME_TURN_CONTEXT_MAX_BYTES);
    }

    #[test]
    fn home_turn_context_ignores_blank_names() {
        let names = vec!["Alpha".to_string(), "   ".to_string(), String::new()];
        let ctx = format_home_turn_context(date(), &names);
        assert!(ctx.contains("Registered projects: 1 (Alpha)."));
        assert!(!ctx.contains('…'));
        let blanks = vec![" ".to_string(), "\n".to_string()];
        assert!(format_home_turn_context(date(), &blanks).contains("Registered projects: 0."));
    }

    #[test]
    fn home_turn_context_marks_omitted_names() {
        let names: Vec<String> = (0..40).map(|i| format!("project-number-{i:02}")).collect();
        let ctx = format_home_turn_context(date(), &names);
        assert!(ctx.contains(", …)"));
        assert!(ctx.len() <= HOME_TURN_CONTEXT_MAX_BYTES);
    }

    #[test]
    fn truncate_utf8_never_splits_a_char() {
        let text = "가나다";
        assert_eq!(truncate_utf8(text, 4), "가");
        assert_eq!(truncate_utf8(text, 0), "");
        assert_eq!(truncate_utf8(text, 9), text);
    }

    fn row(i: usize, status: &str, pad: usize) -> TriageRow {
        let key = format!("p{i:03}");
        TriageRow {
            key: key.clone(),
            status: status.to_string(),
            row: json!({ "key": key, "status": status, "summary": "x".repeat(pad) }),
        }
    }

    #[test]
    fn triage_page_fits_fifteen_worst_case_rows_in_budget() {
        let probe = serde_json::to_string(&row(0, "needs_you", 0).row)
            .expect("json")
            .len();
        let rows: Vec<TriageRow> = (0..50).map(|i| row(i, "needs_you", 266 - probe)).collect();
        assert_eq!(
            serde_json::to_string(&rows[0].row).expect("json").len(),
            266
        );
        let page = paginate_triage(rows, None).expect("page");
        assert_eq!(page.rows.len(), 15);
        assert!(page.bytes <= TRIAGE_PAGE_MAX_BYTES);
        let encoded = serde_json::to_string(&page.rows).expect("json");
        assert_eq!(encoded.len(), page.bytes);
        assert!(page.next_cursor.is_some());
    }

    #[test]
    fn triage_page_caps_rows_and_orders_exceptions_first() {
        let mut rows: Vec<TriageRow> = (0..30).map(|i| row(i, "running", 0)).collect();
        rows.push(row(90, "stale", 0));
        rows.push(row(91, "ready_to_merge", 0));
        rows.push(row(92, "needs_you", 0));
        rows.push(row(93, "conflict", 0));
        rows.push(row(94, "lock_stuck", 0));
        rows.push(row(95, "blocked", 0));
        let page = paginate_triage(rows, None).expect("page");
        assert_eq!(page.rows.len(), TRIAGE_PAGE_MAX_ROWS);
        let statuses: Vec<&str> = page.rows[..6]
            .iter()
            .map(|r| r["status"].as_str().expect("status"))
            .collect();
        assert_eq!(
            statuses,
            [
                "conflict",
                "blocked",
                "needs_you",
                "ready_to_merge",
                "stale",
                "lock_stuck"
            ]
        );
    }

    #[test]
    fn triage_cursor_walks_every_row_exactly_once() {
        let rows: Vec<TriageRow> = (0..47)
            .map(|i| {
                let status = ["running", "needs_you", "conflict", "stale"][i % 4];
                row(i, status, 120)
            })
            .collect();
        let mut seen = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let page = paginate_triage(rows.clone(), cursor.as_deref()).expect("page");
            assert!(page.bytes <= TRIAGE_PAGE_MAX_BYTES);
            seen.extend(
                page.rows
                    .iter()
                    .map(|r| r["key"].as_str().expect("key").to_string()),
            );
            match page.next_cursor {
                Some(next) => cursor = Some(next),
                None => break,
            }
        }
        let mut sorted = seen.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(seen.len(), 47);
        assert_eq!(sorted.len(), 47);
    }

    #[test]
    fn triage_oversized_row_becomes_stub_and_bad_cursor_is_rejected() {
        let rows = vec![row(0, "conflict", 5000), row(1, "running", 0)];
        let page = paginate_triage(rows.clone(), None).expect("page");
        assert_eq!(page.rows[0]["oversized"], json!(true));
        assert_eq!(page.rows.len(), 2);
        assert_eq!(
            paginate_triage(rows.clone(), Some("bogus")),
            Err(InvalidTriageCursor)
        );
        assert_eq!(
            paginate_triage(rows, Some("v1:9:p000")),
            Err(InvalidTriageCursor)
        );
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
}
