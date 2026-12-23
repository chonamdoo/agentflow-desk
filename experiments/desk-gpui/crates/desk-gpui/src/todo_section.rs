use std::collections::HashMap;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use desk_protocol::todo_items::{NewTodo, TodoChange};
use desk_protocol::transcript::SessionWorkItem;
use gpui::{
    App, ClickEvent, Context, Div, ElementId, EventEmitter, FocusHandle, FontWeight, Hsla,
    InteractiveElement, IntoElement, ParentElement, Render, SharedString, Stateful,
    StatefulInteractiveElement, Styled, Window, div, prelude::*, px, rgb,
};

use crate::icons::{IconName, icon_svg};
use crate::session_question_card::SessionQuestionTextInput;
use crate::theme::{ThemeMode, ThemePalette, component_size, space, type_scale};
use crate::todo_list::{STEP_MARK_SIZE, TodoList, TodoState, step_mark};
use crate::ui_components::{
    render_fixed_wrap_row_tight, render_primary_button, render_secondary_button,
};
use crate::work_panel::{
    fact, fold_icon, lane_list, lane_row, problem_text, secondary_text, section, section_label,
};

pub const ROWS_SHOWN: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TodoMove {
    Done,
    Start,
    Block,
    Drop,
}

impl TodoMove {
    pub const fn status(self) -> &'static str {
        match self {
            Self::Done => "verified_done",
            Self::Start => "in_progress",
            Self::Block => "blocked",
            Self::Drop => "dropped_by_user",
        }
    }

    const fn id(self) -> &'static str {
        match self {
            Self::Done => "todo-done",
            Self::Start => "todo-start",
            Self::Block => "todo-block",
            Self::Drop => "todo-drop",
        }
    }

    const fn label_ko(self) -> &'static str {
        match self {
            Self::Done => "완료",
            Self::Start => "진행",
            Self::Block => "막힘",
            Self::Drop => "빼기",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TodoEvent {
    Add {
        session: String,
        todo: NewTodo,
    },
    Move {
        session: String,
        item: String,
        to: TodoMove,
        proof: Option<String>,
    },
    Continue,
    ReloadChanges,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TodoView {
    pub session: String,
    pub items: Vec<SessionWorkItem>,
    pub plan: Option<Arc<TodoList>>,
    pub changes: Vec<TodoChange>,
    pub changes_error: Option<String>,
    pub read_only: bool,
    pub running: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TodoLine {
    id: Option<String>,
    text: String,
    state: TodoState,
    label: Option<&'static str>,
    dropped: bool,
}

impl TodoLine {
    fn from_item(item: &SessionWorkItem) -> Self {
        let (state, label) = match item.status.as_str() {
            "in_progress" => (TodoState::Running, Some("진행 중")),
            "blocked" => (TodoState::Stopped, Some("막힘")),
            "verified_done" => (TodoState::Done, Some("완료")),
            "dropped_by_user" => (TodoState::Pending, Some("뺌")),
            _ => (TodoState::Pending, None),
        };
        Self {
            id: Some(item.id.clone()),
            text: item.title.clone(),
            state,
            label,
            dropped: item.status == "dropped_by_user",
        }
    }

    const fn rank(&self) -> u8 {
        match (self.dropped, self.state) {
            (true, _) => 4,
            (false, TodoState::Stopped) => 0,
            (false, TodoState::Running) => 1,
            (false, TodoState::Pending) => 2,
            (false, TodoState::Done) => 3,
        }
    }
}

impl TodoView {
    fn lines(&self) -> Vec<TodoLine> {
        if self.items.is_empty() {
            let entries = self.plan.iter().flat_map(|plan| &plan.entries);
            return entries
                .map(|entry| TodoLine {
                    id: None,
                    text: entry.text.clone(),
                    state: entry.state,
                    label: entry.state.label_ko(),
                    dropped: false,
                })
                .collect();
        }
        let mut items: Vec<_> = self.items.iter().collect();
        items.sort_by_key(|item| (item.origin_turn_seq, &item.created_at, &item.id));
        items.into_iter().map(TodoLine::from_item).collect()
    }

    fn item(&self, id: &str) -> Option<&SessionWorkItem> {
        self.items.iter().find(|item| item.id == id)
    }

    fn can_continue(&self) -> bool {
        !self.read_only && !self.running && self.items.iter().any(SessionWorkItem::is_open)
    }
}

fn title_of(lines: &[TodoLine]) -> String {
    let live = lines.iter().filter(|line| !line.dropped);
    let total = live.clone().count();
    if total == 0 {
        return "할 일".to_string();
    }
    let done = live.filter(|line| line.state == TodoState::Done).count();
    format!("할 일 {done}/{total}")
}

fn most_urgent(lines: Vec<TodoLine>, reading: Option<&str>) -> Vec<TodoLine> {
    let mut order: Vec<usize> = (0..lines.len()).collect();
    order.sort_by_key(|&index| {
        let line = &lines[index];
        let read = reading.is_some() && line.id.as_deref() == reading;
        (!read, line.rank())
    });
    order.truncate(ROWS_SHOWN);
    lines
        .into_iter()
        .enumerate()
        .filter(|(index, _)| order.contains(index))
        .map(|(_, line)| line)
        .collect()
}

fn change_line(change: &TodoChange) -> String {
    let verb = match (change.action.as_str(), change.to_status.as_deref()) {
        ("created", _) => "더함",
        ("transitioned", Some("in_progress")) => "진행",
        ("transitioned", Some("blocked")) => "막힘",
        ("transitioned", Some("verified_done")) => "완료",
        ("transitioned", Some("dropped_by_user")) => "뺌",
        ("transitioned", Some("open")) => "다시 엶",
        _ => "고침",
    };
    format!("{verb} · {}", change.title)
}

fn new_key() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    format!("mac-todo-{:x}-{nanos:x}", std::process::id())
}

fn typed(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TodoField {
    Title,
    Rule,
    Proof,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Saving {
    Item(NewTodo),
    Move { item: String, to: TodoMove },
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct TodoForm {
    adding: bool,
    title: String,
    rule: String,
    key: Option<String>,
    open_item: Option<String>,
    proof: String,
    show_all: bool,
    changes_open: bool,
    saving: Option<Saving>,
    error: Option<String>,
}

impl TodoForm {
    fn settle(&mut self, saved: &Saving) {
        match saved {
            Saving::Item(todo) => {
                self.show_all = true;
                if typed(&self.title).as_ref() == Some(&todo.title)
                    && typed(&self.rule) == todo.rule
                {
                    self.title.clear();
                    self.rule.clear();
                    self.key = None;
                    self.adding = false;
                }
            }
            Saving::Move { item, .. } => {
                if self.open_item.as_ref() == Some(item) {
                    self.open_item = None;
                    self.proof.clear();
                }
            }
        }
    }
}

struct Refocus {
    from: Option<FocusHandle>,
    to: FocusHandle,
}

pub struct TodoSection {
    theme_mode: ThemeMode,
    view: TodoView,
    forms: HashMap<String, TodoForm>,
    folded: bool,
    title_focus: FocusHandle,
    rule_focus: FocusHandle,
    proof_focus: FocusHandle,
    add_focus: FocusHandle,
    row_focus: FocusHandle,
    focus_row: Option<String>,
    acted_from: Option<FocusHandle>,
    refocus: Option<Refocus>,
}

impl EventEmitter<TodoEvent> for TodoSection {}

impl TodoSection {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let stop = || cx.focus_handle().tab_stop(true);
        Self {
            theme_mode: ThemeMode::Dark,
            view: TodoView::default(),
            forms: HashMap::new(),
            folded: false,
            title_focus: stop(),
            rule_focus: stop(),
            proof_focus: stop(),
            add_focus: stop(),
            row_focus: stop(),
            focus_row: None,
            acted_from: None,
            refocus: None,
        }
    }

    pub fn set_theme(&mut self, mode: ThemeMode, cx: &mut Context<Self>) {
        if self.theme_mode != mode {
            self.theme_mode = mode;
            cx.notify();
        }
    }

    pub fn set_view(&mut self, view: TodoView, cx: &mut Context<Self>) {
        if self.view == view {
            return;
        }
        if self.view.session != view.session {
            self.forms.retain(|_, form| *form != TodoForm::default());
            self.focus_row = None;
            self.refocus = None;
            self.acted_from = None;
        }
        self.view = view;
        cx.notify();
    }

    #[cfg(feature = "test-support")]
    pub fn view(&self) -> &TodoView {
        &self.view
    }

    fn form(&self) -> TodoForm {
        self.forms
            .get(&self.view.session)
            .cloned()
            .unwrap_or_default()
    }

    fn form_mut(&mut self) -> &mut TodoForm {
        self.forms.entry(self.view.session.clone()).or_default()
    }

    pub fn toggle_fold(&mut self, cx: &mut Context<Self>) {
        self.folded = !self.folded;
        cx.notify();
    }

    pub fn unfold(&mut self, cx: &mut Context<Self>) {
        self.folded = false;
        cx.notify();
    }

    pub fn toggle_form(&mut self, from: Option<FocusHandle>, cx: &mut Context<Self>) {
        let form = self.form_mut();
        form.adding = !form.adding;
        form.open_item = None;
        form.error = None;
        let opens = form.adding;
        self.refocus = opens.then(|| Refocus {
            from,
            to: self.title_focus.clone(),
        });
        cx.notify();
    }

    pub fn toggle_item(&mut self, id: &str, cx: &mut Context<Self>) {
        let form = self.form_mut();
        let closes = form.open_item.as_deref() == Some(id);
        form.open_item = (!closes).then(|| id.to_string());
        form.proof.clear();
        form.error = None;
        self.focus_row = Some(id.to_string());
        cx.notify();
    }

    pub fn toggle_all(&mut self, cx: &mut Context<Self>) {
        let form = self.form_mut();
        form.show_all = !form.show_all;
        cx.notify();
    }

    pub fn toggle_changes(&mut self, cx: &mut Context<Self>) {
        let form = self.form_mut();
        form.changes_open = !form.changes_open;
        cx.notify();
    }

    pub fn write(&mut self, field: TodoField, text: String, cx: &mut Context<Self>) {
        let form = self.form_mut();
        match field {
            TodoField::Title => form.title = text,
            TodoField::Rule => form.rule = text,
            TodoField::Proof => form.proof = text,
        }
        if field != TodoField::Proof {
            form.key = None;
        }
        cx.notify();
    }

    pub fn save(&mut self, from: Option<FocusHandle>, cx: &mut Context<Self>) {
        let session = self.view.session.clone();
        let form = self.form_mut();
        let Some(title) = typed(&form.title).filter(|_| form.saving.is_none()) else {
            return;
        };
        let todo = NewTodo {
            title,
            rule: typed(&form.rule),
            idempotency_key: form.key.get_or_insert_with(new_key).clone(),
        };
        form.saving = Some(Saving::Item(todo.clone()));
        form.error = None;
        self.acted_from = from;
        cx.emit(TodoEvent::Add { session, todo });
        cx.notify();
    }

    pub fn move_item(&mut self, to: TodoMove, from: Option<FocusHandle>, cx: &mut Context<Self>) {
        let session = self.view.session.clone();
        let form = self.form_mut();
        let proof = typed(&form.proof).filter(|_| to == TodoMove::Done);
        let unproven = to == TodoMove::Done && proof.is_none();
        let Some(item) = form
            .open_item
            .clone()
            .filter(|_| form.saving.is_none() && !unproven)
        else {
            return;
        };
        form.saving = Some(Saving::Move {
            item: item.clone(),
            to,
        });
        form.error = None;
        self.acted_from = from;
        cx.emit(TodoEvent::Move {
            session,
            item,
            to,
            proof,
        });
        cx.notify();
    }

    pub fn finish(&mut self, session: &str, result: Result<(), String>, cx: &mut Context<Self>) {
        let Some(form) = self.forms.get_mut(session) else {
            return;
        };
        let saving = form.saving.take();
        if let Err(message) = result {
            form.error = Some(message);
            cx.notify();
            return;
        }
        let Some(saved) = saving else {
            return;
        };
        form.settle(&saved);
        let to = match saved {
            Saving::Item(_) => &self.add_focus,
            Saving::Move { .. } => &self.row_focus,
        };
        self.refocus = (session == self.view.session).then(|| Refocus {
            from: self.acted_from.take(),
            to: to.clone(),
        });
        cx.notify();
    }

    fn settle_focus(&mut self, window: &mut Window, cx: &App) {
        if let Some(refocus) = self.refocus.take()
            && window.focused(cx) == refocus.from
        {
            refocus.to.focus(window);
        }
    }

    fn render_header(
        &self,
        title: String,
        adding: bool,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let fold = lane_row("todo-fold", false, true, palette)
            .flex_1()
            .child(fold_icon(!self.folded, palette))
            .child(section_label(palette).px_0().child(title))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_fold(cx)));
        let (icon, label) = if adding {
            (IconName::Close, "닫기")
        } else {
            (IconName::Plus, "추가")
        };
        let add = (!self.folded && !self.view.read_only).then(|| {
            lane_row("todo-add", false, true, palette)
                .w_auto()
                .flex_shrink_0()
                .track_focus(&self.add_focus)
                .gap(px(space::S1U))
                .child(icon_svg(
                    icon,
                    component_size::ICON_SM,
                    Hsla::from(rgb(palette.fg2)),
                ))
                .child(
                    section_label(palette)
                        .px_0()
                        .whitespace_nowrap()
                        .child(label),
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    let from = window.focused(cx);
                    this.toggle_form(from, cx);
                }))
        });
        div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(space::S2U))
            .child(fold)
            .children(add)
    }

    fn input(
        &self,
        id: &'static str,
        placeholder: &str,
        value: &str,
        field: TodoField,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> SessionQuestionTextInput {
        let focus = match field {
            TodoField::Title => &self.title_focus,
            TodoField::Rule => &self.rule_focus,
            TodoField::Proof => &self.proof_focus,
        };
        let (typing, submitting) = (cx.weak_entity(), cx.weak_entity());
        let from = focus.clone();
        let owner = match field {
            TodoField::Proof => self.form().open_item.unwrap_or_default(),
            TodoField::Title | TodoField::Rule => self.view.session.clone(),
        };
        SessionQuestionTextInput {
            id: id.into(),
            state_id: SharedString::from(format!("{id}-{owner}")).into(),
            focus_handle: focus.clone(),
            external_value: value.to_string(),
            placeholder: placeholder.to_string(),
            single_line: true,
            palette,
            on_change: Arc::new(move |text, cx| {
                let _ = typing.update(cx, |this, cx| this.write(field, text, cx));
            }),
            on_submit: Arc::new(move |cx| {
                let from = Some(from.clone());
                let _ = submitting.update(cx, |this, cx| match field {
                    TodoField::Title | TodoField::Rule => this.save(from, cx),
                    TodoField::Proof => this.move_item(TodoMove::Done, from, cx),
                });
            }),
            on_focus_ready: Arc::new(|_, _| {}),
        }
    }

    fn render_form(
        &self,
        form: &TodoForm,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let ready = form.saving.is_none() && typed(&form.title).is_some();
        let label = if matches!(form.saving, Some(Saving::Item(_))) {
            "저장하는 중…"
        } else {
            "저장"
        };
        section()
            .px(px(space::S2U))
            .child(self.input(
                "todo-title",
                "할 일",
                &form.title,
                TodoField::Title,
                palette,
                cx,
            ))
            .child(self.input(
                "todo-rule",
                "지킬 것 (선택)",
                &form.rule,
                TodoField::Rule,
                palette,
                cx,
            ))
            .child(render_fixed_wrap_row_tight().child(acts(
                render_primary_button("todo-save", label, palette, ready),
                ready,
                palette,
                cx.listener(|this, _, window, cx| {
                    let from = window.focused(cx);
                    this.save(from, cx);
                }),
            )))
    }

    fn render_line(
        &self,
        index: usize,
        line: &TodoLine,
        form: &TodoForm,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let id = line.id.clone();
        let open = id.is_some() && id == form.open_item;
        let ink = if line.state == TodoState::Pending {
            palette.fg2
        } else {
            palette.fg
        };
        let row_id: ElementId = match &id {
            Some(id) => SharedString::from(format!("todo-row-{id}")).into(),
            None => ("todo-plan", index).into(),
        };
        let mut row = lane_row(row_id, open, id.is_some(), palette)
            .items_start()
            .child(
                div()
                    .h(px(type_scale::LH_BODY))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .child(step_mark(line.state, palette, None)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(type_scale::BODY))
                    .line_height(px(type_scale::LH_BODY))
                    .text_color(rgb(ink))
                    .when(line.dropped, |text| text.line_through())
                    .child(line.text.clone()),
            )
            .children(line.label.map(|label| {
                secondary_text(palette)
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .line_height(px(type_scale::LH_BODY))
                    .child(label)
            }));
        if self.focus_row.is_some() && self.focus_row == id {
            row = row.track_focus(&self.row_focus);
        }
        if let Some(id) = id.clone() {
            row = row.on_click(cx.listener(move |this, _, _, cx| this.toggle_item(&id, cx)));
        }
        let details = id
            .filter(|_| open)
            .and_then(|id| self.view.item(&id))
            .map(|item| self.render_details(item, form, palette, cx));
        div()
            .w_full()
            .flex()
            .flex_col()
            .child(row)
            .children(details)
    }

    fn render_details(
        &self,
        item: &SessionWorkItem,
        form: &TodoForm,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let rule = item.verbatim_constraint.as_deref().and_then(typed);
        let proof = item.evidence_ref.as_deref().and_then(typed);
        let ended = match item.status.as_str() {
            "dropped_by_user" => Some("목록에서 뺐어요"),
            "verified_done" => Some("끝났어요"),
            _ => None,
        }
        .filter(|_| proof.is_none());
        let editable = item.is_open() && !self.view.read_only;
        section()
            .pl(px(STEP_MARK_SIZE + space::S2U + space::S2_5U))
            .pr(px(space::S2U))
            .pb(px(space::S2U))
            .children(rule.map(|rule| fact("지킬 것", rule, palette)))
            .children(proof.map(|proof| fact("근거", proof, palette)))
            .children(ended.map(|state| fact("상태", state.to_string(), palette)))
            .when(editable, |details| {
                details
                    .child(self.input(
                        "todo-proof",
                        "끝난 근거. 예: 검사 통과",
                        &form.proof,
                        TodoField::Proof,
                        palette,
                        cx,
                    ))
                    .child(self.render_moves(item, form, palette, cx))
            })
    }

    fn render_moves(
        &self,
        item: &SessionWorkItem,
        form: &TodoForm,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let moves = [
            TodoMove::Done,
            TodoMove::Start,
            TodoMove::Block,
            TodoMove::Drop,
        ];
        let idle = form.saving.is_none();
        render_fixed_wrap_row_tight().children(
            moves
                .into_iter()
                .filter(|to| to.status() != item.status)
                .map(|to| {
                    let saving = matches!(&form.saving, Some(Saving::Move { to: moving, .. }) if *moving == to);
                    let label = if saving {
                        "저장하는 중…"
                    } else {
                        to.label_ko()
                    };
                    let (button, enabled) = if to == TodoMove::Done {
                        let enabled = idle && typed(&form.proof).is_some();
                        let button = render_primary_button(to.id(), label, palette, enabled);
                        (button, enabled)
                    } else {
                        (render_secondary_button(to.id(), label, palette), idle)
                    };
                    acts(
                        button,
                        enabled,
                        palette,
                        cx.listener(move |this, _, window, cx| {
                            let from = window.focused(cx);
                            this.move_item(to, from, cx);
                        }),
                    )
                }),
        )
    }

    fn render_changes(
        &self,
        open: bool,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if let Some(error) = &self.view.changes_error {
            return Some(section().child(problem_text(error.clone(), palette)).child(
                div().px(px(space::S2U)).flex().child(acts(
                    render_secondary_button(
                        "todo-changes-reload",
                        "바뀐 기록 다시 불러오기",
                        palette,
                    ),
                    true,
                    palette,
                    cx.listener(|_, _, _, cx| cx.emit(TodoEvent::ReloadChanges)),
                )),
            ));
        }
        let count = self.view.changes.len();
        if count == 0 {
            return None;
        }
        let fold = lane_row("todo-changes", false, true, palette)
            .child(section_label(palette).px_0().flex_1().child("바뀐 기록"))
            .child(secondary_text(palette).child(count.to_string()))
            .child(fold_icon(open, palette))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_changes(cx)));
        let lines = open.then(|| {
            let newest_first = self.view.changes.iter().rev();
            newest_first.map(|change| {
                secondary_text(palette)
                    .w_full()
                    .px(px(space::S3U))
                    .child(change_line(change))
            })
        });
        Some(section().child(fold).children(lines.into_iter().flatten()))
    }
}

