use std::collections::{HashMap, HashSet, VecDeque};

use desk_protocol::{Item, ReadAloudSettings, SessionSnapshot, TurnStatus};

const SUMMARY_MAX_CHARS: usize = 220;
const SUMMARY_MAX_SENTENCES: usize = 2;
const FULL_MAX_CHARS: usize = 5_000;
const SPEAKER_TITLE_MAX_CHARS: usize = 40;
const MAX_PENDING: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpokenTurn {
    pub turn_id: String,
    pub text: String,
    pub role: String,
    pub title: Option<String>,
    pub project_id: Option<String>,
}

pub(crate) fn last_completed_root_turn(snap: &SessionSnapshot) -> Option<&str> {
    let root = snap
        .threads
        .iter()
        .find(|thread| thread.parent_thread_id.is_none())?;
    let last = snap
        .turns
        .iter()
        .filter(|turn| turn.thread_id == root.id)
        .max_by(|a, b| a.started_at.cmp(&b.started_at))?;
    (last.status == TurnStatus::Completed).then_some(last.id.as_str())
}

pub(crate) fn finished_turn(snap: &SessionSnapshot) -> Option<SpokenTurn> {
    let turn_id = last_completed_root_turn(snap)?;
    let text = snap.items.iter().rev().find_map(|record| {
        let Item::AssistantMessage(message) = &record.item else {
            return None;
        };
        (record.turn_id == turn_id && !message.text.trim().is_empty()).then(|| message.text.clone())
    })?;
    Some(SpokenTurn {
        turn_id: turn_id.to_string(),
        text,
        role: snap.session.role.clone(),
        title: snap.session.title.clone(),
        project_id: snap.session.project_id.clone(),
    })
}

fn strip_inline(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(ch) = rest.chars().next() {
        let image = rest.strip_prefix("![");
        if let Some(inner) = image.or_else(|| rest.strip_prefix('['))
            && let Some((label, tail)) = inner.split_once("](")
            && !label.contains('[')
            && let Some((_, after)) = tail.split_once(')')
        {
            if image.is_none() {
                out.push_str(label);
            }
            rest = after;
            continue;
        }
        if ch == '<'
            && let Some((tag, after)) = rest[1..].split_once('>')
            && tag.starts_with(|c: char| c.is_ascii_alphabetic() || matches!(c, '/' | '!'))
        {
            out.push(' ');
            rest = after;
            continue;
        }
        if !matches!(ch, '*' | '`') {
            out.push(ch);
        }
        rest = &rest[ch.len_utf8()..];
    }
    out.replace("__", "").replace("~~", "")
}

fn strip_block_marker(line: &str) -> &str {
    let mut line = line.trim_start();
    while let Some(quoted) = line.strip_prefix('>') {
        line = quoted.trim_start();
    }
    let heading = line.trim_start_matches('#');
    if heading.len() != line.len() && heading.starts_with(' ') {
        return heading.trim_start();
    }
    if let Some(item) = ["- ", "* ", "+ "]
        .iter()
        .find_map(|marker| line.strip_prefix(marker))
    {
        return item;
    }
    let digits = line.trim_start_matches(|c: char| c.is_ascii_digit());
    if digits.len() != line.len()
        && let Some(item) = digits.strip_prefix(". ")
    {
        return item;
    }
    line
}

pub(crate) fn strip_for_speech(markdown: &str) -> String {
    let mut in_code = false;
    let mut words: Vec<String> = Vec::new();
    for line in markdown.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            in_code = !in_code;
            continue;
        }
        if in_code || (trimmed.len() > 1 && trimmed.starts_with('|') && trimmed.ends_with('|')) {
            continue;
        }
        words.extend(
            strip_inline(strip_block_marker(line))
                .split_whitespace()
                .map(str::to_string),
        );
    }
    words.join(" ")
}

