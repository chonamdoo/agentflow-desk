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

pub const EVENTS_SCHEMA: &str = "af-events/1";
pub const COST_FORMAT: &str = "af-cost/1";
const HUMAN_ACTOR: &str = "human";

#[derive(Default)]
pub struct Events {
    pub problem: Option<String>,
    pub abort_actor: Option<String>,
    pub has_review: bool,
    pub has_done: bool,
}

pub fn parse_events(pages: &[(String, String)], after_seq: u64) -> Events {
    let mut events = Events::default();
    let mut expected = after_seq + 1;
    let mut seen = 0usize;
    for (path, text) in pages {
        let name = std::path::Path::new(path)
            .file_name()
            .map_or_else(|| path.clone(), |n| n.to_string_lossy().into_owned());
        for (index, line) in text.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let at = format!("{name}:{}", index + 1);
            let Ok(value) = serde_json::from_str::<Value>(line) else {
                events.problem.get_or_insert(format!("{at} 줄 해석 실패"));
                continue;
            };
            if value.get("schema").and_then(Value::as_str) != Some(EVENTS_SCHEMA) {
                events
                    .problem
                    .get_or_insert(format!("{at} schema가 {EVENTS_SCHEMA}가 아님"));
                continue;
            }
            let attributes = value.get("attributes");
            let Some(seq) = attributes
                .and_then(|a| a.get("agent_flow.seq"))
                .and_then(Value::as_u64)
            else {
                events
                    .problem
                    .get_or_insert(format!("{at} agent_flow.seq 없음"));
                continue;
            };
            seen += 1;
            if seq != expected {
                events
                    .problem
                    .get_or_insert(format!("{at} seq 불연속 {expected}->{seq}"));
            }
            expected = seq + 1;
            match value.get("name").and_then(Value::as_str) {
                Some("run.aborted") => {
                    events.abort_actor = Some(
                        attributes
                            .and_then(|a| a.get("agent_flow.actor.kind"))
                            .and_then(Value::as_str)
                            .unwrap_or("-")
                            .to_string(),
                    );
                }
                Some("evidence.review") => events.has_review = true,
                Some("run.done") => events.has_done = true,
                _ => {}
            }
        }
    }
    if seen == 0 && events.problem.is_none() {
        events.problem = Some("이벤트 0줄".to_string());
    }
    events
}

pub fn parse_cost_host_only(text: &str) -> Result<bool, String> {
    let root: Value = serde_json::from_str(text).map_err(|e| format!("cost JSON: {e}"))?;
    if root.get("format").and_then(Value::as_str) != Some(COST_FORMAT) {
        return Err(format!("cost format은 {COST_FORMAT}여야 한다"));
    }
    let calls = root
        .get("calls")
        .and_then(Value::as_array)
        .ok_or("cost에 calls[]가 없다")?;
    Ok(!calls.is_empty()
        && calls
            .iter()
            .all(|c| c.get("kind").and_then(Value::as_str) == Some("host")))
}

pub fn any_observed_failed(summary: &Value) -> Result<bool, String> {
    let observed = summary
        .get("summary")
        .ok_or("summary 파일에 summary 객체가 없다(af status --summary 출력만 받는다)")?
        .get("observed")
        .and_then(Value::as_array)
        .ok_or("summary.observed[]가 없다")?;
    Ok(observed
        .iter()
        .any(|gate| gate.get("outcome").and_then(Value::as_str) == Some("fail")))
}

pub struct Inputs<'a> {
    pub merged: bool,
    pub events: Option<&'a Events>,
    pub observed_fail: bool,
    pub host_only: Option<bool>,
}

pub struct Outcome {
    pub class: Class,
    pub sub: String,
    pub detail: String,
    pub merged_mismatch: bool,
    pub host_only: Option<bool>,
}

pub fn classify(run: &BoardRun, inputs: &Inputs) -> Outcome {
    let outcome = |class: Class, sub: &str, detail: &str| Outcome {
        class,
        sub: sub.to_string(),
        detail: detail.to_string(),
        merged_mismatch: false,
        host_only: None,
    };
    if inputs.merged && run.desired != "done" {
        let mut result = outcome(
            Class::InProgress,
            &run.card_state,
            "pr.merged인데 desired가 done이 아님",
        );
        result.merged_mismatch = true;
        return result;
    }
    let terminal = run.desired == "aborted" || run.desired == "done";
    if !terminal || run.intent_pending {
        return outcome(Class::InProgress, &run.card_state, "-");
    }
    let Some(events) = inputs.events else {
        return outcome(Class::Incomplete, "-", "이벤트 파일 없음");
    };
    if let Some(problem) = &events.problem {
        return outcome(Class::Incomplete, "-", problem);
    }
    if run.desired == "done" && !events.has_done {
        return outcome(Class::Incomplete, "-", "run.done 이벤트 없음");
    }
    let mut result = if run.desired == "aborted" {
        match &events.abort_actor {
            Some(kind) if kind == HUMAN_ACTOR => {
                outcome(Class::Aborted, "actor.kind=human", "actor.kind=human")
            }
            Some(kind) => outcome(
                Class::Aborted,
                "actor.kind!=human",
                &format!("actor.kind={kind}"),
            ),
            None => outcome(Class::Aborted, "레코드 없음", "run.aborted 레코드 없음"),
        }
    } else if inputs.observed_fail {
        outcome(Class::RuleViolation, "-", "observed 게이트 fail")
    } else if inputs.merged && !events.has_review {
        outcome(Class::UnreviewedMerge, "-", "evidence.review 없음")
    } else {
        outcome(Class::Completed, "-", "-")
    };
    result.host_only = inputs.host_only;
    result
}