fn acts(
    button: Stateful<Div>,
    enabled: bool,
    palette: &'static ThemePalette,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    if !enabled {
        return button;
    }
    button
        .tab_index(0)
        .focus(|style| style.border_color(rgb(palette.ring)))
        .on_click(on_click)
}

impl Render for TodoSection {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.settle_focus(window, cx);
        let palette = ThemePalette::for_mode(self.theme_mode);
        let form = self.form();
        let lines = self.view.lines();
        let total = lines.len();
        let frame = section().child(self.render_header(title_of(&lines), form.adding, palette, cx));
        if self.folded {
            return frame;
        }
        let rows = if form.show_all {
            lines
        } else {
            let reading = form.open_item.as_ref().or(self.focus_row.as_ref());
            most_urgent(lines, reading.map(String::as_str))
        };
        let mut list = lane_list();
        for (index, line) in rows.iter().enumerate() {
            list = list.child(self.render_line(index, line, &form, palette, cx));
        }
        let more = (total > ROWS_SHOWN).then(|| {
            let label = if form.show_all {
                "접기".to_string()
            } else {
                format!("{}개 더 보기", total - ROWS_SHOWN)
            };
            lane_row("todo-more", false, true, palette)
                .child(fold_icon(form.show_all, palette))
                .child(
                    secondary_text(palette)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(label),
                )
                .on_click(cx.listener(|this, _, _, cx| this.toggle_all(cx)))
        });
        let continues = self.view.can_continue().then(|| {
            div().px(px(space::S2U)).flex().child(acts(
                render_secondary_button("todo-continue", "남은 할 일 이어서 하기", palette),
                true,
                palette,
                cx.listener(|_, _, _, cx| cx.emit(TodoEvent::Continue)),
            ))
        });
        frame
            .when(self.view.read_only, |frame| {
                frame.child(
                    secondary_text(palette)
                        .px(px(space::S2U))
                        .child("보관된 대화라 볼 수만 있어요."),
                )
            })
            .when(form.adding && !self.view.read_only, |frame| {
                frame.child(self.render_form(&form, palette, cx))
            })
            .children(form.error.clone().map(|error| problem_text(error, palette)))
            .when(total > 0, |frame| frame.child(list))
            .children(more)
            .children(continues)
            .children(self.render_changes(form.changes_open, palette, cx))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn item(id: &str, turn: i64, status: &str) -> SessionWorkItem {
        serde_json::from_value(json!({
            "id": id, "sessionId": "s-1", "originTurnSeq": turn, "title": id, "status": status
        }))
        .expect("work item")
    }