fn excerpt(plain: &str, max_chars: usize, max_sentences: usize) -> String {
    let mut end = 0;
    let mut sentences = 0;
    let mut chars = 0;
    let mut iter = plain.char_indices().peekable();
    while let Some((index, ch)) = iter.next() {
        chars += 1;
        if chars > max_chars {
            break;
        }
        let next = iter.peek().map(|(_, next)| *next);
        let stops = matches!(ch, '.' | '!' | '?') && next.is_none_or(char::is_whitespace);
        if stops || next.is_none() {
            end = index + ch.len_utf8();
            sentences += 1;
            if sentences >= max_sentences {
                break;
            }
        }
    }
    if end > 0 || plain.is_empty() {
        return plain[..end].to_string();
    }
    let cut: String = plain.chars().take(max_chars.saturating_sub(1)).collect();
    let cut = match cut.rfind(' ') {
        Some(space) if space > cut.len() / 2 => &cut[..space],
        _ => cut.as_str(),
    };
    format!("{}…", cut.trim_end_matches([' ', ',', ';', ':', '-']))
}

pub(crate) fn spoken_text(settings: &ReadAloudSettings, markdown: &str) -> String {
    let plain = strip_for_speech(markdown);
    if settings.content == "full" {
        excerpt(&plain, FULL_MAX_CHARS, usize::MAX)
    } else if plain.chars().count() <= SUMMARY_MAX_CHARS {
        plain
    } else {
        excerpt(&plain, SUMMARY_MAX_CHARS, SUMMARY_MAX_SENTENCES)
    }
}

pub(crate) fn speaker_name(role: &str, title: Option<&str>, project: Option<&str>) -> String {
    let clean = |value: Option<&str>| {
        value
            .map(|text| text.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|text| !text.is_empty())
    };
    let project = clean(project);
    let title = clean(title).map(|text| {
        text.chars()
            .take(SPEAKER_TITLE_MAX_CHARS)
            .collect::<String>()
            .trim_end_matches(['.', ',', ';', ':', '!', '?', '-', ' '])
            .to_string()
    });
    match role {
        "orchestrator" => "비서".to_string(),
        "pm" => project.map_or_else(|| "프로젝트 담당자".into(), |p| format!("{p} 담당자")),
        _ => match (project, title) {
            (Some(project), Some(title)) => format!("{project}, {title}"),
            (Some(project), None) => format!("{project} 에이전트"),
            (None, title) => title.unwrap_or_else(|| "에이전트".into()),
        },
    }
}

fn minutes(hhmm: &str) -> Option<u32> {
    let (hours, minutes) = hhmm.trim().split_once(':')?;
    Some(hours.parse::<u32>().ok()? * 60 + minutes.parse::<u32>().ok()?)
}

pub(crate) fn may_speak(settings: &ReadAloudSettings, focused: bool, now_minutes: u32) -> bool {
    if !settings.enabled || (settings.only_when_unfocused && focused) {
        return false;
    }
    let Some(quiet) = &settings.quiet_hours else {
        return true;
    };
    let (Some(start), Some(end)) = (minutes(&quiet.start), minutes(&quiet.end)) else {
        return true;
    };
    let quiet_now = if start <= end {
        (start..end).contains(&now_minutes)
    } else {
        now_minutes >= start || now_minutes < end
    };
    !quiet_now
}

#[derive(Debug, Default)]
pub(crate) struct ReadAloud {
    statuses: HashMap<String, String>,
    seen_turns: HashSet<String>,
    waiting: VecDeque<String>,
    playing: Option<u64>,
    serial: u64,
}

