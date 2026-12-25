use std::collections::HashMap;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use chrono::{DateTime, FixedOffset};
use desk_protocol::{Session, SessionSnapshot, SessionStatus, Turn, TurnStatus};
use gpui::prelude::*;
use gpui::{Div, Hsla, SharedString, div, px, rgb, rgba};

use crate::icons::{IconName, icon_svg};
use crate::project_home_starters::{
    PROJECT_PROBLEM_SESSION_ROW, ResumeSessionAction, ResumeSessionHint,
};
use crate::theme::{ThemePalette, component_size, radius, space, type_scale};
use crate::ui_components::render_toolbar_icon_button;

const HIDDEN_FILE: &str = "hidden-problems.json";
const HIDDEN_LIMIT: usize = 200;
const UNKNOWN_REASON: &str = "작업이 멈췄어요. 까닭은 이전 대화에서 확인해 주세요.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LastTurnRead {
    session_id: String,
    updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LastTurn {
    Fine,
    Failed {
        turn_id: String,
        code: Option<String>,
    },
    Unreadable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Problem {
    pub key: String,
    pub hint: ResumeSessionHint,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Next {
    Show(Problem),
    Ask(LastTurnRead),
    Nothing,
}

struct Conversation {
    id: String,
    project_id: Option<String>,
    title: String,
    status: SessionStatus,
    updated_at: String,
}

impl Conversation {
    fn moment(&self) -> (Option<DateTime<FixedOffset>>, &str) {
        (
            DateTime::parse_from_rfc3339(&self.updated_at).ok(),
            self.id.as_str(),
        )
    }

    fn read(&self) -> LastTurnRead {
        LastTurnRead {
            session_id: self.id.clone(),
            updated_at: self.updated_at.clone(),
        }
    }

    fn problem(&self, key: String, reason: &str) -> Problem {
        let title = if self.title.trim().is_empty() {
            "이전 문제 대화로 이동".to_string()
        } else {
            self.title.clone()
        };
        Problem {
            key,
            hint: ResumeSessionHint {
                session_id: self.id.clone(),
                title,
                subtitle: reason.to_string(),
            },
        }
    }
}

fn status_mark(status: SessionStatus) -> &'static str {
    match status {
        SessionStatus::Waiting => "waiting",
        SessionStatus::Failed => "failed",
        _ => "",
    }
}

#[derive(Default)]
pub(crate) struct PreviousProblems {
    off: bool,
    file: Option<PathBuf>,
    hidden: Vec<String>,
    conversations: Vec<Conversation>,
    answers: HashMap<String, (String, Option<LastTurn>)>,
}

impl PreviousProblems {
    pub(crate) fn load(home: Option<&Path>) -> Self {
        let file = crate::cloud_targets::resolve_registry_path(home)
            .map(|path| path.with_file_name(HIDDEN_FILE));
        let hidden = file
            .as_deref()
            .and_then(|path| fs::read_to_string(path).ok())
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        Self {
            off: desk_protocol::is_oncall_repro_disabled(),
            file,
            hidden,
            ..Self::default()
        }
    }

    pub(crate) fn remember<'a>(&mut self, sessions: impl Iterator<Item = (&'a Session, String)>) {
        self.conversations = sessions
            .filter(|(session, _)| {
                session.role != "orchestrator"
                    && session
                        .forked_from
                        .as_ref()
                        .and_then(|origin| origin.kind.as_deref())
                        != Some("side_chat")
            })
            .map(|(session, title)| Conversation {
                id: session.id.clone(),
                project_id: session.project_id.clone(),
                title,
                status: session.status,
                updated_at: session.updated_at.clone(),
            })
            .collect();
        let conversations = &self.conversations;
        self.answers.retain(|id, (updated_at, answer)| {
            *answer != Some(LastTurn::Unreadable)
                && conversations
                    .iter()
                    .any(|known| known.id == *id && known.updated_at == *updated_at)
        });
        let before = self.hidden.len();
        self.hidden.retain(|key| match key.split_once('@') {
            Some((id, mark)) => conversations
                .iter()
                .find(|known| known.id == id)
                .is_none_or(|known| status_mark(known.status) == mark),
            None => true,
        });
        if self.hidden.len() != before
            && let Err(err) = self.save()
        {
            eprintln!("could not save the hidden problems: {err}");
        }
    }

    pub(crate) fn forget(&mut self, session_id: &str) {
        self.conversations.retain(|known| known.id != session_id);
    }

    pub(crate) fn set_off(&mut self, off: bool) {
        self.off = off || desk_protocol::is_oncall_repro_disabled();
    }

    pub(crate) fn can_hide(&self) -> bool {
        !self.off
    }

    pub(crate) fn next(&self, project_id: &str, leading_session: Option<&str>) -> Next {
        let mut here: Vec<_> = self
            .conversations
            .iter()
            .filter(|known| {
                known.project_id.as_deref() == Some(project_id)
                    && Some(known.id.as_str()) != leading_session
            })
            .collect();
        here.sort_by(|left, right| right.moment().cmp(&left.moment()));
        let with = |status: SessionStatus| here.iter().filter(move |known| known.status == status);
        if self.off {
            return with(SessionStatus::Failed)
                .chain(with(SessionStatus::Waiting))
                .next()
                .map_or(Next::Nothing, |known| {
                    let reason = format!(
                        "문제 상태 · {}",
                        crate::task_pane::session_status_label(status_mark(known.status))
                    );
                    Next::Show(known.problem(known.id.clone(), &reason))
                });
        }
        let latest = here
            .first()
            .filter(|known| known.status == SessionStatus::Idle);
        for known in with(SessionStatus::Failed)
            .chain(with(SessionStatus::Waiting))
            .chain(latest)
        {
            if let Some(next) = self.check(known) {
                return next;
            }
        }
        Next::Nothing
    }

    fn check(&self, known: &Conversation) -> Option<Next> {
        let marker = format!("{}@{}", known.id, status_mark(known.status));
        if known.status == SessionStatus::Failed && self.hidden.contains(&marker) {
            return None;
        }
        let (key, reason) = if known.status == SessionStatus::Waiting {
            (marker, "확인을 기다리고 있어요")
        } else {
            match self.answers.get(&known.id) {
                None => return Some(Next::Ask(known.read())),
                Some((_, None)) => return Some(Next::Nothing),
                Some((_, Some(LastTurn::Failed { turn_id, code }))) => {
                    (turn_id.clone(), reason_line(code.as_deref()))
                }
                Some(_) if known.status == SessionStatus::Failed => (marker, UNKNOWN_REASON),
                Some(_) => return None,
            }
        };
        (!self.hidden.contains(&key)).then(|| Next::Show(known.problem(key, reason)))
    }

    pub(crate) fn asked(&mut self, read: &LastTurnRead) {
        self.answers
            .insert(read.session_id.clone(), (read.updated_at.clone(), None));
    }

    pub(crate) fn answered(&mut self, read: LastTurnRead, answer: LastTurn) {
        if let Some((updated_at, slot)) = self.answers.get_mut(&read.session_id)
            && *updated_at == read.updated_at
        {
            *slot = Some(answer);
        }
    }

    pub(crate) fn hide(&mut self, key: String) -> std::io::Result<()> {
        if !self.hidden.contains(&key) {
            self.hidden.push(key);
        }
        let extra = self.hidden.len().saturating_sub(HIDDEN_LIMIT);
        self.hidden.drain(..extra);
        self.save()
    }

    fn save(&self) -> std::io::Result<()> {
        let Some(path) = &self.file else {
            return Ok(());
        };
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder)?;
        }
        let draft = path.with_extension(format!("{}.tmp", std::process::id()));
        let mut file = fs::File::create(&draft)?;
        file.write_all(&serde_json::to_vec(&self.hidden)?)?;
        file.sync_all()?;
        fs::rename(&draft, path)
    }
}

