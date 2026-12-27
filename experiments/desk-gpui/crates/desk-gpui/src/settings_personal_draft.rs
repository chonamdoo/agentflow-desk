use super::*;
use desk_protocol::personal_assist::{PersonalDraft, PersonalDraftError};
use ring::rand::{SecureRandom, SystemRandom};
use std::{
    future::Future,
    sync::atomic::{AtomicBool, Ordering},
};

const REQUEST_REJECTED: &str =
    "이 내용으로 초안을 만들 수 없어요. 민감한 내용과 글자 수를 확인해 주세요.";
const REQUEST_FAILED: &str = "초안을 만들지 못했어요. 다시 시도해 주세요.";
const REQUEST_UNCONFIRMED: &str =
    "초안 결과를 확인하지 못했어요. 초안 만들기를 누르면 같은 요청을 다시 확인해요.";
const REQUEST_HELP: &str = "초안 만들기를 누르면 여기에 입력한 내용만 AI 모델에 보내요. 1000자까지 쓸 수 있어요. 답장은 발송하지 않아요.";
const REQUEST_HELP_EN: &str = "When you select Create draft, only what you enter here is sent to the AI model. Up to 1,000 characters. The reply isn't sent.";
const APPLY_HELP: &str = "이번만 적용을 누르면 저장한 예문과 이 초안을 AI 모델에 보내요. 답장은 발송하지 않아요. 초안을 직접 고치면 말투를 적용할 수 없어요.";
const APPLY_HELP_EN: &str = "When you select Apply once, your saved examples and this draft are sent to the AI model. The reply isn't sent. If you edit the draft yourself, the style can't be applied.";

fn request_notice_copy(notice: &'static str, lang: NaraDisplayLang) -> &'static str {
    match notice {
        REQUEST_REJECTED => lang.text(
            REQUEST_REJECTED,
            "A draft can't be made from this. Check for sensitive content and the length.",
        ),
        REQUEST_FAILED => lang.text(REQUEST_FAILED, "Couldn't create the draft. Try again."),
        REQUEST_UNCONFIRMED => lang.text(
            REQUEST_UNCONFIRMED,
            "Couldn't confirm the draft. Select Create draft to check the same request again.",
        ),
        other => other,
    }
}

#[derive(Clone)]
struct Version {
    session: Arc<()>,
    request_id: Arc<str>,
    revision: u64,
}

impl PartialEq for Version {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.session, &other.session)
            && self.request_id == other.request_id
            && self.revision == other.revision
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Phase {
    Ready,
    Pending,
    Applied,
    Closed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Notice {
    NoExamples,
    ExamplesChanged,
    Unconfirmed,
    Expired,
    Unverified,
    Cancelled,
    Failed,
}

impl Notice {
    fn copy(self, lang: NaraDisplayLang) -> &'static str {
        match self {
            Self::NoExamples => lang.text("저장한 예문이 없어요. 예문을 저장한 뒤 적용해 주세요.", "No saved examples. Save an example, then apply."),
            Self::ExamplesChanged => lang.text("예문이 바뀌어 적용하지 않았어요. 초안을 유지해요.", "The examples changed, so the style wasn't applied. Your draft is kept."),
            Self::Unconfirmed => lang.text("적용 결과를 확인하지 못했어요. 다시 적용해 주세요.", "Couldn't confirm the result. Apply it again."),
            Self::Expired => lang.text("이 초안에는 더 이상 말투를 적용할 수 없어요.", "The style can no longer be applied to this draft."),
            Self::Unverified => {
                lang.text("내용이 그대로인지 확인하지 못해 적용하지 않았어요. 원래 초안을 유지해요.", "Couldn't confirm that the content stayed the same, so the style wasn't applied. The original draft is kept.")
            }
            Self::Cancelled => lang.text("적용을 취소했어요. 원래 초안을 유지해요.", "Canceled. The original draft is kept."),
            Self::Failed => lang.text("말투를 적용하지 못했어요. 원래 초안을 유지해요.", "Couldn't apply the style. The original draft is kept."),
        }
    }

    fn from_error(error: &PersonalDraftError) -> (Self, Phase) {
        match error {
            PersonalDraftError::Unconfirmed => (Self::Unconfirmed, Phase::Ready),
            PersonalDraftError::Cancelled => (Self::Cancelled, Phase::Closed),
            PersonalDraftError::Refused(code) => match code.as_str() {
                "style_pending" | "draft_pending" => (Self::Unconfirmed, Phase::Ready),
                "style_unavailable" => (Self::NoExamples, Phase::Ready),
                "style_changed" => (Self::ExamplesChanged, Phase::Closed),
                "draft_expired" | "draft_not_found" => (Self::Expired, Phase::Closed),
                "style_facts_unverified" => (Self::Unverified, Phase::Closed),
                _ => (Self::Failed, Phase::Closed),
            },
            _ => (Self::Failed, Phase::Closed),
        }
    }
}

struct OpenDraft {
    version: Version,
    body: String,
    original: Option<String>,
    phase: Phase,
    notice: Option<Notice>,
}

impl OpenDraft {
    fn new(request_id: &str, body: &str) -> Self {
        Self {
            version: Version {
                session: Arc::new(()),
                request_id: request_id.into(),
                revision: 0,
            },
            body: body.to_owned(),
            original: None,
            phase: Phase::Ready,
            notice: None,
        }
    }

    fn write(&mut self, body: String, phase: Phase, notice: Option<Notice>) {
        self.body = body;
        self.phase = phase;
        self.notice = notice;
        self.original = None;
        self.version.revision += 1;
    }

    fn edit(&mut self, body: &str) {
        if body != self.body {
            self.write(body.to_owned(), Phase::Closed, None);
        }
    }

    fn start(&mut self, at: &Version) -> bool {
        if self.phase != Phase::Ready || self.version != *at {
            return false;
        }
        self.phase = Phase::Pending;
        self.notice = None;
        true
    }

    fn finish(&mut self, at: &Version, result: Result<String, PersonalDraftError>) {
        if self.phase != Phase::Pending || self.version != *at {
            return;
        }
        match result {
            Ok(styled) => {
                let original = std::mem::take(&mut self.body);
                self.write(styled, Phase::Applied, None);
                self.original = Some(original);
            }
            Err(error) => {
                let (notice, phase) = Notice::from_error(&error);
                self.phase = phase;
                self.notice = Some(notice);
            }
        }
    }

    fn restore(&mut self, notice: Option<Notice>) {
        if self.phase == Phase::Applied
            && let Some(original) = self.original.take()
        {
            self.write(original, Phase::Closed, notice);
        }
    }

    fn undo(&mut self, at: &Version) {
        if self.version == *at {
            self.restore(None);
        }
    }

    fn cancel(&mut self, at: &Version) -> bool {
        if self.phase != Phase::Pending || self.version != *at {
            return false;
        }
        self.phase = Phase::Closed;
        self.notice = Some(Notice::Cancelled);
        true
    }

    fn invalidate(&mut self, notice: Notice) {
        if self.phase == Phase::Pending {
            self.phase = Phase::Closed;
            self.notice = Some(notice);
        } else {
            self.restore(Some(notice));
        }
    }
}

fn new_request_id() -> Option<String> {
    let mut bytes = [0_u8; 16];
    SystemRandom::new().fill(&mut bytes).ok()?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex = format!("{:032x}", u128::from_be_bytes(bytes));
    Some(format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    ))
}

