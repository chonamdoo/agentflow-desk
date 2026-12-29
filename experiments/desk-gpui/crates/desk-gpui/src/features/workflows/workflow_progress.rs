use crate::theme::dim;
use std::sync::Arc;

use desk_protocol::{
    AfAttachBlocked, AfAttachState, AfCard, AfProjectState, AfRun, FactoryAutonomyMode,
    FactoryProjectState, FactorySettings, Project, SelfImprovementSettings, Session, Snapshot,
    find_card_attach_blocked, find_run_attach_blocked, format_attach_blocked_reason,
};
use gpui::{App, ClickEvent, Div, FontWeight, Window, div, prelude::*, px, relative, rgb, rgba};

use crate::theme::{
    StatusBadgeSpec, StatusTone, ThemePalette, badge_for_card_state, space, status_badge,
    type_scale,
};

#[derive(Default)]
pub(crate) struct WorkflowRecords {
    sessions: Vec<Session>,
    projects: Vec<Project>,
    boards: Vec<AfProjectState>,
    attach: Option<AfAttachState>,
}

impl From<Snapshot> for WorkflowRecords {
    fn from(mut snap: Snapshot) -> Self {
        snap.sessions.retain(|s| {
            s.archived_at.is_none() && s.af_run.as_deref().is_some_and(|r| !r.trim().is_empty())
        });
        let valid_af = snap.af.filter(|af| af.state_root_mismatch != Some(true));
        let (boards, attach) = match valid_af {
            Some(af) => (af.projects, af.attach),
            None => (Vec::new(), None),
        };
        Self {
            sessions: snap.sessions,
            projects: snap.projects,
            boards,
            attach,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct WorkflowScope {
    session: String,
    pub(crate) project: String,
    run: String,
}

#[derive(Default)]
pub(crate) enum WorkflowDrawer {
    #[default]
    Closed,
    Open(Arc<WorkflowScope>, FactoryObservation),
    SessionFlow(String),
    SessionArtifacts(String),
    Unavailable(Option<String>),
}

impl WorkflowDrawer {
    pub(crate) fn is_open(&self) -> bool {
        matches!(
            self,
            Self::Open(..) | Self::SessionFlow(_) | Self::SessionArtifacts(_)
        )
    }

    pub(crate) fn is_session_flow_open_for(
        &self,
        is_workflow_chat: bool,
        active_session_id: Option<&str>,
    ) -> bool {
        is_workflow_chat
            && matches!(
                self,
                Self::SessionFlow(sid) if active_session_id == Some(sid.as_str())
            )
    }

    pub(crate) fn is_session_artifacts_open_for(
        &self,
        is_workflow_chat: bool,
        active_session_id: Option<&str>,
    ) -> bool {
        is_workflow_chat
            && matches!(
                self,
                Self::SessionArtifacts(sid) if active_session_id == Some(sid.as_str())
            )
    }

    pub(crate) fn is_open_for_chat(
        &self,
        is_workflow_chat: bool,
        active_session_id: Option<&str>,
        selected_workflow_matches: bool,
    ) -> bool {
        (is_workflow_chat && matches!(self, Self::Open(..)) && selected_workflow_matches)
            || self.is_session_flow_open_for(is_workflow_chat, active_session_id)
            || self.is_session_artifacts_open_for(is_workflow_chat, active_session_id)
    }

    pub(crate) fn reset_for_session_transition(&mut self) {
        *self = Self::Closed;
    }

    pub(crate) fn accept_factory(
        &mut self,
        request: &Arc<WorkflowScope>,
        observation: FactoryObservation,
    ) -> bool {
        let Self::Open(current, result) = self else {
            return false;
        };
        if !Arc::ptr_eq(current, request) {
            return false;
        }
        *result = observation;
        true
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ObservedItem {
    pub(crate) id: String,
    pub(crate) stage: String,
    pub(crate) reason: Option<String>,
}

pub(crate) enum FactoryObservation {
    Loading,
    Unavailable,
    Observed {
        in_run: Vec<ObservedItem>,
        session_history_count: usize,
    },
}

impl FactoryObservation {
    pub(crate) fn from_project(state: FactoryProjectState, scope: &WorkflowScope) -> Self {
        if state.project_id != scope.project {
            return Self::Unavailable;
        }
        let mut session_history_count = 0;
        let linked = state
            .items
            .into_iter()
            .filter_map(|mut record| {
                let belongs = record
                    .item
                    .get("projectId")
                    .is_none_or(|p| p.as_str() == Some(scope.project.as_str()));
                let participant = ["builderSessionId", "reviewerSessionId"].iter().any(|key| {
                    record.item.get(*key).and_then(|v| v.as_str()) == Some(scope.session.as_str())
                });
                if !belongs || !participant {
                    return None;
                }
                match record.item.get("af_run").and_then(|v| v.as_str()) {
                    Some(id) if id == scope.run => {}
                    Some(_) => return None,
                    None => {
                        session_history_count += 1;
                        return None;
                    }
                }
                let reason = record.item.get_mut("reason").and_then(|v| match v.take() {
                    serde_json::Value::String(s) if !s.trim().is_empty() => Some(s),
                    _ => None,
                });
                Some(ObservedItem {
                    id: record.id,
                    stage: record.stage,
                    reason,
                })
            })
            .collect();
        Self::Observed {
            in_run: linked,
            session_history_count,
        }
    }
}

pub(crate) struct WorkflowProgress<'a> {
    session: &'a Session,
    project: &'a Project,
    run_id: &'a str,
    run: Option<&'a AfRun>,
    card: Option<&'a AfCard>,
    attach_blocked: Option<&'a AfAttachBlocked>,
}

impl WorkflowRecords {
    pub(crate) fn has_project(&self, pid: &str) -> bool {
        self.projects
            .iter()
            .any(|p| p.id == pid && p.archived_at.is_none())
    }
    pub(crate) fn project_mode(&self, pid: &str) -> Option<&str> {
        self.projects
            .iter()
            .find(|p| p.id == pid && p.archived_at.is_none())
            .map(|p| p.autonomy_mode.as_str())
            .filter(|mode| !mode.is_empty())
    }
    pub(crate) fn project_factory_limits(&self, pid: &str) -> Option<&serde_json::Value> {
        self.projects
            .iter()
            .find(|p| p.id == pid && p.archived_at.is_none())
            .and_then(|p| p.factory_limits.as_ref())
    }
    pub(crate) fn for_conversation(
        &self,
        sid: &str,
        selected_project: Option<&str>,
    ) -> Option<WorkflowProgress<'_>> {
        let session = self.sessions.iter().find(|s| s.id == sid)?;
        let pid = session.project_id.as_deref()?;
        if selected_project.is_some_and(|p| p != pid) {
            return None;
        }
        let project = self
            .projects
            .iter()
            .find(|p| p.id == pid && p.archived_at.is_none())?;
        let run_id = session.af_run.as_deref()?;
        let board = self.boards.iter().find(|b| b.id == pid).or_else(|| {
            if project.path.is_empty()
                || self
                    .projects
                    .iter()
                    .any(|p| p.id != pid && p.path == project.path)
            {
                return None;
            }
            let mut matches = self.boards.iter().filter(|b| b.path == project.path);
            let b = matches.next()?;
            (matches.next().is_none() && !self.projects.iter().any(|p| p.id == b.id)).then_some(b)
        })?;
        if board.state_root_mismatch == Some(true) {
            return None;
        }
        let in_board = |owner: Option<&str>| owner.is_none_or(|id| id == board.id);
        let run = board
            .runs
            .iter()
            .find(|r| r.run == run_id && in_board(r.project.as_deref()));
        let card = board
            .cards
            .iter()
            .find(|c| c.run.as_deref() == Some(run_id) && in_board(c.project.as_deref()));
        let attach_blocked = card
            .and_then(|c| {
                find_card_attach_blocked(
                    self.attach.as_ref(),
                    &board.id,
                    &c.key,
                    c.origin.as_deref(),
                )
            })
            .or_else(|| find_run_attach_blocked(self.attach.as_ref(), &board.id, run_id));
        (run.is_some() || card.is_some()).then_some(WorkflowProgress {
            session,
            project,
            run_id,
            run,
            card,
            attach_blocked,
        })
    }
}

impl WorkflowProgress<'_> {
    pub(crate) fn pin(&self) -> WorkflowScope {
        WorkflowScope {
            session: self.session.id.clone(),
            project: self.project.id.clone(),
            run: self.run_id.to_owned(),
        }
    }

    pub(crate) fn matches(&self, pin: &WorkflowScope) -> bool {
        pin.session == self.session.id && pin.project == self.project.id && pin.run == self.run_id
    }

    fn state(&self) -> &str {
        self.run
            .map(|r| r.card_state.as_str())
            .or_else(|| self.card.map(|c| c.card_state.as_str()))
            .unwrap_or_default()
    }

    fn badge(&self) -> StatusBadgeSpec {
        let badge = badge_for_card_state(self.state());
        if badge.glyph == "•" && !self.state().eq_ignore_ascii_case("idle") {
            StatusBadgeSpec {
                glyph: "•",
                label: "상태 확인 필요",
                tone: StatusTone::Idle,
            }
        } else {
            badge
        }
    }

    fn wait_reason(&self) -> Option<&str> {
        let run = self.run?;
        let meaningful = |s: &&str| !s.trim().is_empty() && !s.eq_ignore_ascii_case("none");
        run.waiting_on.as_deref().filter(meaningful).or_else(|| {
            run.waiting
                .as_ref()
                .map(|w| w.kind.as_str())
                .filter(meaningful)
        })
    }
}

pub(crate) fn factory_setting(settings: Option<&FactorySettings>) -> &'static str {
    match settings {
        None => "설정 미확인",
        Some(s) if s.enabled && s.kill_switch => "정지됨",
        Some(s) if s.enabled => "설정 켜짐",
        Some(_) => "설정 꺼짐",
    }
}

pub(crate) fn factory_setting_tone(settings: Option<&FactorySettings>) -> StatusTone {
    match settings {
        Some(s) if s.enabled && s.kill_switch => StatusTone::Failed,
        Some(s) if s.enabled => StatusTone::Done,
        _ => StatusTone::Idle,
    }
}

pub(crate) fn factory_mode_label(raw: &str) -> &'static str {
    FactoryAutonomyMode::parse(raw)
        .map(FactoryAutonomyMode::label_ko)
        .unwrap_or("설정 미확인")
}

