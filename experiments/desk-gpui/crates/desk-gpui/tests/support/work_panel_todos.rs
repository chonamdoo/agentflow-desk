use std::time::Duration;

use serde_json::{Value, json};

use super::{Provider, SIDE_PANEL_MIN_WINDOW, Server, Stage, World, check};
use crate::DeskApp;
use crate::diff_pane::InspectorTab;
use crate::thread_pane::ThreadRoleKind;
use crate::todo_section::{TodoEvent, TodoField, TodoMove, TodoSection, TodoView};

const ASK: &str = "할 일을 적어 줘";
const TITLE: &str = "신청 화면 확인";
const RULE: &str = "모집 기간은 그대로 두기";
const PROOF: &str = "검사 통과";
const ELSEWHERE: &str = "포스터 올리기";
const LEFT: &str = "안내 문자 보내기";
const DRAFT: &str = "쓰던 글";

pub(super) fn write_rules(provider: &Provider) {
    provider.rule(
        "80-todos",
        ASK,
        json!([{"todos": [
            {"content": "자리 계산", "status": "completed", "activeForm": "자리 계산"},
            {"content": "화면에 표시", "status": "pending", "activeForm": "화면에 표시"}
        ]}]),
        "할 일을 적어 뒀어요.",
    );
}

fn todo(app: &DeskApp, cx: &gpui::App) -> TodoView {
    let panel = app.diff_pane.read(cx).work_panel.read(cx);
    panel.todo.read(cx).view().clone()
}

fn status_of(app: &DeskApp, cx: &gpui::App, title: &str) -> Option<String> {
    let items = todo(app, cx).items;
    items
        .into_iter()
        .find(|item| item.title == title)
        .map(|item| item.status)
}

fn press_todo(
    stage: &mut Stage<'_>,
    id: &str,
    act: impl FnOnce(&mut TodoSection, &mut gpui::Context<TodoSection>),
) -> Result<(), String> {
    let section = stage.read(|app, cx| app.diff_pane.read(cx).work_panel.read(cx).todo.clone())?;
    stage.press(id, move |_, cx| section.update(cx, act))
}

fn press_row(stage: &mut Stage<'_>, title: &str) -> Result<(), String> {
    let items = stage.read(|app, cx| todo(app, cx).items)?;
    let item = items
        .into_iter()
        .find(|item| item.title == title)
        .ok_or_else(|| format!("no {title} in the list"))?;
    let row = format!("todo-row-{}", item.id);
    press_todo(stage, &row, move |todo, cx| todo.toggle_item(&item.id, cx))
}

fn press_move(stage: &mut Stage<'_>, id: &str, to: TodoMove) -> Result<(), String> {
    press_todo(stage, id, move |todo, cx| todo.move_item(to, None, cx))
}

#[cfg(feature = "gallery-observe")]
fn type_todo(stage: &mut Stage<'_>, field: TodoField, words: &str) -> Result<(), String> {
    match field {
        TodoField::Title => {}
        TodoField::Rule => stage.press("todo-rule", |_, _| {})?,
        TodoField::Proof => stage.press("todo-proof", |_, _| {})?,
    }
    stage.type_words("", words)
}

#[cfg(not(feature = "gallery-observe"))]
fn type_todo(stage: &mut Stage<'_>, field: TodoField, words: &str) -> Result<(), String> {
    let words = words.to_string();
    press_todo(stage, "", move |todo, cx| todo.write(field, words, cx))
}

fn saved(server: &Server<'_>, session: &str) -> Vec<Value> {
    let path = format!("/api/sessions/{session}/work-items");
    let answer = server.ok("GET", &path, None);
    answer["workItems"].as_array().cloned().unwrap_or_default()
}

fn saved_as(server: &Server<'_>, session: &str, title: &str, wanted: Value) -> bool {
    saved(server, session).iter().any(|item| {
        item["title"] == title
            && wanted
                .as_object()
                .into_iter()
                .flatten()
                .all(|(key, value)| item[key] == *value)
    })
}