impl LastTurnRead {
    pub(crate) fn session_id(&self) -> &str {
        &self.session_id
    }
}

pub(crate) fn last_turn(snapshot: &SessionSnapshot) -> LastTurn {
    let root = snapshot
        .session
        .root_thread_id
        .as_deref()
        .filter(|id| !id.is_empty());
    let order = |turn: &&Turn| {
        (
            turn.row_id,
            DateTime::parse_from_rfc3339(&turn.started_at).ok(),
        )
    };
    let latest = snapshot
        .turns
        .iter()
        .filter(|turn| root.is_none_or(|id| turn.thread_id == id))
        .max_by_key(order);
    match latest {
        Some(turn) if turn.status == TurnStatus::Failed => LastTurn::Failed {
            turn_id: turn.id.clone(),
            code: turn.error.as_ref().and_then(|error| error.code.clone()),
        },
        _ => LastTurn::Fine,
    }
}

fn reason_line(code: Option<&str>) -> &'static str {
    match code.map(str::trim).unwrap_or_default() {
        "auth_required" => "로그인이나 키를 확인해야 해서 작업이 멈췄어요",
        "usage_limit_reached" => "사용 한도에 도달해 작업이 멈췄어요",
        "account_unavailable" => "연결한 계정을 쓸 수 없어 작업이 멈췄어요",
        "context_full" => "대화가 너무 길어져 작업이 멈췄어요",
        "turn_timeout" | "cli_startup_timeout" => "응답이 너무 늦어 작업이 멈췄어요",
        "worktree_missing" | "invalid_session_cwd" => "작업 폴더를 찾지 못해 작업이 멈췄어요",
        "model_not_found" | "unsupported_model" | "model_not_allowed" => {
            "고른 모델을 쓸 수 없어 작업이 멈췄어요"
        }
        _ => UNKNOWN_REASON,
    }
}