impl ReadAloud {
    pub(crate) fn finished_sessions<'a>(
        &mut self,
        sessions: impl Iterator<Item = (&'a str, &'a str)>,
    ) -> Vec<String> {
        let mut finished = Vec::new();
        let mut statuses = HashMap::new();
        for (id, status) in sessions {
            let was_working = self
                .statuses
                .get(id)
                .is_some_and(|prev| matches!(prev.as_str(), "running" | "waiting"));
            if was_working && matches!(status, "idle" | "completed") {
                finished.push(id.to_string());
            }
            statuses.insert(id.to_string(), status.to_string());
        }
        self.statuses = statuses;
        finished
    }

    pub(crate) fn enqueue(&mut self, turn_id: &str, words: String) {
        if words.trim().is_empty() || !self.seen_turns.insert(turn_id.to_string()) {
            return;
        }
        self.waiting.push_back(words);
        while self.waiting.len() > MAX_PENDING {
            self.waiting.pop_front();
        }
    }

    pub(crate) fn next(&mut self, allowed: bool) -> Option<(u64, String)> {
        if self.playing.is_some() {
            return None;
        }
        if !allowed {
            self.waiting.clear();
            return None;
        }
        let words = self.waiting.pop_front()?;
        self.serial += 1;
        self.playing = Some(self.serial);
        Some((self.serial, words))
    }

    pub(crate) fn finish(&mut self, serial: u64) -> bool {
        if self.playing != Some(serial) {
            return false;
        }
        self.playing = None;
        true
    }

    pub(crate) fn stop(&mut self) -> bool {
        self.waiting.clear();
        self.playing.take().is_some()
    }

    pub(crate) fn reset(&mut self) -> bool {
        self.statuses.clear();
        self.seen_turns.clear();
        self.stop()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use desk_protocol::QuietHoursWindow;

    fn on() -> ReadAloudSettings {
        ReadAloudSettings {
            enabled: true,
            ..ReadAloudSettings::default()
        }
    }

    fn snapshot(last_status: &str) -> SessionSnapshot {
        let turn = |id: &str, thread: &str, status: &str, at: &str| {
            serde_json::json!({
                "id": id, "sessionId": "s", "threadId": thread, "status": status, "startedAt": at
            })
        };
        let item = |id: &str, turn: &str, item: serde_json::Value| {
            serde_json::json!({
                "sessionId": "s", "threadId": "root", "turnId": turn, "position": 1, "item": item,
                "id": id
            })
        };
        serde_json::from_value(serde_json::json!({
            "seq": 1,
            "session": {
                "id": "s", "role": "agent", "title": "제목", "projectId": "p", "status": "idle"
            },
            "threads": [
                { "id": "root", "sessionId": "s" },
                { "id": "child", "sessionId": "s", "parentThreadId": "root" }
            ],
            "turns": [
                turn("old", "root", "completed", "2026-01-01T00:00:00Z"),
                turn("new", "root", last_status, "2026-01-01T00:01:00Z"),
                turn("sub", "child", "completed", "2026-01-01T00:02:00Z")
            ],
            "items": [
                item("a", "old", serde_json::json!({
                    "id": "a", "kind": "assistant_message", "status": "completed", "text": "옛 답"
                })),
                item("b", "new", serde_json::json!({
                    "id": "b", "kind": "assistant_message", "status": "completed", "text": "새 답"
                })),
                item("c", "new", serde_json::json!({
                    "id": "c", "kind": "assistant_message", "status": "completed", "text": " "
                }))
            ]
        }))
        .expect("snapshot")
    }

    #[test]
    fn only_the_last_completed_root_turn_is_read() {
        let turn = finished_turn(&snapshot("completed")).expect("turn");
        assert_eq!(
            (turn.turn_id.as_str(), turn.text.as_str()),
            ("new", "새 답")
        );
        assert_eq!(finished_turn(&snapshot("failed")), None);
        assert_eq!(finished_turn(&snapshot("running")), None);
    }

    #[test]
    fn a_provider_seen_for_the_first_time_is_read_the_same_way() {
        for provider in ["claude", "codex", "agy", "provider-not-known-yet"] {
            let mut snap = snapshot("completed");
            snap.session.provider = provider.into();
            let turn = finished_turn(&snap).expect("turn");
            assert_eq!(
                (turn.turn_id.as_str(), turn.text.as_str()),
                ("new", "새 답")
            );
        }
    }

    #[test]
    fn markdown_becomes_words_a_person_can_hear() {
        let text = "## 결과\n- **빌드** `통과` [링크](https://example.com/a)\n\n```sh\nrm -rf x\n```\n| a | b |\n1. 다음 <b>단계</b> ![그림](x.png) 3 < 5";
        assert_eq!(
            strip_for_speech(text),
            "결과 빌드 통과 링크 다음 단계 3 < 5"
        );
    }

    #[test]
    fn the_summary_is_two_sentences_and_full_is_everything() {
        let long = format!("첫 문장입니다. 둘째 문장입니다. {}", "셋째 ".repeat(100));
        assert_eq!(spoken_text(&on(), &long), "첫 문장입니다. 둘째 문장입니다.");
        let mut full = on();
        full.content = "full".into();
        assert!(spoken_text(&full, &long).ends_with("셋째"));
        assert_eq!(spoken_text(&on(), "짧은 답"), "짧은 답");
        let endless = "가나다 ".repeat(200);
        let cut = spoken_text(&on(), &endless);
        assert!(cut.ends_with('…') && cut.chars().count() <= SUMMARY_MAX_CHARS);
        assert!(spoken_text(&full, &"가".repeat(9_000)).chars().count() <= FULL_MAX_CHARS);
    }

    #[test]
    fn the_settings_decide_whether_to_speak() {
        assert!(may_speak(&on(), true, 600));
        assert!(!may_speak(&ReadAloudSettings::default(), false, 600));
        let mut unfocused = on();
        unfocused.only_when_unfocused = true;
        assert!(!may_speak(&unfocused, true, 600));
        assert!(may_speak(&unfocused, false, 600));
        let mut night = on();
        night.quiet_hours = Some(QuietHoursWindow {
            start: "22:00".into(),
            end: "07:30".into(),
            timezone: None,
        });
        assert!(!may_speak(&night, false, 23 * 60));
        assert!(!may_speak(&night, false, 7 * 60 + 29));
        assert!(may_speak(&night, false, 7 * 60 + 30));
    }

    #[test]
    fn only_a_session_seen_working_counts_as_finished() {
        let mut state = ReadAloud::default();
        assert!(
            state
                .finished_sessions([("a", "idle"), ("b", "running")].into_iter())
                .is_empty()
        );
        assert_eq!(
            state.finished_sessions([("a", "idle"), ("b", "idle")].into_iter()),
            vec!["b"]
        );
        assert!(
            state
                .finished_sessions([("a", "idle"), ("b", "idle")].into_iter())
                .is_empty()
        );
        state.finished_sessions([("a", "running")].into_iter());
        assert!(
            state
                .finished_sessions([("a", "failed")].into_iter())
                .is_empty()
        );
    }

    #[test]
    fn turns_play_once_and_one_at_a_time() {
        let mut state = ReadAloud::default();
        state.enqueue("t1", "하나".into());
        state.enqueue("t1", "하나".into());
        state.enqueue("t2", "둘".into());
        let (first, words) = state.next(true).expect("first");
        assert_eq!(words, "하나");
        assert!(state.next(true).is_none(), "nothing overlaps");
        assert!(state.finish(first));
        assert_eq!(state.next(true).map(|(_, words)| words), Some("둘".into()));
        assert!(!state.finish(first), "an old end must not free the queue");
        state.enqueue("t3", "셋".into());
        assert!(state.stop());
        assert!(state.next(true).is_none());
    }

    #[test]
    fn turning_it_off_drops_what_is_waiting() {
        let mut state = ReadAloud::default();
        state.enqueue("t1", "하나".into());
        assert!(state.next(false).is_none());
        assert!(state.next(true).is_none());
        for turn in 0..5 {
            state.enqueue(&format!("n{turn}"), format!("{turn}"));
        }
        assert_eq!(state.next(true).map(|(_, words)| words), Some("2".into()));
    }

    #[test]
    fn the_speaker_is_named_after_the_session() {
        assert_eq!(speaker_name("orchestrator", None, None), "비서");
        assert_eq!(speaker_name("pm", None, Some("앱")), "앱 담당자");
        assert_eq!(
            speaker_name("agent", Some("로그인 고치기."), Some("앱")),
            "앱, 로그인 고치기"
        );
        assert_eq!(speaker_name("agent", None, None), "에이전트");
    }
}