    fn ids(lines: &[TodoLine]) -> Vec<&str> {
        lines.iter().filter_map(|line| line.id.as_deref()).collect()
    }

    fn view(items: Vec<SessionWorkItem>) -> TodoView {
        TodoView {
            session: "s-1".into(),
            items,
            ..Default::default()
        }
    }

    #[test]
    fn rows_stay_in_the_order_they_were_added_and_dropped_ones_do_not_count() {
        let lines = view(vec![
            item("third", 3, "in_progress"),
            item("second", 2, "dropped_by_user"),
            item("first", 1, "verified_done"),
            item("fourth", 4, "open"),
        ])
        .lines();
        assert_eq!(ids(&lines), ["first", "second", "third", "fourth"]);
        assert_eq!(title_of(&lines), "할 일 1/3");
        assert_eq!(
            lines.iter().map(|line| line.label).collect::<Vec<_>>(),
            [Some("완료"), Some("뺌"), Some("진행 중"), None]
        );
        assert_eq!(title_of(&view(Vec::new()).lines()), "할 일");
    }

    #[test]
    fn a_long_list_keeps_what_needs_attention_and_the_row_being_read() {
        let items = vec![
            item("dropped", 1, "dropped_by_user"),
            item("done", 2, "verified_done"),
            item("waiting-1", 3, "open"),
            item("waiting-2", 4, "open"),
            item("waiting-3", 5, "open"),
            item("running", 6, "in_progress"),
            item("blocked", 7, "blocked"),
        ];
        let lines = view(items).lines();
        assert_eq!(
            ids(&most_urgent(lines.clone(), None)),
            ["waiting-1", "waiting-2", "waiting-3", "running", "blocked"]
        );
        assert_eq!(
            ids(&most_urgent(lines, Some("dropped"))),
            ["dropped", "waiting-1", "waiting-2", "running", "blocked"]
        );
    }