fn filled(text: &str) -> ComposerBuffer {
    let mut buffer = ComposerBuffer::with_max_bytes(usize::MAX);
    buffer.replace_text_in_range(None, text);
    buffer
}

type HeldDraftAction = Box<dyn FnOnce(&mut Drafting)>;

#[derive(Default)]
pub(super) struct Drafting {
    pub(super) request: ComposerBuffer,
    pub(super) body: ComposerBuffer,
    pub(super) opened: bool,
    creating: bool,
    request_key: Option<(String, String)>,
    notice: Option<&'static str>,
    source: Option<PersonalDraft>,
    draft: Option<OpenDraft>,
    run: Arc<AtomicBool>,
    task: Option<tokio::task::AbortHandle>,
    held: Option<HeldDraftAction>,
}

impl Drafting {
    pub(super) fn request_editable(&self) -> bool {
        self.opened && !self.creating && self.draft.is_none()
    }

    pub(super) fn body_editable(&self) -> bool {
        self.draft.is_some()
    }

    pub(super) fn has_live_state(&self) -> bool {
        self.opened
            || self.creating
            || self.draft.is_some()
            || self.source.is_some()
            || self.held.is_some()
            || self.request_key.is_some()
            || self.notice.is_some()
            || !self.request.text().is_empty()
            || !self.body.text().is_empty()
    }

    #[cfg(feature = "test-support")]
    pub(super) fn seed_open_for_test(&mut self, request: &str, body: &str) {
        self.opened = true;
        self.request = filled(request);
        self.body = filled(body);
        self.draft = Some(OpenDraft::new("test-req-1", body));
    }

    pub(super) fn stop(&mut self) {
        self.run.store(true, Ordering::SeqCst);
        self.run = Arc::default();
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }

    fn begin_run(&mut self) -> Arc<AtomicBool> {
        self.stop();
        self.run.clone()
    }

    fn is_current(&self, run: &Arc<AtomicBool>) -> bool {
        Arc::ptr_eq(&self.run, run)
    }

    pub(super) fn edited(&mut self) {
        self.change(|_| ());
    }

    pub(super) fn examples_changed(&mut self) {
        self.change(|draft| draft.invalidate(Notice::ExamplesChanged));
    }

    pub(super) fn authority_uncertain(&mut self) {
        self.change(|draft| draft.invalidate(Notice::Unverified));
    }

    pub(super) fn release_held(&mut self) {
        if let Some(finish) = self.held.take() {
            finish(self);
        }
    }

    pub(super) fn reopen(&mut self, opened: bool) {
        self.stop();
        *self = Self {
            opened,
            ..Self::default()
        };
    }

    fn change<T>(&mut self, update: impl FnOnce(&mut OpenDraft) -> T) -> Option<T> {
        let draft = self.draft.as_mut()?;
        let was_pending = draft.phase == Phase::Pending;
        draft.edit(self.body.text());
        let result = update(draft);
        let ended = was_pending && draft.phase != Phase::Pending;
        if draft.body != self.body.text() {
            self.body = filled(&draft.body);
        }
        if ended {
            self.stop();
        }
        Some(result)
    }