pub(crate) fn self_improvement_setting(settings: Option<&SelfImprovementSettings>) -> &'static str {
    crate::ui_components::self_improvement::self_improvement_setting_label(settings)
}

pub(crate) fn summary(
    progress: &WorkflowProgress<'_>,
    palette: &'static ThemePalette,
    inspect: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<Div> {
    div()
        .id("conversation-workflow-summary")
        .w_full()
        .flex_shrink_0()
        .flex()
        .items_center()
        .px(px(space::S3U))
        .py(px(space::S1U))
        .gap(px(space::S2U))
        .bg(rgb(palette.surface_card))
        .border_b_1()
        .border_color(rgba(palette.border_subtle))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(palette.surface_elevated)))
        .on_click(inspect)
        .child(status_badge(palette, progress.badge()))
        .child(
            div()
                .min_w_0()
                .flex_1()
                .truncate()
                .text_size(px(type_scale::UI))
                .text_color(rgb(palette.text_primary))
                .child(
                    progress
                        .wait_reason()
                        .or_else(|| {
                            progress
                                .run
                                .and_then(|r| r.attempt.as_ref())
                                .map(|a| a.task.as_str())
                        })
                        .or_else(|| progress.card.and_then(|c| c.title.as_deref()))
                        .filter(|label| !label.trim().is_empty())
                        .unwrap_or("연결된 작업")
                        .to_owned(),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.text_secondary))
                .child("진행 보기"),
        )
}

