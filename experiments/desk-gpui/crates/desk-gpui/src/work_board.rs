use std::collections::HashMap;
use std::sync::Arc;

use desk_protocol::types::{Capabilities, CapabilityState, Session};
use serde_json::Value;

use crate::theme::ThemePalette;

pub const PM_WORK_TASKS_CAPABILITY: &str = "sessions.pm_work_tasks";
pub const WORK_TASK_PURPOSE: &str = "work_task";
const WORK_TASKS_SCHEMA: &str = "desk-work-tasks/1";
pub const PM_ROLE: &str = "pm";

pub fn pm_work_tasks_available(caps: Option<&Capabilities>) -> bool {
    caps.and_then(|caps| caps.items.get(PM_WORK_TASKS_CAPABILITY))
        .is_some_and(|state| matches!(state, CapabilityState::Available))
}

pub fn is_work_task_session(session: &Session) -> bool {
    session.purpose == WORK_TASK_PURPOSE
}

pub fn board_owner(session: &Session) -> Option<String> {
    if is_work_task_session(session) {
        return session.parent_session_id.clone();
    }
    (session.role == PM_ROLE).then(|| session.id.clone())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkState {
    NotStarted,
    Waiting,
    Running,
    NeedsReview,
    Paused,
    Failed,
    Done,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkGroup {
    Live,
    Waiting,
    Finished,
}

impl WorkState {
    fn from_wire(raw: &str) -> Self {
        match raw.trim() {
            "not_started" => Self::NotStarted,
            "waiting" => Self::Waiting,
            "running" => Self::Running,
            "paused" => Self::Paused,
            "failed" => Self::Failed,
            "done" => Self::Done,
            _ => Self::NeedsReview,
        }
    }

    pub fn label_ko(self) -> &'static str {
        match self {
            Self::NotStarted => "시작 전",
            Self::Waiting => "대기",
            Self::Running => "진행 중",
            Self::NeedsReview => "확인 필요",
            Self::Paused => "멈춤",
            Self::Failed => "실패",
            Self::Done => "완료",
        }
    }

    pub fn color(self, palette: &ThemePalette) -> u32 {
        match self {
            Self::NotStarted | Self::Waiting => palette.idle,
            Self::Running => palette.running,
            Self::NeedsReview => palette.needs,
            Self::Paused => palette.human,
            Self::Failed => palette.failed,
            Self::Done => palette.done,
        }
    }

    pub fn group(self) -> WorkGroup {
        match self {
            Self::NotStarted | Self::Waiting => WorkGroup::Waiting,
            Self::Running | Self::NeedsReview | Self::Paused | Self::Failed => WorkGroup::Live,
            Self::Done => WorkGroup::Finished,
        }
    }
}

fn reason_ko(state: WorkState, reason: Option<&str>, waiting_for: &[String]) -> &'static str {
    match (state, reason.unwrap_or_default()) {
        (WorkState::NotStarted, _) => "승인하면 시작해요",
        (WorkState::Waiting, "slot") => "자리가 나면 시작해요",
        (WorkState::Waiting, "host_hold") => "서버가 잠시 멈춰 뒀어요",
        (WorkState::Waiting, _) if waiting_for.is_empty() => "곧 시작해요",
        (WorkState::Waiting, _) => "앞 작업이 끝나면 시작해요",
        (WorkState::Running, _) => "하고 있어요",
        (WorkState::NeedsReview, "result") => "결과가 나왔어요",
        (WorkState::NeedsReview, "question") => "물어볼 것이 있어요",
        (WorkState::NeedsReview, "send") => "보내도 될지 물어봐요",
        (WorkState::NeedsReview, "send_check") => "보냈는지 확인해 주세요",
        (WorkState::NeedsReview, "no_result") => "결과 없이 끝났어요",
        (WorkState::NeedsReview, "start_unknown") => "시작했는지 확인해 주세요",
        (WorkState::NeedsReview, "run_needs_you") => "답을 기다리고 있어요",
        (WorkState::NeedsReview, "run_blocked") => "더 할 수 없어서 멈췄어요",
        (WorkState::NeedsReview, _) => "상태를 확인해 주세요",
        (WorkState::Paused, "estop") => "전체 정지로 멈췄어요",
        (WorkState::Paused, "server_restarted") => "서버가 다시 켜지면서 멈췄어요",
        (WorkState::Paused, "turn_interrupted") => "답변이 끊겨서 멈췄어요",
        (WorkState::Paused, _) => "멈춰 뒀어요",
        (WorkState::Failed, "start_failed") => "시작하지 못했어요",
        (WorkState::Failed, "run_failed") => "실행하다 실패했어요",
        (WorkState::Failed, "withdrawn") => "시작하지 않고 닫았어요",
        (WorkState::Failed, "cancelled") => "취소했어요",
        (WorkState::Failed, _) => "하다가 실패했어요",
        (WorkState::Done, _) => "끝났어요",
    }
}

