use super::*;
use crate::composer::{ComposerAttachment, clipboard_attachments_dir};
use crate::thread_pane::chat_send::{SendFailure, SendIntent};
use crate::thread_pane::{ThreadItemView, ThreadPane, ThreadRoleKind};

struct Desk {
    pane: Entity<ThreadPane>,
    sent: Arc<Mutex<Vec<Arc<SendIntent>>>>,
    stops: Arc<AtomicU64>,
}

pub(super) fn verify(cx: &mut AsyncApp) -> Result<(), String> {
    cx.update(|cx| {
        a_stop_pressed_while_sending_also_stops_that_message(cx)?;
        a_failed_send_does_not_stop_a_later_answer(cx)?;
        for (typed, shown) in [
            ("second", "second"),
            (
                "로그예요  \n\n\n이 그림 고쳐줘",
                "로그예요\n\n이 그림 고쳐줘",
            ),
        ] {
            trying_again_keeps_the_files_of_a_waiting_message(cx, typed, shown)?;
        }
        a_cancelled_message_does_not_lend_its_files_to_the_next(cx)
    })
    .map_err(|e| e.to_string())?
}

fn a_stop_pressed_while_sending_also_stops_that_message(cx: &mut App) -> Result<(), String> {
    let desk = Desk::answering(cx);
    let id = desk.send(cx, "second", Vec::new())?;
    desk.pane.update(cx, |pane, cx| pane.press_stop(cx));
    ensure(desk.stops() == 1, "the running answer was not stopped")?;
    desk.finish(cx, id, Ok(()));
    ensure(
        desk.stops() == 2,
        "a message still being sent when stop was pressed was left to run",
    )?;
    let id = desk.send(cx, "third", Vec::new())?;
    desk.finish(cx, id, Ok(()));
    ensure(desk.stops() == 2, "an old stop also stopped a new message")
}

fn a_failed_send_does_not_stop_a_later_answer(cx: &mut App) -> Result<(), String> {
    let desk = Desk::answering(cx);
    let id = desk.send(cx, "second", Vec::new())?;
    desk.pane.update(cx, |pane, cx| pane.press_stop(cx));
    desk.finish(cx, id, Err(SendFailure::Unknown));
    let id = desk.send(cx, "third", Vec::new())?;
    desk.finish(cx, id, Ok(()));
    ensure(
        desk.stops() == 1,
        "a stop for a failed message stopped the next one",
    )
}

fn pasted_file(name: &str) -> Result<ComposerAttachment, String> {
    let folder = clipboard_attachments_dir();
    fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let path = folder.join(format!("clipboard-{name}-{}.txt", std::process::id()));
    fs::write(&path, "log").map_err(|e| e.to_string())?;
    ComposerAttachment::from_path(&path)
}

fn a_cancelled_message_does_not_lend_its_files_to_the_next(cx: &mut App) -> Result<(), String> {
    let (old, new) = (pasted_file("cancelled")?, pasted_file("next")?);
    let shown = |id: &str, badge: &str| ThreadItemView {
        id: id.into(),
        badge: badge.into(),
        role_kind: ThreadRoleKind::User,
        body: "second\n📎 clipboard.txt".into(),
        meta: None,
        error_summary: None,
        file_evidence: None,
        genui_blocks: None,
    };
    let desk = Desk::answering(cx);
    let id = desk.send(cx, "second", vec![old.clone()])?;
    desk.finish(cx, id, Ok(()));
    desk.show(cx, vec![shown("user-2", "대기 중")]);
    let kept_while_waiting = old.path.exists();
    desk.show(cx, vec![shown("user-2", "보내지 않음")]);
    let left_behind = old.path.exists();
    let id = desk.send(cx, "second", vec![new.clone()])?;
    desk.finish(cx, id, Ok(()));
    desk.show(
        cx,
        vec![shown("user-2", "보내지 않음"), shown("user-3", "대기 중")],
    );
    let retried = desk.fail_and_retry(cx, "user-3", "second")?;
    desk.finish(cx, retried.id, Ok(()));
    desk.pane
        .update(cx, |pane, _| pane.reset_working_tracking());
    for path in [&old.path, &new.path] {
        if path.exists() {
            fs::remove_file(path).map_err(|e| e.to_string())?;
        }
    }
    ensure(kept_while_waiting, "a waiting message lost its file")?;
    ensure(!left_behind, "a cancelled message left its file behind")?;
    ensure(
        retried.content.files == [new],
        "trying again sent the files of a cancelled message",
    )
}