pub(crate) fn detail(
    progress: &WorkflowProgress<'_>,
    settings: Option<&FactorySettings>,
    self_improvement: Option<&SelfImprovementSettings>,
    stop: crate::ui_components::factory_stop::StopState,
    factory: &FactoryObservation,
    palette: &'static ThemePalette,
    close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    let row = |label: &'static str, value: String| {
        div()
            .w_full()
            .min_w_0()
            .flex_1()
            .mb(px(space::S2U))
            .child(
                div()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.text_tertiary))
                    .child(label),
            )
            .child(
                div()
                    .text_size(px(type_scale::UI))
                    .text_color(rgb(palette.text_primary))
                    .child(value),
            )
    };
    let mut facts = div()
        .p(px(space::S3U))
        .child(row("프로젝트", progress.project.name.clone()))
        .child(row("실행", progress.run_id.to_owned()));
    if let Some(title) = progress.card.and_then(|c| c.title.as_deref()) {
        facts = facts.child(row("작업", title.to_owned()));
    }
    facts = facts.child(row("작업 상태", progress.state().to_owned()));
    if let Some(attempt) = progress.run.and_then(|r| r.attempt.as_ref()) {
        facts = facts.child(row(
            "현재 단계",
            format!("{} ({}번째 시도)", attempt.task, attempt.n),
        ));
    }
    if let Some(reason) = progress.wait_reason() {
        facts = facts.child(row("대기 사유", reason.to_owned()));
    }
    if let Some(refused) = progress
        .card
        .and_then(|c| c.refused.as_deref())
        .filter(|r| !r.is_empty())
    {
        facts = facts.child(row("거절 사유", refused.to_owned()));
    }
    if let Some(blocked) = progress.attach_blocked {
        facts = facts.child(row(
            "붙이기 차단 사유",
            format_attach_blocked_reason(blocked),
        ));
    }
    if let Some(verb) = progress
        .run
        .and_then(|r| r.lock.as_ref())
        .filter(|lock| lock.held)
        .and_then(|l| l.verb.as_deref())
    {
        facts = facts.child(row("실행 중인 명령", verb.to_owned()));
    }
    match factory {
        FactoryObservation::Observed {
            in_run,
            session_history_count,
        } => {
            if in_run.is_empty() {
                facts = facts.child(row(
                    "현재 실행의 팩토리 항목",
                    "확인된 항목 없음".to_owned(),
                ));
            }
            for item in in_run {
                facts = facts.child(row(
                    "현재 실행의 팩토리 항목",
                    format!("{}: {}", item.id, item.stage),
                ));
                if let Some(reason) = &item.reason {
                    facts = facts.child(row("팩토리 항목 사유", reason.clone()));
                }
            }
            if *session_history_count > 0 {
                facts = facts.child(row(
                    "대화 이력 · 실행 미확인",
                    format!("팩토리 항목 {session_history_count}개"),
                ));
            }
        }
        FactoryObservation::Loading => {
            facts = facts.child(row("현재 실행의 팩토리 항목", "확인 중".to_owned()));
        }
        FactoryObservation::Unavailable => {
            facts = facts.child(row(
                "현재 실행의 팩토리 항목",
                "기록을 확인할 수 없음".to_owned(),
            ));
        }
    }
    let mode = factory_mode_label(progress.project.autonomy_mode.as_str());
    facts = facts
        .child(row("프로젝트 실행 방식 설정", mode.to_owned()))
        .child(row(
            "전체 팩토리 설정",
            factory_setting(settings).to_owned(),
        ))
        .child(row(
            "자기 개선 설정",
            self_improvement_setting(self_improvement).to_owned(),
        ))
        .child(row("자동 작업 정지 설정", stop.label().to_owned()));
    div()
        .size_full()
        .min_h_0()
        .min_w_0()
        .flex_1()
        .flex()
        .flex_col()
        .bg(rgb(palette.surface_card))
        .border_1()
        .border_color(rgba(palette.border_subtle))
        .child(
            div()
                .flex_shrink_0()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .px(px(space::S3U))
                .py(px(space::S2U))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .text_size(px(type_scale::UI))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.text_primary))
                        .child("작업 진행 진단"),
                )
                .child(
                    div()
                        .id("close-workflow-progress")
                        .flex_shrink_0()
                        .cursor_pointer()
                        .px(px(space::S2U))
                        .text_size(px(type_scale::UI))
                        .text_color(rgb(palette.text_secondary))
                        .on_click(close)
                        .child("닫기"),
                ),
        )
        .child(
            div()
                .id("workflow-progress-facts")
                .min_h_0()
                .flex_1()
                .overflow_y_scroll()
                .child(facts),
        )
}