    fn key_for(&mut self, input: &str) -> Option<String> {
        if let Some((key, _)) = self.request_key.as_ref().filter(|(_, sent)| sent == input) {
            return Some(key.clone());
        }
        let key = new_request_id()?;
        self.request_key = Some((key.clone(), input.to_owned()));
        Some(key)
    }

    fn created(&mut self, result: Result<PersonalDraft, PersonalDraftError>) {
        self.creating = false;
        match result {
            Ok(source) => {
                self.open(source.request_id(), source.body());
                self.source = Some(source);
            }
            Err(error) => self.refuse(&error),
        }
    }

    fn open(&mut self, request_id: &str, body: &str) {
        self.request = ComposerBuffer::default();
        self.request_key = None;
        self.body = filled(body);
        self.draft = Some(OpenDraft::new(request_id, body));
    }

    fn refuse(&mut self, error: &PersonalDraftError) {
        let (notice, settled) = match error {
            PersonalDraftError::Rejected => (REQUEST_REJECTED, true),
            PersonalDraftError::Refused(code) if code != "draft_pending" => (REQUEST_FAILED, true),
            _ => (REQUEST_UNCONFIRMED, false),
        };
        if settled {
            self.request_key = None;
        }
        self.notice = Some(notice);
    }
}

impl Editor {
    fn can_create(&self) -> bool {
        self.can_apply()
            && self.draft.request_editable()
            && valid_example(self.draft.request.text())
    }

    fn settle_draft<T: 'static>(
        &mut self,
        current: Option<&desk_protocol::SessionGate>,
        origin: (desk_protocol::SessionGate, u64),
        result: Result<T, PersonalDraftError>,
        finish: impl FnOnce(&mut Drafting, Result<T, PersonalDraftError>) + 'static,
    ) {
        self.draft.task = None;
        let (gate, cycle) = &origin;
        let owned = self
            .connected
            .as_ref()
            .is_some_and(|(saved, at)| saved.same_connection(gate) && at == cycle);
        let denied = matches!(result, Err(PersonalDraftError::AccessLost));
        if !owned {
            self.draft.reopen(false);
        } else if !current.is_some_and(|current| current.same_connection(gate)) {
            self.reset();
        } else if denied || !self.matches_gate(gate) {
            self.reset();
            self.connected = Some(origin);
        } else if self.can_apply() || result.is_err() {
            finish(&mut self.draft, result);
        } else if self.draft.draft.is_some() {
            self.draft.authority_uncertain();
        } else {
            self.draft.held = Some(Box::new(move |drafting| finish(drafting, result)));
        }
    }
}

impl SettingsPane {
    pub(super) fn blur_locked_personal_field(&mut self) {
        let Some(field) = self.active_field else {
            return;
        };
        let locked = match field {
            SettingsTextField::PersonalExample => !self.personal.editable(),
            SettingsTextField::PersonalDraftRequest | SettingsTextField::PersonalDraftBody => {
                self.personal.draft_buffer_mut(field).is_none()
            }
            _ => false,
        };
        if locked {
            self.active_field = None;
        }
    }

    fn personal_connection(&self) -> Option<(DeskClient, Arc<Runtime>)> {
        self.backend_client_and_runtime().filter(|(client, _)| {
            self.personal_available() && self.personal.matches_gate(client.gate())
        })
    }