async fn reaches(
    stage: &mut Stage<'_>,
    server: &Server<'_>,
    session: &str,
    title: &str,
    status: &str,
) -> Result<(), String> {
    stage
        .until(&format!("{title}: {status} on screen"), |app, cx| {
            status_of(app, cx, title).as_deref() == Some(status)
        })
        .await?;
    check(
        saved_as(server, session, title, json!({"status": status})),
        &format!("the server must keep {title} as {status}"),
    )?;
    check(
        stage
            .read(|app, cx| app.thread_pane.read(cx).visible_work_items() == todo(app, cx).items)?,
        "the bar above the composer and the panel must show the same list",
    )
}

pub(super) async fn todos_live_in_the_panel(
    stage: &mut Stage<'_>,
    world: &World<'_>,
) -> Result<(), String> {
    stage.open(&world.plain).await?;
    the_card_opens_the_list(stage, world).await?;
    an_item_is_added_and_finished(stage, world).await?;
    a_change_from_another_device_arrives(stage, world).await?;
    the_list_survives_leaving_and_coming_back(stage, world).await?;
    what_is_left_can_be_continued(stage, world).await
}

async fn the_card_opens_the_list(stage: &mut Stage<'_>, world: &World<'_>) -> Result<(), String> {
    stage.sends_as_typed(world, &world.plain, ASK).await?;
    stage
        .until("the list the AI wrote", |app, cx| {
            todo(app, cx).plan.is_some()
        })
        .await?;
    let card = stage.read(|app, cx| {
        let items = &app.thread_pane.read(cx).items;
        items
            .iter()
            .position(|item| matches!(item.role_kind, ThreadRoleKind::TodoList(_)))
    })?;
    let open = format!("thread-todo-open-{}", card.ok_or("no list card")?);
    check(
        saved(&world.server, &world.plain).is_empty(),
        "a list the AI wrote is not saved as the conversation's own",
    )?;
    stage.resize(SIDE_PANEL_MIN_WINDOW - 1.0).await?;
    for shown in [true, false] {
        stage.press(&open, |app, cx| app.open_todo_list(cx))?;
        check(
            stage.read(|app, cx| app.folded_work_list_visible(cx))? == shown,
            "the card must open and close the list in a narrow window",
        )?;
    }
    stage.toggle_panel()?;
    stage.press("inspector-tab-work", |app, cx| {
        app.diff_pane
            .update(cx, |pane, cx| pane.pick_tab(InspectorTab::Work, cx));
    })?;
    stage.header_button_leads_to_the_changes_and_back()?;
    stage.shows(&["todo-add"], &[])?;
    stage.capture("0-todos-in-a-narrow-window")?;
    stage.toggle_panel()?;
    stage.resize(1440.0).await?;
    stage.press(&open, |app, cx| app.open_todo_list(cx))?;
    check(
        stage.read(|app, cx| app.right_panel_visible(cx))?,
        "the card must open the panel",
    )?;
    stage.shows(
        &["todo-fold", "todo-add", "할 일 1/2", "나눈 작업이 없어요"],
        &["todo-row-", "todo-continue"],
    )?;
    stage.capture("0-todos-written-by-the-ai")
}

async fn an_item_is_added_and_finished(
    stage: &mut Stage<'_>,
    world: &World<'_>,
) -> Result<(), String> {
    let (server, session) = (&world.server, world.plain.as_str());
    let toggle = |todo: &mut TodoSection, cx: &mut gpui::Context<TodoSection>| {
        todo.toggle_form(None, cx);
    };
    press_todo(stage, "todo-add", toggle)?;
    press_todo(stage, "todo-save", |todo, cx| todo.save(None, cx))?;
    press_todo(stage, "todo-add", toggle)?;
    stage.shows(&["todo-add"], &["todo-title"])?;
    press_todo(stage, "todo-add", toggle)?;
    type_todo(stage, TodoField::Title, TITLE)?;
    type_todo(stage, TodoField::Rule, RULE)?;
    stage.capture("0-todos-adding")?;
    press_todo(stage, "todo-save", |todo, cx| todo.save(None, cx))?;
    reaches(stage, server, session, TITLE, "open").await?;
    check(
        saved(server, session).len() == 1
            && saved_as(server, session, TITLE, json!({"verbatimConstraint": RULE})),
        "one press saves one item with its rule",
    )?;
    stage.shows(&["할 일 0/1"], &["todo-title"])?;

    press_row(stage, TITLE)?;
    stage.shows(&[RULE, "todo-proof", "todo-start", "todo-drop"], &[])?;
    press_move(stage, "todo-done", TodoMove::Done)?;
    stage
        .cx
        .background_executor()
        .timer(Duration::from_millis(400))
        .await;
    check(
        saved_as(server, session, TITLE, json!({"status": "open"})),
        "nothing is finished without its proof",
    )?;
    press_move(stage, "todo-start", TodoMove::Start)?;
    reaches(stage, server, session, TITLE, "in_progress").await?;
    press_row(stage, TITLE)?;
    stage.shows(&["todo-block"], &["todo-start"])?;
    press_move(stage, "todo-block", TodoMove::Block)?;
    reaches(stage, server, session, TITLE, "blocked").await?;
    press_row(stage, TITLE)?;
    type_todo(stage, TodoField::Proof, PROOF)?;
    stage.capture("0-todos-proof")?;
    press_move(stage, "todo-done", TodoMove::Done)?;
    reaches(stage, server, session, TITLE, "verified_done").await?;
    check(
        saved_as(server, session, TITLE, json!({"evidenceRef": PROOF})),
        "the server must keep the proof",
    )?;
    stage.shows(&["할 일 1/1"], &["todo-continue"])
}