fn kind_ko(kind: &str) -> String {
    match kind {
        "dev" => "개발".to_string(),
        "design" => "디자인".to_string(),
        "ad" => "광고".to_string(),
        other => other.to_string(),
    }
}

fn completion_ko(raw: &str) -> &'static str {
    match raw {
        "human_choice" => "결과 하나를 고르면 완료",
        "human_approval" => "결과를 승인하면 완료",
        _ => "검사를 모두 통과하면 완료",
    }
}

pub(crate) fn text(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

fn flag(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(false)
}

pub(crate) fn epoch_ms(raw: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(raw)
        .ok()
        .map(|at| at.timestamp_millis())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkRequestRef {
    pub id: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkTask {
    pub id: String,
    pub batch_id: String,
    pub kind: String,
    pub title: String,
    pub state: WorkState,
    reason: Option<String>,
    activity: Option<String>,
    completion: String,
    waiting_for: Vec<String>,
    pub todo: Option<(u64, u64)>,
    pub provider: String,
    pub model: String,
    pub session_id: Option<String>,
    pub run_id: Option<String>,
    started_ms: Option<i64>,
    ended_ms: Option<i64>,
    elapsed_ms: Option<i64>,
    pub can_resume: bool,
    pub parent_archived: bool,
    pub request: Option<WorkRequestRef>,
}

impl WorkTask {
    fn from_wire(value: &Value) -> Option<Self> {
        let id = text(value, "id")?;
        let waiting_for = value
            .get("waitingFor")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|entry| text(entry, "title").or_else(|| text(entry, "ref")))
            .collect();
        let todo = value.get("todo").and_then(|todo| {
            let total = todo.get("total")?.as_u64().filter(|total| *total > 0)?;
            Some((todo.get("done")?.as_u64()?.min(total), total))
        });
        Some(Self {
            batch_id: text(value, "batchId").unwrap_or_default(),
            kind: text(value, "kind").unwrap_or_default(),
            title: text(value, "title")
                .or_else(|| text(value, "ref"))
                .unwrap_or_else(|| "이름 없는 작업".to_string()),
            state: WorkState::from_wire(
                value
                    .get("status")
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
            ),
            reason: text(value, "reason"),
            activity: text(value, "activity"),
            completion: text(value, "completion").unwrap_or_default(),
            waiting_for,
            todo,
            provider: text(value, "provider").unwrap_or_default(),
            model: text(value, "model").unwrap_or_default(),
            session_id: text(value, "sessionId"),
            run_id: text(value, "runId"),
            started_ms: text(value, "startedAt").as_deref().and_then(epoch_ms),
            ended_ms: text(value, "endedAt").as_deref().and_then(epoch_ms),
            elapsed_ms: value.get("elapsedMs").and_then(Value::as_i64),
            can_resume: flag(value, "canResume"),
            parent_archived: false,
            request: value.get("request").and_then(|request| {
                Some(WorkRequestRef {
                    id: text(request, "id")?,
                    title: text(request, "title").unwrap_or_default(),
                })
            }),
            id,
        })
    }

    #[cfg(any(test, feature = "gallery"))]
    pub fn list_from_wire(values: &[Value]) -> Vec<Self> {
        values.iter().filter_map(Self::from_wire).collect()
    }

    pub fn is_left_open(&self) -> bool {
        match self.state {
            WorkState::Done | WorkState::NotStarted => false,
            WorkState::Failed => self.can_resume,
            WorkState::Paused => self.reason.as_deref() != Some("user"),
            WorkState::Waiting | WorkState::Running | WorkState::NeedsReview => true,
        }
    }

    pub fn start_is_unknown(&self) -> bool {
        self.reason.as_deref() == Some("start_unknown")
    }

    pub fn detail(&self) -> String {
        match self.state {
            WorkState::Waiting if !self.waiting_for.is_empty() && self.reason_waits_for_tasks() => {
                format!("{} · {}", self.reason_text(), self.waiting_for.join(", "))
            }
            WorkState::Waiting | WorkState::NotStarted => self.reason_text().to_string(),
            _ => self
                .activity
                .clone()
                .unwrap_or_else(|| self.reason_text().to_string()),
        }
    }

    fn reason_waits_for_tasks(&self) -> bool {
        !matches!(self.reason.as_deref(), Some("slot" | "host_hold"))
    }

    fn reason_text(&self) -> &'static str {
        reason_ko(self.state, self.reason.as_deref(), &self.waiting_for)
    }

    pub fn assigned_line(&self, provider_name: &str) -> String {
        let kind = kind_ko(&self.kind);
        let job = if kind.is_empty() {
            "PM이 맡긴 작업".to_string()
        } else {
            format!("PM이 맡긴 {kind} 작업")
        };
        [job.as_str(), provider_name, self.model.as_str()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" · ")
    }

    pub fn completion_text(&self) -> &'static str {
        completion_ko(&self.completion)
    }

    pub fn elapsed_label(&self, now_ms: i64) -> Option<String> {
        let started = self.started_ms?;
        let elapsed = match self.ended_ms {
            Some(ended) => self.elapsed_ms.unwrap_or(ended - started),
            None => now_ms - started,
        };
        Some(duration_ko(elapsed))
    }
}