    fn run_personal_draft<T: Send + 'static, F>(
        &mut self,
        client: DeskClient,
        runtime: &Runtime,
        work: impl FnOnce(Arc<AtomicBool>) -> F,
        finish: impl FnOnce(&mut Drafting, Result<T, PersonalDraftError>) + 'static,
        cx: &mut Context<Self>,
    ) where
        F: Future<Output = Result<T, PersonalDraftError>> + Send + 'static,
    {
        let cycle = client.gate().connection_cycle();
        let run = self.personal.draft.begin_run();
        let work = work(run.clone());
        let (tx, rx) = async_channel::bounded(1);
        let task = runtime.spawn(async move {
            let _ = tx.send(work.await).await;
        });
        self.personal.draft.task = Some(task.abort_handle());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let Ok(result) = rx.recv().await else {
                return;
            };
            let _ = this.update(cx, |view, cx| {
                if !view.personal.draft.is_current(&run) {
                    return;
                }
                let result = if view.personal_available() {
                    result
                } else {
                    Err(PersonalDraftError::AccessLost)
                };
                let current = view.backend_client_and_runtime();
                view.personal.settle_draft(
                    current.as_ref().map(|(client, _)| client.gate()),
                    (client.gate().clone(), cycle),
                    result,
                    finish,
                );
                view.blur_locked_personal_field();
                cx.notify();
            });
        })
        .detach();
    }

    fn create_personal_draft(&mut self, cx: &mut Context<Self>) {
        let input = self.personal.draft.request.text().to_owned();
        if !self.personal.can_create() {
            return;
        }
        let Some((client, runtime)) = self.personal_connection() else {
            return;
        };
        let Some(style) = self.personal.style.clone() else {
            return;
        };
        let Some(key) = self.personal.draft.key_for(&input) else {
            self.personal.draft.notice = Some(REQUEST_FAILED);
            cx.notify();
            return;
        };
        self.personal.draft.creating = true;
        self.personal.draft.notice = None;
        self.active_field = None;
        let worker = client.clone();
        self.run_personal_draft(
            client,
            &runtime,
            move |_| async move { worker.create_personal_draft(&style, &key, &input).await },
            Drafting::created,
            cx,
        );
    }

    fn apply_personal_draft(&mut self, at: Version, cx: &mut Context<Self>) {
        if !self.personal.can_apply() {
            return;
        }
        let Some((client, runtime)) = self.personal_connection() else {
            return;
        };
        let Some(source) = self.personal.draft.source.clone() else {
            return;
        };
        if self.personal.draft.change(|draft| draft.start(&at)) != Some(true) {
            return;
        }
        let worker = client.clone();
        self.run_personal_draft(
            client,
            &runtime,
            move |cancelled| async move { worker.apply_personal_style(&source, &cancelled).await },
            move |drafting, result| {
                drafting.change(|draft| draft.finish(&at, result));
            },
            cx,
        );
    }

    pub(in crate::settings_pane) fn render_personal_draft(
        &mut self,
        palette: &'static ThemePalette,
        is_focused: bool,
        caret_visible: bool,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let lang = self.display_lang;
        self.personal_connection()?;
        self.personal.style.as_ref()?;
        self.personal.draft.edited();
        let drafting = &self.personal.draft;
        let line = |text: &'static str| {
            div()
                .w_full()
                .min_w_0()
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg3))
                .child(text)
        };
        let mut row = render_wrap_row();
        let Some(draft) = &drafting.draft else {
            let mut card = Self::render_section_card(
                palette,
                lang.text("개인 답장 작성", "Write a personal reply"),
                Some(lang.text(REQUEST_HELP, REQUEST_HELP_EN)),
            );
            if !drafting.opened {
                return Some(card.child(row.child(Self::render_action_button(
                    "personal-draft-start",
                    lang.text("답장 초안 작성", "Write a reply draft"),
                    false,
                    palette,
                    |this, window, cx| {
                        this.personal.draft.reopen(true);
                        this.focus_field(SettingsTextField::PersonalDraftRequest, window, cx);
                    },
                    cx,
                ))));
            }
            if drafting.creating {
                card = card.child(line(
                    lang.text("초안을 만들고 있어요.", "Creating the draft…"),
                ));
            } else {
                card = card.child(self.render_input_box(
                    SettingsInputSpec {
                        id: "personal-draft-request",
                        field: SettingsTextField::PersonalDraftRequest,
                        placeholder: lang.text(
                            "답장에 담을 내용을 입력하세요",
                            "Enter what the reply should say",
                        ),
                        masked: false,
                    },
                    palette,
                    is_focused,
                    caret_visible,
                    cx,
                ));
                if self.personal.can_create() {
                    row = row.child(Self::render_action_button(
                        "personal-draft-create",
                        lang.text("초안 만들기", "Create draft"),
                        true,
                        palette,
                        |this, _, cx| this.create_personal_draft(cx),
                        cx,
                    ));
                }
            }
            row = row.child(Self::render_action_button(
                "personal-draft-close",
                lang.text("작성 닫기", "Close"),
                false,
                palette,
                |this, _, cx| {
                    this.personal.draft.reopen(false);
                    this.active_field = None;
                    cx.notify();
                },
                cx,
            ));
            return Some(
                card.child(row).children(
                    drafting
                        .notice
                        .map(|notice| line(request_notice_copy(notice, lang))),
                ),
            );
        };

        let at = draft.version.clone();
        let mut card = Self::render_section_card(
            palette,
            lang.text("개인 답장 초안", "Personal reply draft"),
            Some(lang.text(APPLY_HELP, APPLY_HELP_EN)),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .text_size(px(type_scale::UI))
                .text_color(rgb(palette.fg))
                .child(SharedString::from(draft.body.clone())),
        )
        .child(self.render_input_box(
            SettingsInputSpec {
                id: "personal-draft-body",
                field: SettingsTextField::PersonalDraftBody,
                placeholder: lang.text("개인 답장 초안", "Personal reply draft"),
                masked: false,
            },
            palette,
            is_focused,
            caret_visible,
            cx,
        ));
        match draft.phase {
            Phase::Ready if self.personal.can_apply() => {
                row = row.child(Self::render_action_button(
                    "personal-draft-apply",
                    lang.text("이번만 적용", "Apply once"),
                    true,
                    palette,
                    move |this, _, cx| this.apply_personal_draft(at.clone(), cx),
                    cx,
                ));
            }
            Phase::Pending => {
                row = row.child(Self::render_action_button(
                    "personal-draft-cancel",
                    lang.text("적용 취소", "Cancel applying"),
                    false,
                    palette,
                    move |this, _, cx| {
                        this.personal.draft.change(|draft| draft.cancel(&at));
                        cx.notify();
                    },
                    cx,
                ));
            }
            Phase::Applied => {
                row = row.child(Self::render_action_button(
                    "personal-draft-undo",
                    lang.text("되돌리기", "Undo"),
                    false,
                    palette,
                    move |this, _, cx| {
                        this.personal.draft.change(|draft| draft.undo(&at));
                        cx.notify();
                    },
                    cx,
                ));
            }
            Phase::Ready | Phase::Closed => {}
        }
        row = row.child(Self::render_action_button(
            "personal-draft-another",
            lang.text("초안 버리고 새로 작성", "Discard and start over"),
            false,
            palette,
            |this, window, cx| {
                this.personal.draft.reopen(true);
                this.focus_field(SettingsTextField::PersonalDraftRequest, window, cx);
            },
            cx,
        ));
        card = card.child(row);
        let status = match draft.phase {
            Phase::Pending => Some(lang.text("말투를 적용하고 있어요.", "Applying the style…")),
            Phase::Applied => Some(lang.text(
                "이 초안에 말투를 적용했어요.",
                "Applied your style to this draft.",
            )),
            _ => draft.notice.map(|notice| notice.copy(lang)),
        };
        Some(card.children(status.map(line)))
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{style_for, style_with};
    use super::*;

    const ORIGINAL: &str = "목요일 오후 2시에 뵙겠습니다\r\n";
    const STYLED: &str = "좋아요, 목요일 오후 2시에 뵐게요!";

    fn opened() -> Drafting {
        let mut drafting = Drafting {
            opened: true,
            ..Default::default()
        };
        drafting.open("r:1", ORIGINAL);
        drafting
    }

    fn version(drafting: &Drafting) -> Version {
        drafting.draft.as_ref().unwrap().version.clone()
    }

    fn phase(drafting: &Drafting) -> Phase {
        drafting.draft.as_ref().unwrap().phase
    }

    fn applied() -> Drafting {
        let mut drafting = opened();
        let at = version(&drafting);
        assert_eq!(drafting.change(|d| d.start(&at)), Some(true));
        drafting.change(|d| d.finish(&at, Ok(STYLED.into())));
        assert_eq!(drafting.body.text(), STYLED);
        drafting
    }

    #[test]
    fn apply_runs_once_and_undo_restores_the_original_bytes() {
        let mut drafting = applied();
        let at = version(&drafting);
        drafting.change(|d| d.undo(&at));
        assert_eq!(drafting.body.text(), ORIGINAL);
        assert_eq!(phase(&drafting), Phase::Closed);
        let at = version(&drafting);
        assert_eq!(drafting.change(|d| d.start(&at)), Some(false));
        drafting.change(|d| d.finish(&at, Ok(STYLED.into())));
        assert_eq!(drafting.body.text(), ORIGINAL);
    }

    #[test]
    fn edits_survive_late_replies_undo_and_example_changes() {
        let mut drafting = opened();
        let at = version(&drafting);
        assert_eq!(drafting.change(|d| d.start(&at)), Some(true));
        drafting.body = filled("직접 고친 글");
        drafting.change(|d| d.finish(&at, Ok(STYLED.into())));
        assert_eq!(drafting.body.text(), "직접 고친 글");

        let mut drafting = applied();
        let at = version(&drafting);
        drafting.body = filled("적용 뒤 고친 글");
        drafting.change(|d| d.undo(&at));
        drafting.examples_changed();
        assert_eq!(drafting.body.text(), "적용 뒤 고친 글");
        assert_eq!(phase(&drafting), Phase::Closed);
    }

    #[test]
    fn another_draft_with_the_same_request_id_rejects_the_old_reply() {
        let mut drafting = opened();
        let stale = version(&drafting);
        drafting.open("r:1", ORIGINAL);
        let current = version(&drafting);
        assert_eq!(drafting.change(|d| d.start(&current)), Some(true));
        drafting.change(|d| d.finish(&stale, Ok(STYLED.into())));
        assert_eq!(drafting.body.text(), ORIGINAL);
        assert_eq!(phase(&drafting), Phase::Pending);
    }

    #[test]
    fn example_changes_restore_an_untouched_result_and_close_pending_work() {
        let mut drafting = applied();
        drafting.examples_changed();
        assert_eq!(drafting.body.text(), ORIGINAL);
        assert_eq!(phase(&drafting), Phase::Closed);

        let mut drafting = opened();
        let at = version(&drafting);
        drafting.change(|d| d.start(&at));
        drafting.examples_changed();
        drafting.change(|d| d.finish(&at, Ok(STYLED.into())));
        assert_eq!(drafting.body.text(), ORIGINAL);
    }

    #[test]
    fn only_unconfirmed_or_prereservation_failures_allow_a_manual_retry() {
        let refused = |code: &str| PersonalDraftError::Refused(code.into());
        for (error, expected) in [
            (PersonalDraftError::Unconfirmed, Phase::Ready),
            (refused("style_pending"), Phase::Ready),
            (refused("style_unavailable"), Phase::Ready),
            (refused("style_changed"), Phase::Closed),
            (refused("style_facts_unverified"), Phase::Closed),
            (refused("draft_expired"), Phase::Closed),
            (PersonalDraftError::InvalidReply, Phase::Closed),
        ] {
            let mut drafting = opened();
            let at = version(&drafting);
            drafting.change(|d| d.start(&at));
            drafting.change(|d| d.finish(&at, Err(error)));
            assert_eq!(phase(&drafting), expected);
            assert_eq!(drafting.body.text(), ORIGINAL);
        }
    }

    #[test]
    fn cancellation_is_final_and_access_loss_clears_every_copy() {
        let mut editor = Editor {
            draft: opened(),
            ..Default::default()
        };
        let at = version(&editor.draft);
        editor.draft.change(|d| d.start(&at));
        assert_eq!(editor.draft.change(|d| d.cancel(&at)), Some(true));
        editor.draft.change(|d| d.finish(&at, Ok(STYLED.into())));
        assert_eq!(editor.draft.body.text(), ORIGINAL);
        assert_eq!(editor.draft.change(|d| d.start(&at)), Some(false));

        editor.draft = applied();
        editor.reset();
        assert!(editor.draft.draft.is_none());
        assert!(editor.draft.body.text().is_empty());
        assert!(!editor.draft.opened);
    }

    #[test]
    fn leaving_pending_cancels_the_worker_and_ignores_its_late_callback() {
        let actions: [fn(&mut Drafting); 4] = [
            |drafting| {
                drafting.body = filled("직접 고친 글");
                drafting.edited();
            },
            Drafting::examples_changed,
            |drafting| {
                let at = version(drafting);
                drafting.change(|d| d.cancel(&at));
            },
            |drafting| drafting.reopen(false),
        ];
        for act in actions {
            let mut drafting = opened();
            let at = version(&drafting);
            assert_eq!(drafting.change(|d| d.start(&at)), Some(true));
            let run = drafting.begin_run();
            drafting.edited();
            assert!(!run.load(Ordering::SeqCst));
            assert!(drafting.is_current(&run));
            act(&mut drafting);
            assert!(run.load(Ordering::SeqCst));
            assert!(!drafting.is_current(&run));
            assert_ne!(drafting.change(|d| d.start(&at)), Some(true));
        }
    }

    #[test]
    fn revoke_cancels_the_worker_and_discards_the_draft() {
        let mut editor = Editor {
            draft: opened(),
            ..Default::default()
        };
        let at = version(&editor.draft);
        editor.draft.change(|d| d.start(&at));
        let run = editor.draft.begin_run();
        editor.reset();
        assert!(run.load(Ordering::SeqCst));
        assert!(!editor.draft.is_current(&run));
        assert!(editor.draft.draft.is_none());
    }

    fn pending_on(gate: &desk_protocol::SessionGate) -> (Editor, Version) {
        let mut editor = Editor {
            draft: opened(),
            style: Some(style_for("a")),
            owner: Some(style_for("a")),
            connected: Some((gate.clone(), gate.connection_cycle())),
            ..Default::default()
        };
        let at = version(&editor.draft);
        assert_eq!(editor.draft.change(|d| d.start(&at)), Some(true));
        (editor, at)
    }

    fn settle(
        editor: &mut Editor,
        current: Option<&desk_protocol::SessionGate>,
        origin: (desk_protocol::SessionGate, u64),
        at: &Version,
        result: Result<String, PersonalDraftError>,
    ) {
        let at = at.clone();
        editor.settle_draft(current, origin, result, move |drafting, result| {
            drafting.change(|d| d.finish(&at, result));
        });
    }

    fn settle_created(editor: &mut Editor, gate: &desk_protocol::SessionGate) {
        let origin = (gate.clone(), gate.connection_cycle());
        let result = Ok(ORIGINAL.to_owned());
        editor.settle_draft(Some(gate), origin, result, |drafting, result| {
            drafting.creating = false;
            drafting.open("r:2", &result.unwrap());
        });
    }

    fn creating_on(gate: &desk_protocol::SessionGate) -> Editor {
        Editor {
            draft: Drafting {
                opened: true,
                creating: true,
                ..Default::default()
            },
            style: Some(style_for("a")),
            owner: Some(style_for("a")),
            connected: Some((gate.clone(), gate.connection_cycle())),
            ..Default::default()
        }
    }

    #[test]
    fn creation_requires_a_settled_style() {
        let gate = desk_protocol::SessionGate::open();
        let mut editor = creating_on(&gate);
        editor.draft.creating = false;
        editor.draft.request = filled("감사 인사");
        assert!(editor.can_create());
        let load = editor.begin();
        assert!(!editor.can_create());
        editor.complete(&load, None, false);
        assert!(!editor.can_create());
        let load = editor.begin();
        editor.complete(&load, Some(style_for("a")), false);
        assert!(editor.can_create());
        assert_eq!(editor.draft.request.text(), "감사 인사");
    }

    #[test]
    fn an_apply_reply_during_uncertain_authority_keeps_the_original() {
        let gate = desk_protocol::SessionGate::open();
        let uncertain: [fn(&mut Editor); 3] = [
            |editor| editor.busy = true,
            |editor| editor.failed = true,
            |editor| editor.style = None,
        ];
        for make_uncertain in uncertain {
            let (mut editor, at) = pending_on(&gate);
            make_uncertain(&mut editor);
            let origin = (gate.clone(), gate.connection_cycle());
            settle(&mut editor, Some(&gate), origin, &at, Ok(STYLED.into()));
            assert_eq!(editor.draft.body.text(), ORIGINAL);
            assert_eq!(phase(&editor.draft), Phase::Closed);

            let load = editor.begin();
            editor.complete(&load, Some(style_for("a")), false);
            assert_eq!(editor.draft.body.text(), ORIGINAL);
            assert_eq!(phase(&editor.draft), Phase::Closed);
        }
    }

    #[test]
    fn a_created_draft_waits_for_the_same_owner_through_a_failed_refresh() {
        let gate = desk_protocol::SessionGate::open();
        for (next, kept) in [("a", true), ("b", false)] {
            let mut editor = creating_on(&gate);
            let load = editor.begin();
            settle_created(&mut editor, &gate);
            assert!(editor.draft.draft.is_none());
            assert!(editor.draft.creating);
            editor.complete(&load, None, false);
            assert!(editor.failed);
            assert!(editor.draft.draft.is_none());

            let load = editor.begin();
            editor.complete(&load, Some(style_for(next)), false);
            assert_eq!(editor.draft.draft.is_some(), kept);
            assert_eq!(editor.draft.body.text(), if kept { ORIGINAL } else { "" });
            assert!(editor.draft.held.is_none());
            assert!(!editor.draft.creating);
        }
    }

    #[test]
    fn a_created_draft_waits_for_the_requested_second_refresh() {
        let gate = desk_protocol::SessionGate::open();
        let mut editor = creating_on(&gate);
        let load = editor.begin();
        settle_created(&mut editor, &gate);
        editor.examples_changed();
        editor.complete(&load, Some(style_for("a")), false);
        assert!(editor.draft.draft.is_none());
        let load = editor.begin();
        editor.complete(&load, Some(style_for("a")), false);
        assert_eq!(editor.draft.body.text(), ORIGINAL);
        assert_eq!(phase(&editor.draft), Phase::Ready);
    }

    #[test]
    fn closing_the_form_discards_a_held_draft() {
        let gate = desk_protocol::SessionGate::open();
        let mut editor = creating_on(&gate);
        let load = editor.begin();
        settle_created(&mut editor, &gate);
        editor.draft.reopen(false);
        editor.complete(&load, Some(style_for("a")), false);
        assert!(editor.draft.draft.is_none());
        assert!(!editor.draft.opened);
    }

    #[test]
    fn an_uncertain_or_resized_refresh_restores_only_an_untouched_result() {
        for next in [None, Some(style_with("a", 1))] {
            for edit in [None, Some("적용 뒤 고친 글")] {
                let mut editor = Editor {
                    draft: applied(),
                    style: Some(style_for("a")),
                    owner: Some(style_for("a")),
                    ..Default::default()
                };
                if let Some(text) = edit {
                    editor.draft.body = filled(text);
                }
                let load = editor.begin();
                editor.complete(&load, next.clone(), false);
                assert_eq!(editor.draft.body.text(), edit.unwrap_or(ORIGINAL));
                assert_eq!(phase(&editor.draft), Phase::Closed);

                let load = editor.begin();
                editor.complete(&load, Some(style_with("a", 1)), false);
                assert_eq!(editor.draft.body.text(), edit.unwrap_or(ORIGINAL));
                assert_eq!(phase(&editor.draft), Phase::Closed);
            }
        }
    }

    #[test]
    fn a_body_newline_immediately_ends_pending_work() {
        let gate = desk_protocol::SessionGate::open();
        let (mut editor, at) = pending_on(&gate);
        let run = editor.draft.begin_run();
        editor
            .draft_buffer_mut(SettingsTextField::PersonalDraftBody)
            .unwrap()
            .insert_newline();
        let edited = editor.draft.body.text().to_owned();
        assert_ne!(edited, ORIGINAL);
        editor.draft_edited();
        assert!(run.load(Ordering::SeqCst));
        assert_eq!(phase(&editor.draft), Phase::Closed);
        editor.draft.change(|d| d.finish(&at, Ok(STYLED.into())));
        assert_eq!(editor.draft.body.text(), edited);
    }

    #[test]
    fn a_reply_on_the_current_gate_is_applied() {
        let gate = desk_protocol::SessionGate::open();
        let (mut editor, at) = pending_on(&gate);
        let origin = (gate.clone(), gate.connection_cycle());
        settle(&mut editor, Some(&gate), origin, &at, Ok(STYLED.into()));
        assert_eq!(editor.draft.body.text(), STYLED);
        assert_eq!(phase(&editor.draft), Phase::Applied);
        assert!(editor.matches_gate(&gate));
    }

    #[test]
    fn a_reply_after_the_client_gate_is_swapped_is_never_applied() {
        let old = desk_protocol::SessionGate::open();
        let new = desk_protocol::SessionGate::open();
        for current in [Some(&new), None] {
            for result in [Ok(STYLED.into()), Err(PersonalDraftError::AccessLost)] {
                let (mut editor, at) = pending_on(&old);
                let origin = (old.clone(), old.connection_cycle());
                settle(&mut editor, current, origin, &at, result);
                assert!(editor.draft.draft.is_none());
                assert!(editor.draft.body.text().is_empty());
                assert!(editor.connected.is_none());
            }
        }
    }

    #[test]
    fn a_stale_reply_leaves_the_newer_session_untouched() {
        let old = desk_protocol::SessionGate::open();
        let new = desk_protocol::SessionGate::open();
        for result in [Ok(STYLED.into()), Err(PersonalDraftError::AccessLost)] {
            let (mut editor, at) = pending_on(&old);
            editor.connected = Some((new.clone(), new.connection_cycle()));
            editor.input = filled("새 예문");
            let load = editor.begin();
            let origin = (old.clone(), old.connection_cycle());
            settle(&mut editor, Some(&new), origin, &at, result);
            assert!(editor.matches_gate(&new));
            assert!(editor.busy);
            assert!(Arc::ptr_eq(&editor.generation, &load));
            assert_eq!(editor.input.text(), "새 예문");
            assert!(editor.draft.draft.is_none());
        }
    }

    #[test]
    fn a_reply_after_reconnecting_or_revoking_the_same_gate_is_discarded() {
        let changes: [fn(&desk_protocol::SessionGate); 2] = [
            desk_protocol::SessionGate::advance_connection_cycle,
            desk_protocol::SessionGate::revoke,
        ];
        for change in changes {
            let gate = desk_protocol::SessionGate::open();
            let (mut editor, at) = pending_on(&gate);
            let origin = (gate.clone(), gate.connection_cycle());
            change(&gate);
            settle(&mut editor, Some(&gate), origin, &at, Ok(STYLED.into()));
            assert!(editor.draft.draft.is_none());
            assert!(!editor.matches_gate(&gate));
        }
    }

    #[test]
    fn example_changes_do_not_cancel_a_draft_being_created() {
        let mut drafting = Drafting {
            opened: true,
            creating: true,
            ..Default::default()
        };
        let run = drafting.begin_run();
        drafting.examples_changed();
        assert!(!run.load(Ordering::SeqCst));
        assert!(drafting.is_current(&run));
    }

    #[test]
    fn saved_examples_keep_the_draft_but_invalidate_its_result() {
        let mut editor = Editor {
            draft: applied(),
            style: Some(style_for("a")),
            owner: Some(style_for("a")),
            ..Default::default()
        };
        let load = editor.begin();
        editor.complete(&load, Some(style_for("a")), false);
        assert_eq!(editor.draft.body.text(), STYLED);
        let save = editor.begin();
        editor.complete(&save, None, true);
        assert_eq!(editor.draft.body.text(), ORIGINAL);
    }

    #[test]
    fn an_unconfirmed_request_reuses_its_key_until_the_input_changes() {
        let mut drafting = Drafting {
            opened: true,
            ..Default::default()
        };
        let key = drafting.key_for("감사 인사").unwrap();
        assert_eq!(key.len(), 36);
        assert_eq!(key.as_bytes()[14], b'4');
        assert!(matches!(key.as_bytes()[19], b'8' | b'9' | b'a' | b'b'));
        drafting.refuse(&PersonalDraftError::Unconfirmed);
        assert_eq!(drafting.key_for("감사 인사").as_ref(), Some(&key));
        assert_ne!(drafting.key_for("다른 요청").as_ref(), Some(&key));
        let next = drafting.key_for("감사 인사").unwrap();
        drafting.refuse(&PersonalDraftError::Refused("draft_failed".into()));
        assert_ne!(drafting.key_for("감사 인사").as_ref(), Some(&next));
    }

    #[test]
    fn capability_change_immediately_cancels_in_flight_draft_and_rejects_late_styled_reply() {
        let gate = desk_protocol::SessionGate::open();
        let (mut editor, at) = pending_on(&gate);
        editor.entered = true;
        editor.input = filled("임시 예문");
        editor.draft.request = filled("임시 요청");
        let run = editor.draft.begin_run();

        editor.invalidate_capability();
        assert!(editor.is_capability_blocked());
        assert!(run.load(Ordering::SeqCst));
        assert!(!editor.draft.is_current(&run));
        assert!(!editor.has_live_state());
        assert!(editor.draft.draft.is_none());
        assert!(editor.draft.body.text().is_empty());
        assert!(editor.draft.request.text().is_empty());
        assert!(editor.input.text().is_empty());
        assert!(!editor.can_apply());
        assert!(!editor.can_create());

        let origin = (gate.clone(), gate.connection_cycle());
        settle(&mut editor, Some(&gate), origin, &at, Ok(STYLED.into()));
        assert!(!editor.has_live_state());
        assert!(editor.draft.draft.is_none());
        assert!(editor.draft.body.text().is_empty());

        let mut caps = Capabilities {
            schema: desk_protocol::CAPABILITIES_SCHEMA,
            items: Default::default(),
            ..Default::default()
        };
        caps.items.insert(
            CapabilityId::PersonalAssistReplyStyle.id().into(),
            CapabilityState::Available,
        );
        let probe = editor.begin_capability_refetch();
        assert!(editor.finish_capability_refetch(&probe, true, Some(&caps)));
        assert!(!editor.is_capability_blocked());
        assert!(editor.style.is_none());
        assert!(!editor.can_apply());
        assert!(!editor.can_create());
    }

    #[test]
    fn http_503_access_lost_discards_open_draft_and_styled_state() {
        let gate = desk_protocol::SessionGate::open();
        let mut editor = Editor {
            entered: true,
            draft: applied(),
            style: Some(style_for("a")),
            owner: Some(style_for("a")),
            connected: Some((gate.clone(), gate.connection_cycle())),
            ..Default::default()
        };
        editor.input = filled("작성 중 예문");
        let at = version(&editor.draft);
        let origin = (gate.clone(), gate.connection_cycle());
        settle(
            &mut editor,
            Some(&gate),
            origin,
            &at,
            Err(PersonalDraftError::AccessLost),
        );
        assert!(editor.style.is_none());
        assert!(editor.draft.draft.is_none());
        assert!(editor.draft.body.text().is_empty());
        assert!(editor.draft.request.text().is_empty());
        assert!(editor.input.text().is_empty());
        assert!(!editor.draft.opened);
        assert!(!editor.failed);
        assert!(editor.matches_gate(&gate));
    }
}
