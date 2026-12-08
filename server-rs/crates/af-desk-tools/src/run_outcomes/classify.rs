use std::collections::BTreeMap;

use serde_json::Value;

pub const BOARD_SCHEMA: &str = "af-board/1";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Class {
    InProgress,
    Incomplete,
    Aborted,
    RuleViolation,
    UnreviewedMerge,
    Completed,
}

impl Class {
    pub const ALL: [Class; 6] = [
        Class::InProgress,
        Class::Incomplete,
        Class::Aborted,
        Class::RuleViolation,
        Class::UnreviewedMerge,
        Class::Completed,
    ];

    pub fn number(self) -> usize {
        Class::ALL
            .iter()
            .position(|c| *c == self)
            .map_or(0, |i| i + 1)
    }

    pub fn label(self) -> &'static str {
        match self {
            Class::InProgress => "진행 중",
            Class::Incomplete => "입력 불완전",
            Class::Aborted => "중단",
            Class::RuleViolation => "규칙 위반 잔존",
            Class::UnreviewedMerge => "미검증 병합",
            Class::Completed => "완료",
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            Class::Aborted | Class::RuleViolation | Class::UnreviewedMerge | Class::Completed
        )
    }
}

pub struct BoardRun {
    pub desired: String,
    pub intent_pending: bool,
    pub card_state: String,
}

pub struct BoardRequest {
    pub state: String,
    pub refused: Option<String>,
}

#[derive(Default)]
pub struct Board {
    pub runs: BTreeMap<String, BoardRun>,
    pub merged: BTreeMap<String, bool>,
    pub requests: Vec<(String, BoardRequest)>,
}

pub fn parse_board(text: &str) -> Result<Board, String> {
    let root: Value = serde_json::from_str(text).map_err(|e| format!("board JSON: {e}"))?;
    if root.get("schema").and_then(Value::as_str) != Some(BOARD_SCHEMA) {
        return Err(format!("board schema는 {BOARD_SCHEMA}여야 한다"));
    }
    let projects = root
        .get("projects")
        .and_then(Value::as_array)
        .ok_or("board에 projects[]가 없다(af status --all --board 출력만 받는다)")?;
    let mut board = Board::default();
    for project in projects {
        let id = project
            .get("id")
            .and_then(Value::as_str)
            .ok_or("projects[].id가 없다")?;
        let inner = project.get("board").ok_or("projects[].board가 없다")?;
        for run in array(inner, "runs") {
            let name = str_field(run, "run").ok_or("runs[].run이 없다")?;
            let key = format!("{id}/{name}");
            board.runs.insert(
                key,
                BoardRun {
                    desired: str_field(run, "desired").unwrap_or_default(),
                    intent_pending: run
                        .get("intent_pending")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    card_state: str_field(run, "card_state").unwrap_or_else(|| "-".to_string()),
                },
            );
        }
        for pr in array(inner, "prs") {
            if let Some(name) = str_field(pr, "run") {
                let merged = pr.get("merged").and_then(Value::as_bool).unwrap_or(false);
                let slot = board.merged.entry(format!("{id}/{name}")).or_insert(false);
                *slot |= merged;
            }
        }
        for request in array(inner, "requests") {
            board.requests.push((
                id.to_string(),
                BoardRequest {
                    state: str_field(request, "state").unwrap_or_else(|| "-".to_string()),
                    refused: str_field(request, "refused"),
                },
            ));
        }
    }
    Ok(board)
}

fn array<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value
        .get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn str_field(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_string)
}

#[derive(Default)]
pub struct Events {
    pub problem: Option<String>,
    pub aborted: Option<(String, String)>,
    pub blocked_reasons: Vec<String>,
    pub attempt_causes: Vec<String>,
    pub cost_kinds: Vec<String>,
    pub has_review: bool,
}

pub fn parse_events(texts: &[String]) -> Events {
    let mut events = Events::default();
    let mut prev_seq: Option<u64> = None;
    for text in texts {
        for (index, line) in text.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let Ok(value) = serde_json::from_str::<Value>(line) else {
                events
                    .problem
                    .get_or_insert(format!("줄 해석 실패 ({})", index + 1));
                continue;
            };
            let Some(seq) = value.get("seq").and_then(Value::as_u64) else {
                events
                    .problem
                    .get_or_insert(format!("seq 없음 ({})", index + 1));
                continue;
            };
            if let Some(prev) = prev_seq
                && seq != prev + 1
            {
                events
                    .problem
                    .get_or_insert(format!("seq 불연속 {prev}->{seq}"));
            }
            prev_seq = Some(seq);
            match value.get("type").and_then(Value::as_str) {
                Some("run.aborted") => {
                    let cause = str_field(&value, "cause").unwrap_or_else(|| "user".to_string());
                    let via = str_field(&value, "via").unwrap_or_else(|| "command".to_string());
                    events.aborted = Some((cause, via));
                }
                Some("run.blocked") => events
                    .blocked_reasons
                    .push(str_field(&value, "reason").unwrap_or_else(|| "-".to_string())),
                Some("attempt.reserved") => events
                    .attempt_causes
                    .push(str_field(&value, "cause").unwrap_or_else(|| "-".to_string())),
                Some("cost.call") => events
                    .cost_kinds
                    .push(str_field(&value, "kind").unwrap_or_else(|| "-".to_string())),
                Some("evidence.review") => events.has_review = true,
                _ => {}
            }
        }
    }
    events
}

pub fn last_observed_failed(summary: &Value) -> bool {
    summary
        .get("observed")
        .and_then(Value::as_array)
        .and_then(|list| list.last())
        .and_then(|last| last.get("outcome"))
        .and_then(Value::as_str)
        == Some("fail")
}

pub struct Outcome {
    pub class: Class,
    pub sub: String,
    pub detail: String,
    pub desk_outside_worker: bool,
}

pub fn classify(
    run: &BoardRun,
    merged: bool,
    events: Option<&Events>,
    observed_fail: bool,
) -> Outcome {
    let outcome = |class: Class, sub: &str, detail: &str| Outcome {
        class,
        sub: sub.to_string(),
        detail: detail.to_string(),
        desk_outside_worker: false,
    };
    let terminal = run.desired == "aborted" || run.desired == "done";
    if !terminal || run.intent_pending {
        let detail = if merged && run.desired != "done" {
            "pr.merged인데 desired가 done이 아님"
        } else {
            "-"
        };
        return outcome(Class::InProgress, &run.card_state, detail);
    }
    let Some(events) = events else {
        return outcome(Class::Incomplete, "-", "이벤트 파일 없음");
    };
    if let Some(problem) = &events.problem {
        return outcome(Class::Incomplete, "-", problem);
    }
    let host_only = !events.cost_kinds.is_empty() && events.cost_kinds.iter().all(|k| k == "host");
    let mut result = if run.desired == "aborted" {
        match &events.aborted {
            Some((cause, via)) => {
                outcome(Class::Aborted, cause, &format!("cause={cause} via={via}"))
            }
            None => outcome(Class::Aborted, "레코드 없음", "run.aborted 레코드 없음"),
        }
    } else if observed_fail {
        outcome(Class::RuleViolation, "-", "마지막 observed 결과 fail")
    } else if merged && !events.has_review {
        outcome(Class::UnreviewedMerge, "-", "evidence.review 없음")
    } else {
        outcome(Class::Completed, "-", "-")
    };
    result.desk_outside_worker = host_only;
    result
}