    #[test]
    fn the_list_an_ai_wrote_is_shown_only_until_the_conversation_has_its_own() {
        let plan = TodoList::from_item(
            &json!({"status": "in_progress", "todos": [
                {"text": "찾기", "status": "completed"},
                {"text": "고치기", "status": "in_progress"}
            ]}),
            false,
        )
        .map(Arc::new);
        let written = TodoView {
            plan: plan.clone(),
            ..view(Vec::new())
        };
        let lines = written.lines();
        assert_eq!(title_of(&lines), "할 일 1/2");
        assert!(lines.iter().all(|line| line.id.is_none()));
        assert!(!written.can_continue());
        let own = TodoView {
            plan,
            ..view(vec![item("mine", 1, "open")])
        };
        assert_eq!(ids(&own.lines()), ["mine"]);
        assert!(own.can_continue());
    }

    #[test]
    fn what_was_typed_while_saving_is_kept() {
        let todo = |title: &str| NewTodo {
            title: title.into(),
            rule: None,
            idempotency_key: "key".into(),
        };
        let typing = TodoForm {
            adding: true,
            title: " 문자 보내기 ".into(),
            open_item: Some("second".into()),
            proof: "검사 통과".into(),
            ..Default::default()
        };
        let mut saved = typing.clone();
        saved.settle(&Saving::Item(todo("문자 보내기")));
        assert!(!saved.adding && saved.title.is_empty());
        let mut changed = typing.clone();
        changed.settle(&Saving::Item(todo("문자")));
        assert!(changed.adding);
        assert_eq!(changed.title, typing.title);
        let moved = |item: &str| Saving::Move {
            item: item.into(),
            to: TodoMove::Start,
        };
        let mut other = typing.clone();
        other.settle(&moved("first"));
        assert_eq!(other, typing);
        let mut same = typing.clone();
        same.settle(&moved("second"));
        assert!(same.open_item.is_none() && same.proof.is_empty());
    }