async fn a_change_from_another_device_arrives(
    stage: &mut Stage<'_>,
    world: &World<'_>,
) -> Result<(), String> {
    let (server, session) = (&world.server, world.plain.as_str());
    let path = format!("/api/sessions/{session}/work-items");
    server.ok("POST", &path, Some(json!({"title": ELSEWHERE})));
    reaches(stage, server, session, ELSEWHERE, "open").await?;
    press_row(stage, ELSEWHERE)?;
    press_move(stage, "todo-drop", TodoMove::Drop)?;
    reaches(stage, server, session, ELSEWHERE, "dropped_by_user").await?;
    let history = server.ok("GET", &format!("{path}/history"), None);
    let recorded = history["history"].as_array().map_or(0, Vec::len);
    stage
        .until("every recorded change", |app, cx| {
            recorded == 6 && todo(app, cx).changes.len() == recorded
        })
        .await?;
    press_todo(stage, "todo-changes", |todo, cx| todo.toggle_changes(cx))?;
    stage.shows(
        &[
            &format!("더함 · {TITLE}"),
            &format!("진행 · {TITLE}"),
            &format!("막힘 · {TITLE}"),
            &format!("완료 · {TITLE}"),
            &format!("뺌 · {ELSEWHERE}"),
            "할 일 1/1",
        ],
        &[],
    )?;
    stage.capture("0-todos-changes")
}

async fn the_list_survives_leaving_and_coming_back(
    stage: &mut Stage<'_>,
    world: &World<'_>,
) -> Result<(), String> {
    let before = stage.read(|app, cx| todo(app, cx).items)?;
    stage.open(&world.helper).await?;
    stage
        .until("another conversation has its own empty list", |app, cx| {
            let view = todo(app, cx);
            view.session == world.helper && view.items.is_empty() && view.changes.is_empty()
        })
        .await?;
    stage.open(&world.plain).await?;
    stage
        .until("the same list again", |app, cx| {
            todo(app, cx).items == before
        })
        .await
}

async fn what_is_left_can_be_continued(
    stage: &mut Stage<'_>,
    world: &World<'_>,
) -> Result<(), String> {
    let (server, session) = (&world.server, world.plain.as_str());
    let path = format!("/api/sessions/{session}/work-items");
    server.ok("POST", &path, Some(json!({"title": LEFT})));
    reaches(stage, server, session, LEFT, "open").await?;
    stage.update(|app, cx| {
        app.thread_pane.update(cx, |pane, _| {
            pane.composer.clear();
            pane.composer.replace_text_in_range(None, DRAFT);
        });
    })?;
    stage.press("todo-continue", |app, cx| {
        app.on_todo_event(&TodoEvent::Continue, cx);
    })?;
    stage
        .until("what is left written in the composer", |app, cx| {
            let pane = app.thread_pane.read(cx);
            let text = pane.composer.text();
            text.starts_with(DRAFT)
                && text.contains(LEFT)
                && !text.contains(TITLE)
                && !text.contains(ELSEWHERE)
        })
        .await?;
    stage.update(|app, cx| {
        app.thread_pane.update(cx, |pane, _| pane.composer.clear());
        app.right_panel.set_diff_open(false);
        app.diff_manual_override = None;
        cx.notify();
    })
}