pub(crate) fn duration_ko(elapsed_ms: i64) -> String {
    let minutes = elapsed_ms.max(0) / 60_000;
    match (minutes / 60, minutes % 60) {
        (0, 0) => "1분 미만".to_string(),
        (0, minutes) => format!("{minutes}분"),
        (hours, 0) => format!("{hours}시간"),
        (hours, minutes) => format!("{hours}시간 {minutes}분"),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkBoard {
    pub session_id: String,
    pub revision: String,
    pub answer_count: u64,
    pub tasks: Vec<WorkTask>,
}

impl WorkBoard {
    pub fn from_wire(value: &Value) -> Option<Self> {
        if value.get("schema").and_then(Value::as_str) != Some(WORK_TASKS_SCHEMA) {
            return None;
        }
        Some(Self {
            session_id: text(value, "sessionId")?,
            revision: text(value, "revision").unwrap_or_default(),
            answer_count: value
                .get("pm")
                .and_then(|pm| pm.get("answerCount"))
                .and_then(Value::as_u64)
                .unwrap_or(0),
            tasks: value
                .get("tasks")?
                .as_array()?
                .iter()
                .filter_map(WorkTask::from_wire)
                .collect(),
        })
    }

    pub fn in_group(&self, group: WorkGroup) -> impl Iterator<Item = &WorkTask> {
        self.tasks
            .iter()
            .filter(move |task| task.state.group() == group)
    }

    pub fn count(&self, state: WorkState) -> usize {
        self.tasks.iter().filter(|task| task.state == state).count()
    }

    pub fn is_started(&self) -> bool {
        self.tasks
            .iter()
            .any(|task| task.state != WorkState::NotStarted)
    }

    pub fn task_for_session(&self, session_id: &str) -> Option<&WorkTask> {
        self.tasks
            .iter()
            .find(|task| task.session_id.as_deref() == Some(session_id))
    }

    pub fn has_batch(&self, batch_id: &str) -> bool {
        self.tasks.iter().any(|task| task.batch_id == batch_id)
    }

    pub fn holds(&self, session_id: &str) -> bool {
        self.session_id == session_id || self.task_for_session(session_id).is_some()
    }

    pub fn live_summary(&self) -> String {
        let parts = [
            WorkState::Running,
            WorkState::NeedsReview,
            WorkState::Paused,
            WorkState::Failed,
        ]
        .into_iter()
        .filter_map(|state| {
            let count = self.count(state);
            (count > 0).then(|| format!("{count}개 {}", state.label_ko()))
        })
        .collect::<Vec<_>>();
        if !parts.is_empty() {
            return parts.join(" · ");
        }
        if self.count(WorkState::Done) == self.tasks.len() {
            return "모두 끝났어요".to_string();
        }
        "아직 시작한 작업이 없어요".to_string()
    }

    pub fn brief_summary(&self) -> String {
        [
            WorkState::NeedsReview,
            WorkState::Running,
            WorkState::Paused,
            WorkState::Failed,
            WorkState::Waiting,
            WorkState::NotStarted,
            WorkState::Done,
        ]
        .into_iter()
        .filter_map(|state| {
            let count = self.count(state);
            (count > 0).then(|| format!("{} {count}", state.label_ko()))
        })
        .collect::<Vec<_>>()
        .join(" · ")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkBoardRequest {
    pub session_id: String,
    pub generation: u64,
}

#[derive(Debug, Default)]
pub struct WorkBoardState {
    owner: Option<String>,
    generation: u64,
    board: Option<Arc<WorkBoard>>,
    error: Option<String>,
    seen_answers: HashMap<String, u64>,
}

impl WorkBoardState {
    pub fn board(&self) -> Option<&Arc<WorkBoard>> {
        self.board.as_ref()
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn owner(&self) -> Option<&str> {
        self.owner.as_deref()
    }

    pub fn select(&mut self, owner: Option<String>) -> Option<WorkBoardRequest> {
        if self.owner == owner {
            return None;
        }
        self.owner = owner;
        self.board = None;
        self.error = None;
        self.refresh()
    }

    pub fn refresh(&mut self) -> Option<WorkBoardRequest> {
        self.generation = self.generation.wrapping_add(1);
        Some(WorkBoardRequest {
            session_id: self.owner.clone()?,
            generation: self.generation,
        })
    }

    pub fn on_event(&mut self, session_id: &str, revision: &str) -> Option<WorkBoardRequest> {
        let current = self.owner.as_deref() == Some(session_id)
            && self
                .board
                .as_ref()
                .is_none_or(|board| revision.is_empty() || board.revision != revision);
        if !current {
            return None;
        }
        self.refresh()
    }

    pub fn apply(
        &mut self,
        request: &WorkBoardRequest,
        result: Result<Value, String>,
        viewing: Option<&str>,
    ) -> bool {
        if self.owner.as_deref() != Some(request.session_id.as_str())
            || self.generation != request.generation
        {
            return false;
        }
        match result.map(|value| WorkBoard::from_wire(&value)) {
            Ok(Some(board)) => {
                self.seen_answers
                    .entry(board.session_id.clone())
                    .or_insert(board.answer_count);
                self.board = Some(Arc::new(board));
                self.error = None;
                self.mark_viewing(viewing);
            }
            Ok(None) => {
                self.error = Some("작업 목록을 읽지 못했어요. 앱을 업데이트해 주세요.".to_string());
            }
            Err(message) => self.error = Some(message),
        }
        true
    }

    pub fn mark_viewing(&mut self, viewing: Option<&str>) {
        if let Some(board) = self.board.as_ref()
            && viewing == Some(board.session_id.as_str())
        {
            self.seen_answers
                .insert(board.session_id.clone(), board.answer_count);
        }
    }

    pub fn unread(&self) -> u64 {
        self.board.as_ref().map_or(0, |board| {
            let seen = self
                .seen_answers
                .get(&board.session_id)
                .copied()
                .unwrap_or(board.answer_count);
            board.answer_count.saturating_sub(seen)
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn task(id: &str, status: &str) -> Value {
        json!({
            "id": id, "ref": id, "batchId": "batch-1", "kind": "design",
            "title": format!("{id} 작업"), "status": status, "reason": null,
            "activity": null, "completion": "human_choice", "waitingFor": [],
            "todo": null, "provider": "someone-new", "model": "m-1",
            "sessionId": format!("s-{id}"), "runId": null,
            "startedAt": "2026-12-23T05:00:00.000Z", "endedAt": null, "elapsedMs": 0,
            "canPause": true, "canResume": false
        })
    }

    fn board(tasks: Vec<Value>, answers: u64, revision: &str) -> Value {
        json!({
            "schema": "desk-work-tasks/1", "sessionId": "pm-1", "projectId": "p-1",
            "revision": revision, "pm": {"answerCount": answers, "latestAnswerAt": null},
            "tasks": tasks
        })
    }

    #[test]
    fn work_is_left_open_until_it_ends_or_a_person_stops_it() {
        for (status, reason, can_resume, open) in [
            ("running", None, false, true),
            ("waiting", Some("slot"), false, true),
            ("needs_review", Some("result"), false, true),
            ("needs_review", Some("start_unknown"), false, true),
            ("paused", Some("server_restarted"), true, true),
            ("paused", Some("user"), true, false),
            ("failed", Some("turn_failed"), true, true),
            ("failed", Some("cancelled"), false, false),
            ("not_started", Some("plan_not_approved"), false, false),
            ("done", None, false, false),
        ] {
            let mut wire = task("one", status);
            wire["reason"] = json!(reason);
            wire["canResume"] = json!(can_resume);
            let task = WorkTask::from_wire(&wire).expect("a task");
            assert_eq!(task.is_left_open(), open, "{status} {reason:?}");
        }
    }

    #[test]
    fn the_shared_list_and_event_are_read_as_the_server_writes_them() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../../../design/fixtures/pm-work-tasks/responses.json"
        ))
        .expect("shared response fixture");
        let parsed = WorkBoard::from_wire(&fixture["list"]).expect("shared list");
        let wire = fixture["list"]["tasks"].as_array().expect("tasks");
        assert_eq!(parsed.tasks.len(), wire.len());
        for (task, wire) in parsed.tasks.iter().zip(wire) {
            assert_eq!(wire["id"], task.id.as_str());
            assert_eq!(wire["title"], task.title.as_str());
            assert_eq!(wire["sessionId"].as_str(), task.session_id.as_deref());
            assert_eq!(
                wire["request"]["id"].as_str(),
                task.request.as_ref().map(|request| request.id.as_str())
            );
            let known = matches!(
                wire["status"].as_str(),
                Some("needs_review" | "waiting" | "running" | "done")
            );
            assert!(known, "{wire}");
        }
        assert_eq!(
            parsed.brief_summary(),
            format!(
                "확인 필요 {} · 대기 {}",
                parsed.count(WorkState::NeedsReview),
                parsed.count(WorkState::Waiting)
            )
        );

        let mut state = WorkBoardState::default();
        let owner = fixture["event"]["sessionId"].as_str().expect("event owner");
        let revision = fixture["event"]["revision"].as_str().expect("revision");
        let request = state.select(Some(owner.to_string())).expect("first read");
        assert!(state.apply(&request, Ok(fixture["list"].clone()), None));
        assert_eq!(state.on_event(owner, revision), None);
        assert!(state.on_event(owner, "a-newer-one").is_some());
    }

    #[test]
    fn unknown_status_asks_for_review_and_keeps_the_provider() {
        let parsed = WorkBoard::from_wire(&board(vec![task("a", "melting")], 0, "r")).unwrap();
        assert_eq!(parsed.tasks[0].state, WorkState::NeedsReview);
        assert_eq!(parsed.tasks[0].state.label_ko(), "확인 필요");
        assert_eq!(parsed.tasks[0].detail(), "상태를 확인해 주세요");
        assert_eq!(
            parsed.tasks[0].assigned_line("Someone New"),
            "PM이 맡긴 디자인 작업 · Someone New · m-1"
        );
    }

    #[test]
    fn every_status_has_a_group_and_a_plain_reason() {
        let cases = [
            (
                "not_started",
                "plan_not_approved",
                WorkGroup::Waiting,
                "승인하면 시작해요",
            ),
            (
                "waiting",
                "slot",
                WorkGroup::Waiting,
                "자리가 나면 시작해요",
            ),
            (
                "waiting",
                "host_hold",
                WorkGroup::Waiting,
                "서버가 잠시 멈춰 뒀어요",
            ),
            ("running", "", WorkGroup::Live, "하고 있어요"),
            (
                "needs_review",
                "send",
                WorkGroup::Live,
                "보내도 될지 물어봐요",
            ),
            (
                "needs_review",
                "start_unknown",
                WorkGroup::Live,
                "시작했는지 확인해 주세요",
            ),
            ("paused", "estop", WorkGroup::Live, "전체 정지로 멈췄어요"),
            (
                "needs_review",
                "run_blocked",
                WorkGroup::Live,
                "더 할 수 없어서 멈췄어요",
            ),
            (
                "failed",
                "withdrawn",
                WorkGroup::Live,
                "시작하지 않고 닫았어요",
            ),
            ("failed", "cancelled", WorkGroup::Live, "취소했어요"),
            ("done", "", WorkGroup::Finished, "끝났어요"),
        ];
        for (status, reason, group, text) in cases {
            let mut wire = task("a", status);
            wire["reason"] = json!(reason);
            let parsed = WorkTask::from_wire(&wire).unwrap();
            assert_eq!(parsed.state.group(), group, "{status}");
            assert_eq!(parsed.detail(), text, "{status}/{reason}");
        }
    }

    #[test]
    fn a_board_knows_its_own_plans_and_conversations() {
        let mut wire = task("a", "running");
        wire["batchId"] = json!("batch-1");
        wire["sessionId"] = json!("s-a");
        let parsed = WorkBoard::from_wire(&board(vec![wire], 0, "r")).unwrap();
        assert!(parsed.has_batch("batch-1"));
        assert!(!parsed.has_batch("batch-of-another-conversation"));
        assert!(parsed.holds("pm-1") && parsed.holds("s-a"));
        assert!(!parsed.holds("s-elsewhere"));
    }

    #[test]
    fn waiting_names_the_tasks_it_waits_for() {
        let mut wire = task("a", "waiting");
        wire["reason"] = json!("dependency");
        wire["waitingFor"] = json!([{"ref": "p", "title": "포스터 시안"}, {"ref": "copy"}]);
        assert_eq!(
            WorkTask::from_wire(&wire).unwrap().detail(),
            "앞 작업이 끝나면 시작해요 · 포스터 시안, copy"
        );
    }

    #[test]
    fn summaries_count_by_state() {
        let parsed = WorkBoard::from_wire(&board(
            vec![
                task("a", "running"),
                task("b", "needs_review"),
                task("c", "running"),
                task("d", "waiting"),
            ],
            0,
            "r",
        ))
        .unwrap();
        assert_eq!(parsed.live_summary(), "2개 진행 중 · 1개 확인 필요");
        assert_eq!(parsed.brief_summary(), "확인 필요 1 · 진행 중 2 · 대기 1");
        let done = WorkBoard::from_wire(&board(vec![task("a", "done")], 0, "r")).unwrap();
        assert_eq!(done.live_summary(), "모두 끝났어요");
    }

    #[test]
    fn elapsed_counts_from_start_until_the_task_ends() {
        let start = chrono::DateTime::parse_from_rfc3339("2026-12-23T05:00:00Z")
            .unwrap()
            .timestamp_millis();
        let running = WorkTask::from_wire(&task("a", "running")).unwrap();
        assert_eq!(running.elapsed_label(start).as_deref(), Some("1분 미만"));
        assert_eq!(
            running.elapsed_label(start + 6 * 60_000).as_deref(),
            Some("6분")
        );
        assert_eq!(
            running.elapsed_label(start + 65 * 60_000).as_deref(),
            Some("1시간 5분")
        );
        let mut ended = task("a", "done");
        ended["endedAt"] = json!("2026-12-23T05:09:00.000Z");
        ended["elapsedMs"] = json!(540_000);
        assert_eq!(
            WorkTask::from_wire(&ended)
                .unwrap()
                .elapsed_label(start + 99 * 60_000)
                .as_deref(),
            Some("9분")
        );
    }

    #[test]
    fn unread_counts_only_answers_that_arrived_while_away() {
        let mut state = WorkBoardState::default();
        let first = state.select(Some("pm-1".into())).unwrap();
        assert!(state.apply(
            &first,
            Ok(board(vec![task("a", "running")], 3, "r1")),
            Some("s-a")
        ));
        assert_eq!(state.unread(), 0);

        assert_eq!(state.on_event("pm-1", "r1"), None);
        assert_eq!(state.on_event("pm-other", "r2"), None);
        let second = state.on_event("pm-1", "r2").unwrap();
        assert!(state.apply(
            &second,
            Ok(board(vec![task("a", "running")], 5, "r2")),
            Some("s-a")
        ));
        assert_eq!(state.unread(), 2);

        state.mark_viewing(Some("pm-1"));
        assert_eq!(state.unread(), 0);
    }

    #[test]
    fn late_answers_for_another_conversation_are_dropped() {
        let mut state = WorkBoardState::default();
        let old = state.select(Some("pm-1".into())).unwrap();
        state.select(Some("pm-2".into())).unwrap();
        assert!(!state.apply(&old, Ok(board(vec![task("a", "running")], 1, "r")), None));
        assert!(state.board().is_none());
    }

    #[test]
    fn a_failed_refresh_keeps_the_last_list() {
        let mut state = WorkBoardState::default();
        let first = state.select(Some("pm-1".into())).unwrap();
        state.apply(&first, Ok(board(vec![task("a", "running")], 1, "r1")), None);
        let second = state.refresh().unwrap();
        assert!(state.apply(&second, Err("연결이 끊겼어요".into()), None));
        assert_eq!(state.board().unwrap().tasks.len(), 1);
        assert_eq!(state.error(), Some("연결이 끊겼어요"));
    }

    #[test]
    fn only_an_available_capability_opens_the_panel() {
        let caps = |state: Value| -> Capabilities {
            serde_json::from_value(json!({
                "schema": 1, "items": {"sessions.pm_work_tasks": state}
            }))
            .unwrap()
        };
        assert!(!pm_work_tasks_available(None));
        assert!(!pm_work_tasks_available(Some(&caps(
            json!({"state": "unavailable", "reason": "disabled"})
        ))));
        assert!(pm_work_tasks_available(Some(&caps(
            json!({"state": "available"})
        ))));
    }

    #[test]
    fn work_sessions_belong_to_their_parent_board() {
        let session = |id: &str, role: &str, purpose: &str, parent: Option<&str>| -> Session {
            serde_json::from_value(json!({
                "id": id, "role": role, "purpose": purpose,
                "parentSessionId": parent, "status": "running"
            }))
            .unwrap()
        };
        assert_eq!(
            board_owner(&session("w", "worker", "work_task", Some("pm-1"))),
            Some("pm-1".into())
        );
        assert_eq!(
            board_owner(&session("pm-1", "pm", "", None)),
            Some("pm-1".into())
        );
        assert_eq!(board_owner(&session("x", "worker", "", None)), None);
    }
}
