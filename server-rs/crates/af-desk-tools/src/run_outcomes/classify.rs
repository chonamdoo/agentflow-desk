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

pub fn parse_events(pages: &[(String, String)], after_seq: u64, run: &str) -> Events {
    let mut events = Events::default();
    let mut expected = after_seq.saturating_add(1);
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
            let line_run = attributes
                .and_then(|a| a.get("agent_flow.run_id"))
                .and_then(Value::as_str);
            if line_run != Some(run) {
                events.problem.get_or_insert(format!(
                    "{at} run id 불일치(기대 {run}, 실제 {})",
                    line_run.unwrap_or("없음")
                ));
            }
            if seq != expected {
                events
                    .problem
                    .get_or_insert(format!("{at} seq 불연속(기대 {expected}, 실제 {seq})"));
            }
            let Some(next) = seq.checked_add(1) else {
                events.problem.get_or_insert(format!("{at} seq 범위 초과"));
                break;
            };
            expected = next;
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

pub enum CostEvidence {
    HostOnly(bool),
    Empty,
    Mispaired(String),
}

pub fn parse_cost(text: &str, run: &str) -> Result<CostEvidence, String> {
    let root: Value = serde_json::from_str(text).map_err(|e| format!("cost JSON: {e}"))?;
    if root.get("format").and_then(Value::as_str) != Some(COST_FORMAT) {
        return Err(format!("cost format은 {COST_FORMAT}여야 한다"));
    }
    let calls = root
        .get("calls")
        .and_then(Value::as_array)
        .ok_or("cost에 calls[]가 없다")?;
    let mispaired = |actual: &str| {
        Ok(CostEvidence::Mispaired(format!(
            "cost run id 불일치(기대 {run}, 실제 {actual})"
        )))
    };
    let runs = root.get("runs").and_then(Value::as_array);
    let single = root.get("run").and_then(Value::as_str);
    match single {
        Some(file_run) if file_run != run => return mispaired(file_run),
        Some(_) => {}
        None => {
            let listed = runs.is_some_and(|r| r.iter().any(|x| x.as_str() == Some(run)));
            if !listed {
                return mispaired("runs[]에 없음");
            }
        }
    }
    if single.is_some() && runs.is_some_and(|r| r.len() != 1 || r[0].as_str() != Some(run)) {
        return mispaired("runs[] 불일치");
    }
    let mut kinds = Vec::new();
    for call in calls {
        let Some(call_run) = call.get("run").and_then(Value::as_str) else {
            return Ok(CostEvidence::Mispaired("cost calls[].run 없음".to_string()));
        };
        if call_run != run {
            if single.is_some() {
                return mispaired(call_run);
            }
            continue;
        }
        let Some(kind) = call.get("kind").and_then(Value::as_str) else {
            return Ok(CostEvidence::Mispaired(
                "cost calls[].kind 없음".to_string(),
            ));
        };
        kinds.push(kind);
    }
    if kinds.is_empty() {
        return Ok(CostEvidence::Empty);
    }
    Ok(CostEvidence::HostOnly(kinds.iter().all(|k| *k == "host")))
}

pub enum SummaryEvidence {
    ObservedFail(bool),
    Mispaired(String),
}

pub fn read_summary(summary: &Value, run: &str) -> Result<SummaryEvidence, String> {
    let card = summary
        .get("summary")
        .ok_or("summary 파일에 summary 객체가 없다(af status --summary 출력만 받는다)")?;
    let file_run = card.get("run").and_then(Value::as_str);
    if file_run != Some(run) {
        return Ok(SummaryEvidence::Mispaired(format!(
            "summary run id 불일치(기대 {run}, 실제 {})",
            file_run.unwrap_or("없음")
        )));
    }
    let observed = card
        .get("observed")
        .and_then(Value::as_array)
        .ok_or("summary.observed[]가 없다")?;
    Ok(SummaryEvidence::ObservedFail(observed.iter().any(|gate| {
        gate.get("outcome").and_then(Value::as_str) == Some("fail")
    })))
}

pub struct Inputs<'a> {
    pub merged: bool,
    pub events: Option<&'a Events>,
    pub observed_fail: bool,
    pub host_only: Option<bool>,
    pub input_problem: Option<String>,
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
    if let Some(problem) = &inputs.input_problem {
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