    #[test]
    fn unfinished_items_continue_only_in_an_idle_conversation_that_can_change() {
        let base = view(vec![item("mine", 1, "blocked")]);
        assert!(base.can_continue());
        for (read_only, running) in [(true, false), (false, true)] {
            let held = TodoView {
                read_only,
                running,
                ..base.clone()
            };
            assert!(!held.can_continue(), "{read_only} {running}");
        }
        assert!(!view(vec![item("mine", 1, "verified_done")]).can_continue());
    }

    #[test]
    fn every_recorded_change_reads_as_one_line() {
        let line = |action: &str, to: Option<&str>| {
            change_line(&TodoChange {
                work_item_id: "wi".into(),
                action: action.into(),
                to_status: to.map(str::to_string),
                title: "검사 실행".into(),
            })
        };
        assert_eq!(line("created", Some("open")), "더함 · 검사 실행");
        for to in [
            TodoMove::Done,
            TodoMove::Start,
            TodoMove::Block,
            TodoMove::Drop,
        ] {
            assert_ne!(
                line("transitioned", Some(to.status())),
                "고침 · 검사 실행",
                "{to:?}"
            );
        }
        assert_eq!(line("updated", Some("open")), "고침 · 검사 실행");
        assert_eq!(line("a-new-action", None), "고침 · 검사 실행");
    }
}
