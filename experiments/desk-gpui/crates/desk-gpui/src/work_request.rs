use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use desk_protocol::{ApprovalDecider, ApprovalDecision, RuntimeResponse};
use gpui::{Image, ImageFormat};
use serde_json::Value;

use crate::work_board::{WorkBoard, text};

pub const WORK_REQUEST_PREFIX: &str = "wreq-";
const PREVIEW_FOLDER: &str = "agentflow-work-preview";
const MAX_SVG_SIDE: f32 = 2048.0;
const PREVIEW_POLICY: &str =
    "default-src 'none'; style-src 'unsafe-inline'; img-src data:; font-src data:; media-src data:";

pub fn is_work_request_id(id: &str) -> bool {
    id.starts_with(WORK_REQUEST_PREFIX)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DraftFormat {
    Markdown,
    Html,
    Svg,
}

impl DraftFormat {
    fn from_wire(raw: Option<&str>) -> Self {
        match raw {
            Some("html") => Self::Html,
            Some("svg") => Self::Svg,
            _ => Self::Markdown,
        }
    }

    pub fn opens_in_browser(self) -> bool {
        matches!(self, Self::Html | Self::Svg)
    }
}

#[derive(Debug, Clone)]
pub struct WorkDraft {
    pub id: String,
    pub title: String,
    pub format: DraftFormat,
    pub content: String,
    pub image: Option<Arc<Image>>,
}

fn svg_side(value: &str) -> Option<f32> {
    value
        .trim()
        .trim_end_matches("px")
        .parse::<f32>()
        .ok()
        .filter(|side| side.is_finite())
}

fn svg_attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    tag.match_indices(name).find_map(|(at, _)| {
        if !tag[..at].ends_with(char::is_whitespace) {
            return None;
        }
        let rest = tag[at + name.len()..].trim_start().strip_prefix('=')?;
        let rest = rest.trim_start();
        let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        rest[1..].split(quote).next()
    })
}