fn trying_again_keeps_the_files_of_a_waiting_message(
    cx: &mut App,
    typed: &str,
    shown: &str,
) -> Result<(), String> {
    let file = pasted_file("waiting")?;
    let path = file.path.clone();
    let desk = Desk::answering(cx);
    let id = desk.send(cx, typed, vec![file.clone()])?;
    desk.finish(cx, id, Ok(()));
    let kept_while_waiting = path.exists();
    let retried = desk.fail_and_retry(cx, "user-2", shown)?;
    let kept_after_start = path.exists();
    desk.finish(cx, retried.id, Ok(()));
    desk.pane
        .update(cx, |pane, _| pane.reset_working_tracking());
    let left_behind = path.exists();
    if left_behind {
        fs::remove_file(&path).map_err(|e| e.to_string())?;
    }
    ensure(
        kept_while_waiting && kept_after_start,
        "a file was removed before its message ran",
    )?;
    ensure(
        retried.id != id
            && retried.content.text.as_ref() == shown
            && retried.content.files == [file],
        "trying again lost the message or its file",
    )?;
    ensure(!left_behind, "a finished file was left in the folder")
}

impl Desk {
    fn answering(cx: &mut App) -> Self {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let stops = Arc::new(AtomicU64::new(0));
        let (outgoing, stopped) = (Arc::clone(&sent), Arc::clone(&stops));
        let pane = cx.new(|cx| {
            let mut pane = ThreadPane::new(
                cx,
                Arc::new(move |intent| outgoing.lock().expect("sent").push(intent)),
                Arc::new(move || {
                    stopped.fetch_add(1, Ordering::SeqCst);
                }),
                Arc::new(|| panic!("the whole conversation was stopped")),
            );
            pane.set_send_connection(1, Arc::from("waiting"));
            pane.begin_session_load("waiting");
            pane.displayed_session_id = Some("waiting".into());
            pane.session_status = "active".into();
            pane.sync_last_user_prompt(Some(("user-1".into(), "first".into())));
            pane
        });
        Self { pane, sent, stops }
    }

    fn send(
        &self,
        cx: &mut App,
        text: &str,
        files: Vec<ComposerAttachment>,
    ) -> Result<u64, String> {
        self.pane.update(cx, |pane, cx| {
            pane.composer.replace_text_in_range(None, text);
            pane.pending_attachments = files;
            pane.trigger_send(cx);
        });
        let sent = self.sent.lock().map_err(|e| e.to_string())?;
        sent.last()
            .filter(|intent| intent.content.text.as_ref() == text)
            .map(|intent| intent.id)
            .ok_or_else(|| format!("{text} was not sent"))
    }

    fn show(&self, cx: &mut App, items: Vec<ThreadItemView>) {
        self.pane.update(cx, |pane, _| {
            pane.set_items("waiting".into(), items);
        });
    }

    fn fail_and_retry(
        &self,
        cx: &mut App,
        item: &str,
        shown: &str,
    ) -> Result<Arc<SendIntent>, String> {
        self.pane.update(cx, |pane, cx| {
            pane.sync_last_user_prompt(Some((item.into(), shown.into())));
            pane.session_status = "failed".into();
            pane.press_retry(cx);
        });
        self.sent
            .lock()
            .map_err(|e| e.to_string())?
            .last()
            .cloned()
            .ok_or_else(|| "nothing was sent".to_string())
    }

    fn finish(&self, cx: &mut App, id: u64, result: Result<(), SendFailure>) {
        self.pane.update(cx, |pane, cx| {
            pane.finish_send(id, result, cx);
        });
    }

    fn stops(&self) -> u64 {
        self.stops.load(Ordering::SeqCst)
    }
}
