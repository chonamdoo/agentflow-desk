use std::io::{BufRead, BufReader, Error, Read, Result, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

fn contents_of(exe: &Path) -> Result<&Path> {
    exe.parent()
        .filter(|dir| dir.ends_with("Contents/MacOS"))
        .and_then(Path::parent)
        .ok_or_else(|| Error::other("bundle"))
}

fn bundled(relative: &str) -> Result<PathBuf> {
    let exe = std::env::current_exe()?;
    Ok(contents_of(&exe)?.join(relative))
}

pub(crate) fn dictation(language: Option<&str>) -> Result<Command> {
    let mut command = Command::new(bundled("Resources/bin/af-dictation")?);
    command.args(dictation_language(language));
    Ok(command)
}

fn dictation_language(language: Option<&str>) -> Option<&str> {
    language
        .map(str::trim)
        .filter(|code| !code.is_empty() && *code != "auto")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SystemNotice {
    pub id: String,
    pub title: String,
    pub body: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NotifyAccess {
    Allowed,
    Denied,
    Unavailable,
}

pub(crate) trait Cues: Send + Sync {
    fn chime(&self);
    fn notify(&self, notice: SystemNotice);
    fn request_notify_access(&self) -> async_channel::Receiver<NotifyAccess>;
    fn speak(&self, text: &str, voice: Option<&str>) -> async_channel::Receiver<()>;
    fn stop_speaking(&self);
}

#[derive(Default)]
pub(crate) struct MacCues {
    speech: Arc<Mutex<Option<Child>>>,
}

fn launch(path: Result<PathBuf>) -> Result<Child> {
    Command::new(path?)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
}

fn write_line(child: &mut Child, request: &serde_json::Value) -> Result<()> {
    let input = child.stdin.as_mut().ok_or_else(|| Error::other("stdin"))?;
    input.write_all(format!("{request}\n").as_bytes())
}

fn ask_notify(request: &serde_json::Value) -> Result<NotifyAccess> {
    let mut child = launch(bundled("MacOS/af-notify"))?;
    let written = write_line(&mut child, request);
    let mut line = String::new();
    if let Some(output) = child.stdout.take() {
        let _ = BufReader::new(output).read_line(&mut line);
    }
    let _ = child.wait();
    written?;
    Ok(notify_access(&line))
}

fn notify_access(line: &str) -> NotifyAccess {
    let status = serde_json::from_str::<serde_json::Value>(line).unwrap_or_default();
    match status["status"].as_str() {
        Some("ok") => NotifyAccess::Allowed,
        Some("denied") => NotifyAccess::Denied,
        _ => NotifyAccess::Unavailable,
    }
}

fn stop(slot: &Mutex<Option<Child>>) {
    if let Some(mut child) = slot.lock().expect("speech").take() {
        let _ = child.kill();
        let _ = child.wait();
    }
}

impl Cues for MacCues {
    fn chime(&self) {
        if let Ok(mut child) = launch(bundled("Resources/bin/af-chime")) {
            std::thread::spawn(move || child.wait());
        }
    }

    fn notify(&self, notice: SystemNotice) {
        std::thread::spawn(move || {
            let _ = ask_notify(&serde_json::json!({
                "id": notice.id,
                "title": notice.title,
                "body": notice.body,
            }));
        });
    }

    fn request_notify_access(&self) -> async_channel::Receiver<NotifyAccess> {
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let access = ask_notify(&serde_json::json!({})).unwrap_or(NotifyAccess::Unavailable);
            let _ = tx.send_blocking(access);
        });
        rx
    }

    fn speak(&self, text: &str, voice: Option<&str>) -> async_channel::Receiver<()> {
        let (tx, rx) = async_channel::bounded(1);
        stop(&self.speech);
        let Ok(mut child) = launch(bundled("Resources/bin/af-speak")) else {
            return rx;
        };
        let output = child.stdout.take();
        let request = serde_json::json!({ "text": text, "voice": voice });
        let started = write_line(&mut child, &request).is_ok();
        *self.speech.lock().expect("speech") = Some(child);
        if !started {
            stop(&self.speech);
            return rx;
        }
        std::thread::spawn(move || {
            if let Some(mut output) = output {
                let _ = output.read_to_end(&mut Vec::new());
            }
            let _ = tx.send_blocking(());
        });
        rx
    }

    fn stop_speaking(&self) {
        stop(&self.speech);
    }
}

impl Drop for MacCues {
    fn drop(&mut self) {
        stop(&self.speech);
    }
}

#[cfg(all(feature = "test-support", feature = "gallery-observe"))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Cue {
    Chime,
    Notify(SystemNotice),
    AskedNotifyAccess,
    Speak(String),
    StopSpeaking,
}