fn svg_fits_in_the_card(content: &str) -> bool {
    let Some(tag) = content
        .find("<svg")
        .and_then(|start| content[start..].split('>').next())
    else {
        return false;
    };
    let view_box: Vec<f32> = svg_attribute(tag, "viewBox")
        .map(|raw| {
            raw.split([' ', ','])
                .filter_map(svg_side)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let side = |name: &str, from_box: usize| match svg_attribute(tag, name) {
        Some(raw) if !raw.trim().ends_with('%') => svg_side(raw),
        _ => view_box.get(from_box).copied(),
    };
    [side("width", 2), side("height", 3)]
        .into_iter()
        .all(|side| side.is_some_and(|side| (1.0..=MAX_SVG_SIDE).contains(&side)))
}

impl WorkDraft {
    fn from_wire(value: &Value) -> Option<Self> {
        let format = DraftFormat::from_wire(value.get("format").and_then(Value::as_str));
        let content = value.get("content")?.as_str()?.to_string();
        let image = (format == DraftFormat::Svg && svg_fits_in_the_card(&content)).then(|| {
            Arc::new(Image::from_bytes(
                ImageFormat::Svg,
                content.clone().into_bytes(),
            ))
        });
        Some(Self {
            id: text(value, "id").unwrap_or_default(),
            title: text(value, "title").unwrap_or_default(),
            format,
            content,
            image,
        })
    }

    pub fn browser_page(&self) -> String {
        let escape = |raw: &str| {
            raw.replace('&', "&amp;")
                .replace('"', "&quot;")
                .replace('<', "&lt;")
        };
        format!(
            "<!doctype html><html lang=\"ko\"><meta charset=\"utf-8\">\
             <meta http-equiv=\"Content-Security-Policy\" content=\"{PREVIEW_POLICY}\">\
             <title>{}</title>\
             <style>html,body{{margin:0;height:100%}}iframe{{border:0;width:100%;height:100%}}</style>\
             <iframe sandbox=\"\" srcdoc=\"{}\"></iframe></html>",
            escape(&self.title),
            escape(&self.content),
        )
    }

    pub fn write_browser_page(&self, request_id: &str) -> std::io::Result<PathBuf> {
        let folder = std::env::temp_dir().join(PREVIEW_FOLDER);
        std::fs::create_dir_all(&folder)?;
        let name: String = format!("{request_id}-{}", self.id)
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .take(120)
            .collect();
        let path = folder.join(format!("{name}.html"));
        std::fs::write(&path, self.browser_page())?;
        Ok(path)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkSend {
    pub account: String,
    pub recipients: Vec<String>,
    pub subject: Option<String>,
    pub body: String,
}

impl WorkSend {
    fn from_wire(value: &Value) -> Option<Self> {
        Some(Self {
            account: text(value, "accountLabel").or_else(|| text(value, "kind"))?,
            recipients: value
                .get("recipients")?
                .as_array()?
                .iter()
                .filter_map(|entry| entry.as_str().map(str::to_string))
                .collect(),
            subject: text(value, "subject"),
            body: value.get("body")?.as_str()?.to_string(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkOption {
    pub id: String,
    pub title: String,
}

#[derive(Debug, Clone)]
pub enum WorkRequestContent {
    Choice(Vec<WorkDraft>),
    Approval(WorkDraft),
    Question(Vec<WorkOption>),
    Send(WorkSend),
    SendCheck(WorkSend, Vec<WorkOption>),
}

#[derive(Debug, Clone)]
pub struct WorkRequest {
    pub id: String,
    pub session_id: String,
    pub task_title: String,
    pub title: String,
    pub note: Option<String>,
    pub content: WorkRequestContent,
}

impl WorkRequest {
    pub fn from_wire(value: &Value) -> Option<Self> {
        let request = value.get("request").filter(|request| request.is_object())?;
        let content = request.get("content")?;
        let options: Vec<WorkOption> = request
            .get("options")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|option| {
                Some(WorkOption {
                    id: text(option, "id")?,
                    title: text(option, "title")?,
                })
            })
            .collect();
        let (note, content) = match request.get("type")?.as_str()? {
            "result" => {
                let drafts = content.get("options").and_then(Value::as_array);
                (
                    text(content, "summary"),
                    match drafts {
                        Some(drafts) => WorkRequestContent::Choice(
                            drafts.iter().filter_map(WorkDraft::from_wire).collect(),
                        ),
                        None => WorkRequestContent::Approval(WorkDraft::from_wire(content)?),
                    },
                )
            }
            "question" => (
                text(content, "context"),
                WorkRequestContent::Question(options),
            ),
            "send" => (
                None,
                WorkRequestContent::Send(WorkSend::from_wire(content)?),
            ),
            "send_check" => (
                None,
                WorkRequestContent::SendCheck(WorkSend::from_wire(content)?, options),
            ),
            _ => return None,
        };
        Some(Self {
            id: text(request, "id")?,
            session_id: text(request, "sessionId")?,
            task_title: value
                .get("task")
                .and_then(|task| text(task, "title"))
                .unwrap_or_default(),
            title: text(request, "title")?,
            note,
            content,
        })
    }

    pub fn needs_typing_first(&self) -> bool {
        matches!(&self.content, WorkRequestContent::Question(options) if options.is_empty())
    }

    pub fn typed_answer(&self, typed: String) -> Option<WorkAnswer> {
        match self.content {
            WorkRequestContent::Choice(_) => Some(WorkAnswer::Feedback(typed)),
            WorkRequestContent::Approval(_) | WorkRequestContent::Send(_) => {
                Some(WorkAnswer::Deny(Some(typed)))
            }
            WorkRequestContent::Question(_) => Some(WorkAnswer::Reply(typed)),
            WorkRequestContent::SendCheck(..) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkAnswer {
    Pick(String),
    Feedback(String),
    Reply(String),
    Allow,
    Deny(Option<String>),
}

impl WorkAnswer {
    pub fn into_response(self) -> RuntimeResponse {
        let answer = |key: &str, value: String| RuntimeResponse::Answer {
            answers: [(key.to_string(), vec![value])].into(),
        };
        let decide = |decision, message| RuntimeResponse::Approval {
            decision,
            message,
            decided_by: Some(ApprovalDecider::User),
        };
        match self {
            Self::Pick(id) => answer("choice", id),
            Self::Feedback(typed) => answer("feedback", typed),
            Self::Reply(typed) => answer("answer", typed),
            Self::Allow => decide(ApprovalDecision::AllowOnce, None),
            Self::Deny(message) => decide(ApprovalDecision::Deny, message),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkRequestLoad {
    pub owner: String,
    pub task_id: String,
    pub request_id: String,
}

#[derive(Debug, Clone)]
pub enum WorkRequestBody {
    Loading,
    Ready(Arc<WorkRequest>),
    Failed(String),
}

#[derive(Debug, Clone)]
pub struct WorkRequestCard {
    load: WorkRequestLoad,
    pub session_id: Option<String>,
    pub title: String,
    pub body: WorkRequestBody,
    pub typed: String,
    pub writing: bool,
    pub sending: bool,
    pub error: Option<String>,
}

impl WorkRequestCard {
    pub fn request_id(&self) -> &str {
        &self.load.request_id
    }
}

#[derive(Debug, Default)]
pub struct WorkRequestState {
    cards: Vec<WorkRequestCard>,
    settled: HashSet<String>,
}

impl WorkRequestState {
    pub fn sync(&mut self, board: Option<&WorkBoard>) -> Vec<WorkRequestLoad> {
        let mut known: HashMap<String, WorkRequestCard> = self
            .cards
            .drain(..)
            .map(|card| (card.load.request_id.clone(), card))
            .collect();
        let Some(board) = board else {
            self.settled.clear();
            return Vec::new();
        };
        let open: Vec<_> = board
            .tasks
            .iter()
            .filter_map(|task| Some((task, task.request.as_ref()?)))
            .collect();
        self.settled
            .retain(|id| open.iter().any(|(_, request)| request.id == *id));
        let mut loads = Vec::new();
        for (task, request) in open {
            if self.settled.contains(&request.id) {
                continue;
            }
            self.cards
                .push(known.remove(&request.id).unwrap_or_else(|| {
                    let load = WorkRequestLoad {
                        owner: board.session_id.clone(),
                        task_id: task.id.clone(),
                        request_id: request.id.clone(),
                    };
                    loads.push(load.clone());
                    WorkRequestCard {
                        load,
                        session_id: task.session_id.clone(),
                        title: request.title.clone(),
                        body: WorkRequestBody::Loading,
                        typed: String::new(),
                        writing: false,
                        sending: false,
                        error: None,
                    }
                }));
        }
        loads
    }

    pub fn cards(&self) -> &[WorkRequestCard] {
        &self.cards
    }

    fn card_mut(&mut self, request_id: &str) -> Option<&mut WorkRequestCard> {
        self.cards
            .iter_mut()
            .find(|card| card.load.request_id == request_id)
    }

    pub fn loaded(&mut self, load: &WorkRequestLoad, result: Result<Value, String>) -> bool {
        let Some(card) = self.card_mut(&load.request_id) else {
            return false;
        };
        card.body = match result.map(|value| WorkRequest::from_wire(&value)) {
            Ok(Some(request)) if request.id == load.request_id => {
                card.writing |= request.needs_typing_first();
                WorkRequestBody::Ready(Arc::new(request))
            }
            Ok(Some(_)) => return false,
            Ok(None) => WorkRequestBody::Failed(
                "이 요청은 이 앱에서 열 수 없어요. 앱을 업데이트해 주세요.".to_string(),
            ),
            Err(message) => WorkRequestBody::Failed(message),
        };
        true
    }

    pub fn reload(&mut self, request_id: &str) -> Option<WorkRequestLoad> {
        let card = self.card_mut(request_id)?;
        if !matches!(card.body, WorkRequestBody::Failed(_)) {
            return None;
        }
        card.body = WorkRequestBody::Loading;
        Some(card.load.clone())
    }

    pub fn type_text(&mut self, request_id: &str, typed: String) {
        if let Some(card) = self.card_mut(request_id) {
            card.typed = typed;
        }
    }

    pub fn write(&mut self, request_id: &str, writing: bool) {
        if let Some(card) = self.card_mut(request_id) {
            card.writing = writing;
            card.error = None;
        }
    }

    pub fn fail(&mut self, request_id: &str, message: String) {
        if let Some(card) = self.card_mut(request_id) {
            card.error = Some(message);
        }
    }

    pub fn write_draft_page(&self, request_id: &str, draft_id: &str) -> Option<String> {
        let card = self
            .cards
            .iter()
            .find(|card| card.request_id() == request_id)?;
        let WorkRequestBody::Ready(request) = &card.body else {
            return None;
        };
        let draft = match &request.content {
            WorkRequestContent::Choice(drafts) => {
                drafts.iter().find(|draft| draft.id == draft_id)?
            }
            WorkRequestContent::Approval(draft) => draft,
            _ => return None,
        };
        let path = draft.write_browser_page(request_id).ok()?;
        url::Url::from_file_path(path).ok().map(String::from)
    }

    pub fn begin_typed(&mut self, request_id: &str) -> Option<(String, WorkAnswer)> {
        let card = self.card_mut(request_id)?;
        let typed = card.typed.trim().to_string();
        let WorkRequestBody::Ready(request) = &card.body else {
            return None;
        };
        let answer = request
            .typed_answer(typed.clone())
            .filter(|_| card.writing)?;
        if typed.is_empty() {
            card.error = Some("내용을 적어 주세요.".to_string());
            return None;
        }
        self.begin(request_id, answer)
    }

    pub fn begin(&mut self, request_id: &str, answer: WorkAnswer) -> Option<(String, WorkAnswer)> {
        let card = self.card_mut(request_id)?;
        let WorkRequestBody::Ready(request) = &card.body else {
            return None;
        };
        if card.sending {
            return None;
        }
        let session_id = request.session_id.clone();
        card.sending = true;
        card.error = None;
        Some((session_id, answer))
    }

    pub fn finish(&mut self, request_id: &str, result: Result<(), String>) {
        match result {
            Ok(()) => {
                self.cards.retain(|card| card.load.request_id != request_id);
                self.settled.insert(request_id.to_string());
            }
            Err(message) => {
                if let Some(card) = self.card_mut(request_id) {
                    card.sending = false;
                    card.error = Some(message);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture() -> Value {
        serde_json::from_str(include_str!(
            "../../../../../design/fixtures/pm-work-tasks/responses.json"
        ))
        .expect("shared response fixture")
    }

    fn detail(name: &str) -> WorkRequest {
        WorkRequest::from_wire(&fixture()["details"][name]).expect("open request")
    }

    fn state() -> WorkRequestState {
        let mut state = WorkRequestState::default();
        let board = WorkBoard::from_wire(&fixture()["list"]).expect("board");
        for load in state.sync(Some(&board)) {
            let details = fixture()["details"].clone();
            let body = details
                .as_object()
                .expect("details")
                .values()
                .find(|detail| detail["request"]["id"] == load.request_id.as_str())
                .cloned()
                .ok_or_else(|| "없는 요청".to_string());
            state.loaded(&load, body);
        }
        state
    }

    #[test]
    fn every_shared_detail_is_read_as_the_server_writes_it() {
        for (name, value) in fixture()["details"].as_object().expect("details") {
            let request = WorkRequest::from_wire(value);
            assert_eq!(request.is_some(), name.ends_with("Open"), "{name}");
        }
        let choice = detail("choiceOpen");
        assert_eq!(choice.note.as_deref(), Some("두 가지 색으로 그렸어요"));
        let WorkRequestContent::Choice(drafts) = &choice.content else {
            panic!("choice content: {choice:?}");
        };
        assert_eq!(
            drafts
                .iter()
                .map(|draft| (draft.id.as_str(), draft.format))
                .collect::<Vec<_>>(),
            [
                ("option-1", DraftFormat::Svg),
                ("option-2", DraftFormat::Html)
            ]
        );
        let approval = detail("approvalOpen");
        assert!(
            matches!(&approval.content, WorkRequestContent::Approval(draft)
                if draft.format == DraftFormat::Markdown && draft.content.contains("내일")),
            "{approval:?}"
        );
        assert!(
            matches!(&detail("questionOpen").content, WorkRequestContent::Question(options) if options.len() == 2)
        );
        let send = detail("sendOpen");
        assert!(
            matches!(&send.content, WorkRequestContent::Send(send)
                if send.recipients == ["#launch"] && send.subject.as_deref() == Some("신청 안내")),
            "{send:?}"
        );
        assert!(
            matches!(&detail("sendCheckOpen").content, WorkRequestContent::SendCheck(_, options)
                if options.iter().map(|option| option.id.as_str()).eq(["sent", "not_sent"]))
        );
    }

    #[test]
    fn typed_words_go_to_the_answer_the_contract_names() {
        let typed = |name: &str| {
            detail(name)
                .typed_answer("고쳐 주세요".into())
                .map(|answer| serde_json::to_value(answer.into_response()).expect("response"))
        };
        assert_eq!(
            typed("choiceOpen"),
            Some(json!({"kind": "answer", "answers": {"feedback": ["고쳐 주세요"]}}))
        );
        assert_eq!(
            typed("questionOpen"),
            Some(json!({"kind": "answer", "answers": {"answer": ["고쳐 주세요"]}}))
        );
        for name in ["approvalOpen", "sendOpen"] {
            assert_eq!(
                typed(name),
                Some(
                    json!({"kind": "approval", "decision": "deny", "message": "고쳐 주세요", "decidedBy": "user"})
                )
            );
        }
        assert_eq!(typed("sendCheckOpen"), None);
    }

    #[test]
    fn one_answer_is_sent_once_and_a_refused_answer_stays_on_screen() {
        let mut state = state();
        let id = "wreq-poster";
        let pick = WorkAnswer::Pick("option-1".into());
        assert_eq!(
            state.begin(id, pick.clone()),
            Some(("session-poster".to_string(), pick.clone()))
        );
        assert_eq!(state.begin(id, pick.clone()), None);
        state.finish(id, Err("전체 정지 중이에요.".into()));
        let card = state
            .cards()
            .iter()
            .find(|card| card.request_id() == id)
            .expect("card stays");
        assert_eq!(card.error.as_deref(), Some("전체 정지 중이에요."));
        assert!(state.begin(id, pick).is_some());
        state.finish(id, Ok(()));
        assert!(state.cards().iter().all(|card| card.request_id() != id));
        let board = WorkBoard::from_wire(&fixture()["list"]).expect("board");
        assert!(state.sync(Some(&board)).is_empty());
        assert!(state.cards().iter().all(|card| card.request_id() != id));
    }

    #[test]
    fn empty_words_are_not_sent_and_typed_words_survive_a_new_list() {
        let mut state = state();
        let id = "wreq-copy";
        state.write(id, true);
        assert_eq!(state.begin_typed(id), None);
        state.type_text(id, "더 짧게".into());
        let board = WorkBoard::from_wire(&fixture()["list"]).expect("board");
        state.sync(Some(&board));
        assert_eq!(
            state.begin_typed(id),
            Some((
                "session-copy".to_string(),
                WorkAnswer::Deny(Some("더 짧게".into()))
            ))
        );
    }

    #[test]
    fn a_draft_page_runs_no_script_and_loads_nothing_from_outside() {
        let draft = WorkDraft::from_wire(&json!({
            "id": "option-1", "title": "<b>제목", "format": "html",
            "content": "<script>alert(1)</script><p title=\"a\">본문 &amp; 끝</p>"
        }))
        .expect("draft");
        let page = draft.browser_page();
        assert!(page.contains("<iframe sandbox=\"\" srcdoc="));
        assert!(page.contains("default-src 'none'"));
        assert!(!page.contains("<script>") && !page.contains("<b>"));
        assert!(page.contains("&lt;p title=&quot;a&quot;>본문 &amp;amp; 끝"));
    }

    #[test]
    fn only_a_picture_of_a_known_modest_size_is_drawn_in_the_card() {
        for (tag, fits) in [
            ("<svg width='400' height=\"300\">", true),
            ("<svg viewBox='0 0 400 300'>", true),
            ("<svg width='100%' viewBox='0,0,400,300'>", true),
            ("<svg stroke-width='3' viewBox='0 0 400 300'>", true),
            ("<svg width='90000' height='90000'>", false),
            ("<svg viewBox='0 0 90000 10'>", false),
            ("<svg>", false),
            ("그림이 아니에요", false),
        ] {
            assert_eq!(svg_fits_in_the_card(tag), fits, "{tag}");
        }
    }
}