pub(crate) fn render_problem_card(
    hint: &ResumeSessionHint,
    palette: &'static ThemePalette,
    on_open: ResumeSessionAction,
    on_hide: Option<ResumeSessionAction>,
) -> Div {
    let opened = hint.session_id.clone();
    let hidden = hint.session_id.clone();
    div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(space::S1U))
        .pr(px(space::S2U))
        .rounded(px(radius::LG))
        .bg(rgb(palette.s1))
        .border_1()
        .border_color(rgba(palette.line2))
        .shadow(palette.lift_1())
        .child(
            div()
                .id(PROJECT_PROBLEM_SESSION_ROW.id)
                .tab_index(PROJECT_PROBLEM_SESSION_ROW.tab_index)
                .focus(|s| s.bg(rgb(palette.s2)))
                .hover(|s| s.bg(rgb(palette.s2)))
                .flex_1()
                .min_w(px(0.))
                .px(px(space::S3_5U))
                .py(px(space::S2_5U))
                .rounded(px(radius::LG))
                .cursor_pointer()
                .flex()
                .items_center()
                .gap(px(space::S2_5U))
                .on_click(move |_, window, cx| on_open(opened.clone(), window, cx))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .flex()
                        .flex_col()
                        .gap(px(space::S0_5U))
                        .child(
                            div()
                                .text_size(px(type_scale::UI))
                                .line_height(px(type_scale::LH_UI))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg))
                                .truncate()
                                .child(SharedString::from(hint.title.clone())),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .line_height(px(type_scale::LH_XS2))
                                .text_color(rgb(palette.fg2))
                                .child(SharedString::from(hint.subtitle.clone())),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap(px(space::S1U))
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(palette.fg2))
                        .child("이전 대화 열기")
                        .child(icon_svg(
                            IconName::ChevronRight,
                            component_size::ICON_SM,
                            Hsla::from(rgb(palette.fg3)),
                        )),
                ),
        )
        .when_some(on_hide, |card, on_hide| {
            card.child(
                render_toolbar_icon_button(
                    "project-problem-hide",
                    IconName::Close,
                    "이 문제 숨기기",
                    palette,
                )
                .on_click(move |_, window, cx| on_hide(hidden.clone(), window, cx)),
            )
        })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const PROJECT: &str = "project";

    fn session(id: &str, status: &str, minute: u32) -> Session {
        serde_json::from_value(json!({
            "id": id, "projectId": PROJECT, "role": "pm", "status": status,
            "updatedAt": format!("2026-12-23T05:{minute:02}:00.123456+00:00"),
        }))
        .expect("session")
    }

    fn problems(sessions: &[Session]) -> PreviousProblems {
        let mut problems = PreviousProblems::default();
        remember(&mut problems, sessions);
        problems
    }

    fn remember(problems: &mut PreviousProblems, sessions: &[Session]) {
        problems.remember(sessions.iter().map(|known| (known, known.id.clone())));
    }

    fn failed(turn_id: &str, code: Option<&str>) -> LastTurn {
        LastTurn::Failed {
            turn_id: turn_id.to_string(),
            code: code.map(str::to_string),
        }
    }

    fn answer(problems: &mut PreviousProblems, id: &str, answer: LastTurn) {
        let Next::Ask(read) = problems.next(PROJECT, None) else {
            panic!("nothing was asked");
        };
        assert_eq!(read.session_id(), id);
        problems.asked(&read);
        assert_eq!(problems.next(PROJECT, None), Next::Nothing);
        problems.answered(read, answer);
    }

    fn shown(problems: &PreviousProblems) -> Option<(String, String)> {
        match problems.next(PROJECT, None) {
            Next::Show(problem) => Some((problem.hint.session_id, problem.hint.subtitle)),
            Next::Ask(read) => panic!("asked again: {read:?}"),
            Next::Nothing => None,
        }
    }

    #[test]
    fn different_failures_read_differently_and_an_unknown_one_stays_general() {
        for (code, words) in [
            (
                Some("auth_required"),
                "로그인이나 키를 확인해야 해서 작업이 멈췄어요",
            ),
            (
                Some("usage_limit_reached"),
                "사용 한도에 도달해 작업이 멈췄어요",
            ),
            (Some("a_new_code"), UNKNOWN_REASON),
            (None, UNKNOWN_REASON),
        ] {
            let mut problems = problems(&[session("one", "idle", 1)]);
            answer(&mut problems, "one", failed("turn", code));
            assert_eq!(shown(&problems), Some(("one".into(), words.into())));
        }
    }

    #[test]
    fn only_the_latest_quiet_conversation_is_read() {
        let mut quiet = problems(&[session("old", "idle", 1), session("new", "idle", 9)]);
        answer(&mut quiet, "new", LastTurn::Fine);
        assert_eq!(shown(&quiet), None);

        let busy = problems(&[session("old", "idle", 1), session("new", "running", 9)]);
        assert_eq!(shown(&busy), None);

        let unknown = problems(&[session("new", "a_new_status", 9)]);
        assert_eq!(shown(&unknown), None);

        let elsewhere = problems(&[session("one", "idle", 1)]);
        assert_eq!(elsewhere.next("another", None), Next::Nothing);
        assert_eq!(elsewhere.next(PROJECT, Some("one")), Next::Nothing);
    }

    #[test]
    fn a_waiting_conversation_and_a_failed_one_without_a_reason_never_show_the_raw_status() {
        let waiting = problems(&[session("one", "waiting", 1)]);
        assert_eq!(
            shown(&waiting),
            Some(("one".into(), "확인을 기다리고 있어요".into()))
        );
        for turn in [LastTurn::Fine, LastTurn::Unreadable] {
            let mut stopped = problems(&[session("one", "failed", 1)]);
            answer(&mut stopped, "one", turn);
            assert_eq!(shown(&stopped), Some(("one".into(), UNKNOWN_REASON.into())));
        }
    }

    #[test]
    fn a_side_chat_neither_covers_nor_becomes_the_earlier_problem() {
        let side: Session = serde_json::from_value(json!({
            "id": "side", "projectId": PROJECT, "role": "agent", "status": "idle",
            "updatedAt": "2026-12-23T05:09:00+00:00",
            "forkedFrom": {"kind": "side_chat", "sessionId": "one"},
        }))
        .expect("side chat");
        let mut problems = problems(&[session("one", "idle", 1), side.clone()]);
        answer(&mut problems, "one", failed("turn", None));
        assert_eq!(
            shown(&problems),
            Some(("one".into(), UNKNOWN_REASON.into()))
        );
        let waiting = Session {
            status: SessionStatus::Waiting,
            ..side
        };
        remember(&mut problems, &[waiting]);
        assert_eq!(shown(&problems), None);
    }

    #[test]
    fn a_hidden_status_problem_survives_a_rename_and_returns_after_it_was_solved() {
        let mut problems = problems(&[session("one", "waiting", 1)]);
        let Next::Show(problem) = problems.next(PROJECT, None) else {
            panic!("no card");
        };
        problems.hide(problem.key).expect("hide");
        remember(&mut problems, &[session("one", "waiting", 2)]);
        assert_eq!(shown(&problems), None);
        remember(&mut problems, &[session("one", "running", 3)]);
        remember(&mut problems, &[session("one", "waiting", 4)]);
        assert!(shown(&problems).is_some());
    }

    #[test]
    fn switched_off_it_only_names_the_status_and_reads_nothing() {
        let mut problems = problems(&[session("old", "waiting", 1), session("new", "failed", 2)]);
        problems.set_off(true);
        assert!(!problems.can_hide());
        assert_eq!(
            shown(&problems),
            Some(("new".into(), "문제 상태 · 오류".into()))
        );
        remember(&mut problems, &[session("one", "idle", 3)]);
        assert_eq!(shown(&problems), None);
    }

    #[test]
    fn a_hidden_problem_stays_hidden_until_another_one_happens() {
        let home = std::env::temp_dir().join(format!("af-hidden-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        let mut first = PreviousProblems::load(Some(&home));
        remember(&mut first, &[session("one", "idle", 1)]);
        answer(&mut first, "one", failed("turn-1", None));
        first.hide("turn-1".to_string()).expect("hide");
        assert_eq!(shown(&first), None);

        let mut again = PreviousProblems::load(Some(&home));
        remember(&mut again, &[session("one", "idle", 2)]);
        answer(&mut again, "one", failed("turn-1", None));
        assert_eq!(shown(&again), None);

        remember(&mut again, &[session("one", "idle", 3)]);
        answer(&mut again, "one", failed("turn-2", None));
        assert_eq!(shown(&again), Some(("one".into(), UNKNOWN_REASON.into())));

        for turn in 0..HIDDEN_LIMIT {
            again.hide(format!("later-{turn}")).expect("hide");
        }
        let kept = PreviousProblems::load(Some(&home)).hidden;
        assert_eq!(kept.len(), HIDDEN_LIMIT);
        assert!(!kept.contains(&"turn-1".to_string()));
        fs::remove_dir_all(&home).expect("clean up");
    }

    #[test]
    fn a_lower_priority_problem_waits_for_an_earlier_read_in_flight() {
        let mut problems = problems(&[
            session("failed-a", "failed", 2),
            session("failed-c", "failed", 1),
            session("waiting-b", "waiting", 3),
        ]);
        let Next::Ask(read) = problems.next(PROJECT, None) else {
            panic!("failed-a was not asked");
        };
        assert_eq!(read.session_id(), "failed-a");
        problems.asked(&read);
        assert_eq!(problems.next(PROJECT, None), Next::Nothing);
        problems.hide("turn-a".to_string()).expect("hide");
        problems.answered(read, failed("turn-a", None));
        answer(&mut problems, "failed-c", failed("turn-c", None));
        problems.hide("turn-c".to_string()).expect("hide");
        assert_eq!(
            shown(&problems),
            Some(("waiting-b".into(), "확인을 기다리고 있어요".into()))
        );
    }

    #[test]
    fn an_unseen_provider_without_login_uses_the_same_plain_words() {
        let unseen = |id: &str, status: &str| -> Session {
            serde_json::from_value(json!({
                "id": id, "projectId": PROJECT, "role": "pm",
                "provider": "my-local-llm", "status": status,
                "updatedAt": "2026-12-23T05:01:00+00:00",
            }))
            .expect("unseen provider session")
        };
        let mut problems_idle = problems(&[unseen("local", "idle")]);
        answer(&mut problems_idle, "local", failed("local-turn", None));
        assert_eq!(
            shown(&problems_idle),
            Some(("local".into(), UNKNOWN_REASON.into()))
        );
        remember(&mut problems_idle, &[unseen("local", "waiting")]);
        assert_eq!(
            shown(&problems_idle),
            Some(("local".into(), "확인을 기다리고 있어요".into()))
        );
        let mut failed_local = problems(&[unseen("local", "failed")]);
        answer(&mut failed_local, "local", LastTurn::Fine);
        assert_eq!(
            shown(&failed_local),
            Some(("local".into(), UNKNOWN_REASON.into()))
        );
    }

    #[test]
    fn a_failed_read_is_tried_again_and_a_late_answer_is_dropped() {
        let mut problems = problems(&[session("one", "idle", 1)]);
        answer(&mut problems, "one", LastTurn::Unreadable);
        assert_eq!(shown(&problems), None);
        remember(&mut problems, &[session("one", "idle", 1)]);
        let Next::Ask(late) = problems.next(PROJECT, None) else {
            panic!("the read was not tried again");
        };
        problems.asked(&late);
        remember(&mut problems, &[session("one", "idle", 2)]);
        answer(&mut problems, "one", LastTurn::Fine);
        problems.answered(late, failed("turn", None));
        assert_eq!(shown(&problems), None);
    }

    #[test]
    fn the_last_turn_of_the_main_thread_decides() {
        let turn = |id: &str, thread: &str, status: &str, minute: u32| {
            json!({
                "id": id, "threadId": thread, "sessionId": "one", "status": status,
                "startedAt": format!("2026-12-23T05:{minute:02}:00+00:00"),
                "error": {"code": "auth_required", "message": "raw text"},
            })
        };
        let read = |turns: Vec<serde_json::Value>| {
            let snapshot = serde_json::from_value(json!({
                "seq": 1,
                "session": {"id": "one", "status": "idle", "rootThreadId": "main"},
                "turns": turns,
            }))
            .expect("snapshot");
            last_turn(&snapshot)
        };
        assert_eq!(
            read(vec![
                turn("new", "main", "failed", 5),
                turn("old", "main", "completed", 1),
                turn("side", "helper", "completed", 9),
            ]),
            failed("new", Some("auth_required"))
        );
        for status in ["completed", "running", "interrupted", "a_new_status"] {
            assert_eq!(read(vec![turn("new", "main", status, 5)]), LastTurn::Fine);
        }
        assert_eq!(read(Vec::new()), LastTurn::Fine);
    }
}