#[cfg(all(feature = "test-support", feature = "gallery-observe"))]
pub(crate) struct RecordedCues {
    pub cues: Mutex<Vec<Cue>>,
    pub access: NotifyAccess,
    pub speech_done: Mutex<Option<async_channel::Sender<()>>>,
}

#[cfg(all(feature = "test-support", feature = "gallery-observe"))]
impl RecordedCues {
    pub(crate) fn new(access: NotifyAccess) -> Arc<Self> {
        Arc::new(Self {
            cues: Mutex::default(),
            access,
            speech_done: Mutex::default(),
        })
    }

    pub(crate) fn take(&self) -> Vec<Cue> {
        std::mem::take(&mut self.cues.lock().expect("cues"))
    }

    fn push(&self, cue: Cue) {
        self.cues.lock().expect("cues").push(cue);
    }
}

#[cfg(all(feature = "test-support", feature = "gallery-observe"))]
impl Cues for RecordedCues {
    fn chime(&self) {
        self.push(Cue::Chime);
    }

    fn notify(&self, notice: SystemNotice) {
        self.push(Cue::Notify(notice));
    }

    fn request_notify_access(&self) -> async_channel::Receiver<NotifyAccess> {
        self.push(Cue::AskedNotifyAccess);
        let (tx, rx) = async_channel::bounded(1);
        let _ = tx.try_send(self.access);
        rx
    }

    fn speak(&self, text: &str, _voice: Option<&str>) -> async_channel::Receiver<()> {
        self.push(Cue::Speak(text.to_string()));
        let (tx, rx) = async_channel::bounded(1);
        *self.speech_done.lock().expect("speech done") = Some(tx);
        rx
    }

    fn stop_speaking(&self) {
        self.push(Cue::StopSpeaking);
        self.speech_done.lock().expect("speech done").take();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn helpers_run_only_from_an_app_bundle() {
        let inside = Path::new("/Applications/AgentFlow.app/Contents/MacOS/desk-gpui");
        assert_eq!(
            contents_of(inside).ok(),
            Some(Path::new("/Applications/AgentFlow.app/Contents"))
        );
        assert!(contents_of(Path::new("/tmp/target/debug/desk-gpui")).is_err());
        assert!(
            bundled("Resources/bin/af-chime").is_err(),
            "a test binary must never find a helper that makes a sound"
        );
    }

    #[test]
    fn dictation_gets_the_saved_language_and_auto_means_the_system_language() {
        assert_eq!(dictation_language(Some("ko-KR")), Some("ko-KR"));
        assert_eq!(dictation_language(Some("auto")), None);
        assert_eq!(dictation_language(Some(" ")), None);
        assert_eq!(dictation_language(None), None);
    }

    #[test]
    fn notification_answers_separate_refused_from_unavailable() {
        assert_eq!(
            notify_access("{\"status\":\"ok\"}\n"),
            NotifyAccess::Allowed
        );
        assert_eq!(
            notify_access("{\"status\":\"denied\"}"),
            NotifyAccess::Denied
        );
        assert_eq!(notify_access(""), NotifyAccess::Unavailable);
    }

    #[test]
    fn a_missing_speech_helper_ends_the_item_instead_of_blocking_the_queue() {
        let done = MacCues::default().speak("안녕하세요", None);
        assert!(done.recv_blocking().is_err());
    }
}