pub(crate) fn with_drawer(center: Div, panel: Div, available_width: f32) -> Div {
    let compact = available_width < 760.0;
    div()
        .flex_1()
        .w_full()
        .min_h_0()
        .flex()
        .overflow_hidden()
        .when(compact, |el| el.flex_col())
        .child(center)
        .child(
            div()
                .min_h_0()
                .flex_shrink_0()
                .overflow_hidden()
                .when(compact, |el| el.w_full().h(relative(0.38)))
                .when(!compact, |el| el.w(px(dim::legacy::D288)).h_full())
                .child(panel),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn records() -> WorkflowRecords {
        let snap: Snapshot = serde_json::from_value(json!({"seq":3,"runner":{"state":"connected"},
            "projects":[{"id":"p","path":"/p","name":"프로젝트"},{"id":"q","path":"/q","name":"다른 프로젝트"}],
            "sessions":[{"id":"s","projectId":"p","afRun":"r","status":"completed"},{"id":"t","projectId":"q","afRun":"r","status":"running"},{"id":"unbound","projectId":"p","status":"running"}],
            "af":{"projects":[{"id":"p","path":"/p","runs":[{"run":"r","card_state":"BLOCKED","waiting_on":"human_approval","attempt":{"task":"review","n":2}}]}],
            "runs":[{"run":"r","project":"q","card_state":"MERGED"}]}})).unwrap();
        snap.into()
    }

    #[test]
    fn workflow_progress_factory_records_require_project_and_current_session() {
        let pin = records().for_conversation("s", Some("p")).unwrap().pin();
        let mut state: FactoryProjectState = serde_json::from_value(json!({"projectId":"q","items":[
            {"id":"related","stage":"reviewing","item":{"af_run":"r","reviewerSessionId":"s","reason":"awaiting review"}},
            {"id":"history","stage":"merged","item":{"builderSessionId":"s"}},
            {"id":"old","stage":"failed","item":{"af_run":"old","builderSessionId":"s"}},
            {"id":"wrong-project","stage":"merged","item":{"projectId":"q","builderSessionId":"s"}},
            {"id":"unrelated","stage":"merged","item":{"builderSessionId":"someone","sessionIds":["s"]}}]})).unwrap();
        assert!(matches!(
            FactoryObservation::from_project(state.clone(), &pin),
            FactoryObservation::Unavailable
        ));
        state.project_id = "p".into();
        assert!(matches!(FactoryObservation::from_project(state, &pin),
        FactoryObservation::Observed {in_run, session_history_count: 1} if in_run == [ObservedItem {
            id: "related".into(), stage: "reviewing".into(), reason: Some("awaiting review".into())
        }]));
    }

    #[test]
    fn workflow_progress_missing_project_mode_is_not_assisted() {
        let mut records = records();
        assert_eq!(records.project_mode("p"), None);
        records.projects[0].autonomy_mode = "assisted".into();
        assert_eq!(records.project_mode("p"), Some("assisted"));
    }

    #[test]
    fn workflow_progress_requires_scoped_observation_not_session_completion() {
        let records = records();
        let progress = records.for_conversation("s", Some("p")).unwrap();
        assert_eq!(progress.badge().label, "막힘");
        assert_eq!(progress.wait_reason(), Some("human_approval"));
        assert!(records.for_conversation("s", Some("q")).is_none());
        assert!(records.for_conversation("t", Some("q")).is_none());
        assert!(records.for_conversation("unbound", None).is_none());
        assert!(records.for_conversation("absent", None).is_none());
    }

    #[test]
    fn workflow_progress_late_read_cannot_replace_reopened_run() {
        let records = records();
        let progress = records.for_conversation("s", None).unwrap();
        let old = Arc::new(progress.pin());
        let new = Arc::new(progress.pin());
        let mut drawer = WorkflowDrawer::Open(Arc::clone(&new), FactoryObservation::Loading);
        assert!(!drawer.accept_factory(&old, FactoryObservation::Unavailable));
        assert!(drawer.accept_factory(&new, FactoryObservation::Unavailable));
        drawer = WorkflowDrawer::Closed;
        assert!(!drawer.accept_factory(&new, FactoryObservation::Unavailable));
    }

    #[test]
    fn workflow_progress_rejects_stale_run_and_conflicting_board_owner() {
        let mut records = records();
        let old = records.for_conversation("s", None).unwrap().pin();
        records.sessions[0].af_run = Some("new".into());
        assert!(records.for_conversation("s", None).is_none());
        records.boards[0].runs[0].run = "new".into();
        assert!(!records.for_conversation("s", None).unwrap().matches(&old));
        records.boards[0].runs[0].project = Some("q".into());
        assert!(records.for_conversation("s", None).is_none());
    }

    #[test]
    fn factory_settings_badge_tone_and_mode_labels_match_contract() {
        assert_eq!(factory_setting(None), "설정 미확인");
        assert_eq!(factory_setting_tone(None), StatusTone::Idle);

        let off = FactorySettings {
            enabled: false,
            kill_switch: false,
            ..Default::default()
        };
        assert_eq!(factory_setting(Some(&off)), "설정 꺼짐");
        assert_eq!(factory_setting_tone(Some(&off)), StatusTone::Idle);

        let on = FactorySettings {
            enabled: true,
            kill_switch: false,
            ..Default::default()
        };
        assert_eq!(factory_setting(Some(&on)), "설정 켜짐");
        assert_eq!(factory_setting_tone(Some(&on)), StatusTone::Done);

        let stopped = FactorySettings {
            enabled: true,
            kill_switch: true,
            ..Default::default()
        };
        assert_eq!(factory_setting(Some(&stopped)), "정지됨");
        assert_eq!(factory_setting_tone(Some(&stopped)), StatusTone::Failed);

        assert_eq!(factory_mode_label("manual"), "수동");
        assert_eq!(factory_mode_label("assisted"), "보조");
        assert_eq!(factory_mode_label("software_factory"), "소프트웨어 팩토리");
        assert_eq!(factory_mode_label("dark_factory"), "다크 팩토리");
        assert_eq!(factory_mode_label("supervised"), "설정 미확인");
    }

    #[test]
    fn attach_workflow_records_surfaces_card_blocked_reason() {
        let snap: Snapshot = serde_json::from_value(json!({
            "seq": 4,
            "runner": { "state": "connected" },
            "projects": [{ "id": "p", "path": "/p", "name": "프로젝트" }],
            "sessions": [{ "id": "s", "projectId": "p", "afRun": "r", "status": "running" }],
            "af": {
                "projects": [{
                    "id": "p",
                    "path": "/p",
                    "cards": [{ "key": "card:42", "origin": "card:42", "run": "r", "card_state": "IDLE" }],
                    "runs": [{ "run": "r", "card_state": "IDLE" }]
                }],
                "attach": {
                    "running": true,
                    "host_id": "h1",
                    "reason": null,
                    "active_runs": [],
                    "blocked": [{
                        "project": "p",
                        "card": "card:42",
                        "run": "r",
                        "code": "stalled",
                        "until": null,
                        "count": 5,
                        "inbox_id": "af:p:card:42:attach_stalled"
                    }]
                }
            }
        }))
        .unwrap();
        let records: WorkflowRecords = snap.into();
        let progress = records.for_conversation("s", Some("p")).unwrap();
        let blocked = progress.attach_blocked.expect("attach blocked present");
        assert_eq!(blocked.code, "stalled");
        assert_eq!(
            format_attach_blocked_reason(blocked),
            "진전 없는 턴이 이어져 연결이 멈췄습니다 · 5턴"
        );
    }

    #[test]
    fn workflow_drawer_gates_session_details_on_chat_and_clears_on_session_transition() {
        let mut flow = WorkflowDrawer::SessionFlow("s1".to_string());
        assert!(flow.is_session_flow_open_for(true, Some("s1")));
        assert!(!flow.is_session_artifacts_open_for(true, Some("s1")));
        assert!(flow.is_open_for_chat(true, Some("s1"), false));
        assert!(!flow.is_session_flow_open_for(false, Some("s1")));
        assert!(!flow.is_open_for_chat(false, Some("s1"), false));
        assert!(!flow.is_session_flow_open_for(true, Some("s2")));
        assert!(!flow.is_open_for_chat(true, Some("s2"), false));
        flow.reset_for_session_transition();
        assert!(!flow.is_open());
        assert!(!flow.is_open_for_chat(true, Some("s1"), false));

        let mut artifacts = WorkflowDrawer::SessionArtifacts("s1".to_string());
        assert!(artifacts.is_session_artifacts_open_for(true, Some("s1")));
        assert!(!artifacts.is_session_flow_open_for(true, Some("s1")));
        assert!(artifacts.is_open_for_chat(true, Some("s1"), false));
        assert!(!artifacts.is_session_artifacts_open_for(false, Some("s1")));
        assert!(!artifacts.is_open_for_chat(false, Some("s1"), false));
        assert!(!artifacts.is_session_artifacts_open_for(true, None));
        artifacts.reset_for_session_transition();
        assert!(!artifacts.is_open());
        assert!(!artifacts.is_open_for_chat(true, Some("s1"), false));

        let pin = Arc::new(WorkflowScope {
            session: "s1".to_string(),
            project: "p1".to_string(),
            run: "r1".to_string(),
        });
        let open = WorkflowDrawer::Open(pin, FactoryObservation::Unavailable);
        assert!(open.is_open_for_chat(true, Some("s1"), true));
        assert!(!open.is_open_for_chat(true, Some("s1"), false));
        assert!(!open.is_open_for_chat(false, Some("s1"), true));
    }
}
