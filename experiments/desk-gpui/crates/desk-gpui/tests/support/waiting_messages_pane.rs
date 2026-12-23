use super::*;
use crate::composer::{ComposerAttachment, clipboard_attachments_dir};
use crate::thread_pane::ThreadPane;
use crate::thread_pane::chat_send::{SendFailure, SendIntent};

struct Desk {
    pane: Entity<ThreadPane>,
    sent: Arc<Mutex<Vec<Arc<SendIntent>>>>,
    stops: Arc<AtomicU64>,
}

pub(super) fn verify(cx: &mut AsyncApp) -> Result<(), String> {
    cx.update(|cx| {
        a_stop_pressed_while_sending_also_stops_that_message(cx)?;
        a_failed_send_does_not_stop_a_later_answer(cx)?;
        trying_again_keeps_the_files_of_a_waiting_message(cx)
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

fn trying_again_keeps_the_files_of_a_waiting_message(cx: &mut App) -> Result<(), String> {
    let folder = clipboard_attachments_dir();
    fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let path = folder.join(format!("clipboard-waiting-{}.txt", std::process::id()));
    fs::write(&path, "log").map_err(|e| e.to_string())?;
    let file = ComposerAttachment::from_path(&path)?;
    let desk = Desk::answering(cx);
    let id = desk.send(cx, "second", vec![file.clone()])?;
    desk.finish(cx, id, Ok(()));
    let kept_while_waiting = path.exists();
    desk.pane.update(cx, |pane, cx| {
        pane.sync_last_user_prompt(Some(("user-2".into(), "second".into())));
        pane.session_status = "failed".into();
        pane.press_retry(cx);
    });
    let retried = desk
        .sent
        .lock()
        .map_err(|e| e.to_string())?
        .last()
        .cloned()
        .ok_or("nothing was sent")?;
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
            && retried.content.text.as_ref() == "second"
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

    fn finish(&self, cx: &mut App, id: u64, result: Result<(), SendFailure>) {
        self.pane.update(cx, |pane, cx| {
            pane.finish_send(id, result, cx);
        });
    }

    fn stops(&self) -> u64 {
        self.stops.load(Ordering::SeqCst)
    }
}
