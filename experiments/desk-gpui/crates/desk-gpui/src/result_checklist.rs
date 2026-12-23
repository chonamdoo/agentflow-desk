use std::collections::HashMap;

use desk_protocol::{DeskError, parity::BotResultChecklistView};

pub const NON_TRUTH_NOTE: &str =
    "체크 상태는 결과 카드에만 저장되며 승인이나 완료(run.done)를 만들지 않습니다.";
pub const READ_ONLY_NOTICE: &str = "읽기 전용 권한에서는 체크 상태를 바꿀 수 없습니다.";
pub const LOADING_NOTICE: &str = "저장된 체크 상태를 불러오는 중입니다…";
pub const SAVING_NOTICE: &str = "체크 상태를 저장하는 중입니다…";
pub const UNSUPPORTED_NOTICE: &str = "이 서버는 체크 상태 저장을 지원하지 않습니다.";
pub const LOAD_FAILED_NOTICE: &str = "저장된 체크 상태를 불러오지 못했습니다.";
pub const OFFLINE_NOTICE: &str = "서버에 연결되지 않아 체크 상태를 바꿀 수 없습니다.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChecklistFailure {
    pub message: String,
    pub read_only: bool,
}

pub type ChecklistResult = Result<Option<BotResultChecklistView>, ChecklistFailure>;

pub fn load_result(result: Result<BotResultChecklistView, DeskError>) -> ChecklistResult {
    match result {
        Ok(view) => Ok(Some(view)),
        Err(DeskError::HttpStatus { status: 404, .. }) => Ok(None),
        Err(err) => Err(failure(&err, LOAD_FAILED_NOTICE)),
    }
}

pub fn save_result(result: Result<BotResultChecklistView, DeskError>) -> ChecklistResult {
    result
        .map(Some)
        .map_err(|err| failure(&err, "체크 상태를 저장하지 못해 이전 상태로 되돌렸습니다."))
}

pub fn disconnected() -> ChecklistFailure {
    ChecklistFailure {
        message: OFFLINE_NOTICE.to_string(),
        read_only: false,
    }
}

fn failure(err: &DeskError, fallback: &str) -> ChecklistFailure {
    let code = err.api_error_code().unwrap_or_default();
    let read_only = code == "readonly_forbidden" || err.is_read_only_device();
    let message = match code.as_str() {
        _ if read_only => READ_ONLY_NOTICE,
        "project_forbidden" => "이 프로젝트의 체크리스트를 수정할 권한이 없습니다.",
        "checklist_conversation_mismatch" => {
            "이 결과 카드가 다른 대화에 연결되어 있어 체크 상태를 저장하지 못했습니다."
        }
        "checklist_approval_block_conflict" => {
            "승인 요청 카드에는 체크리스트 저장을 사용할 수 없습니다."
        }
        "invalid_checklist_input" => {
            "유효하지 않은 체크리스트 항목이거나 항목 수 상한을 넘었습니다."
        }
        _ if err.is_forbidden() => "이 체크리스트를 수정할 권한이 없습니다.",
        _ => fallback,
    };
    ChecklistFailure {
        message: message.to_string(),
        read_only,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Request {
    Load,
    Save,
}

#[derive(Debug, Default)]
struct Entry {
    request: Option<(u64, Request)>,
    loaded: bool,
    saved: HashMap<String, bool>,
    shown: HashMap<String, bool>,
    conversation_id: Option<String>,
    failure: Option<ChecklistFailure>,
    save_failed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChecklistSave {
    pub bot_id: String,
    pub block_id: String,
    pub item_id: String,
    pub checked: bool,
    pub conversation_id: Option<String>,
    pub serial: u64,
}

#[derive(Debug, Default)]
pub struct ResultChecklists {
    entries: HashMap<(String, String), Entry>,
    serial: u64,
}

impl ResultChecklists {
    fn entry(&self, bot_id: &str, block_id: &str) -> Option<&Entry> {
        self.entries
            .get(&(bot_id.to_string(), block_id.to_string()))
    }

    pub fn needs_load(&self, bot_id: &str, block_id: &str) -> bool {
        self.entry(bot_id, block_id)
            .is_none_or(|entry| !entry.loaded && entry.request.is_none() && entry.failure.is_none())
    }

    pub fn begin_load(&mut self, bot_id: &str, block_id: &str) -> Option<u64> {
        let entry = self
            .entries
            .entry((bot_id.to_string(), block_id.to_string()))
            .or_default();
        if entry.request.is_some() {
            return None;
        }
        self.serial += 1;
        entry.request = Some((self.serial, Request::Load));
        Some(self.serial)
    }

    pub fn can_toggle(&self, bot_id: &str, block_id: &str) -> bool {
        self.entry(bot_id, block_id).is_some_and(|entry| {
            entry.loaded
                && !self.is_saving(bot_id, block_id)
                && !entry.failure.as_ref().is_some_and(|f| f.read_only)
        })
    }

    pub fn begin_save(
        &mut self,
        bot_id: &str,
        block_id: &str,
        item_id: &str,
        checked: bool,
        active_conversation: Option<&str>,
    ) -> Option<ChecklistSave> {
        if !self.can_toggle(bot_id, block_id) {
            return None;
        }
        self.serial += 1;
        let serial = self.serial;
        let entry = self
            .entries
            .get_mut(&(bot_id.to_string(), block_id.to_string()))?;
        entry.failure = None;
        entry.save_failed = false;
        entry.shown.insert(item_id.to_string(), checked);
        entry.request = Some((serial, Request::Save));
        Some(ChecklistSave {
            bot_id: bot_id.to_string(),
            block_id: block_id.to_string(),
            item_id: item_id.to_string(),
            checked,
            conversation_id: entry
                .conversation_id
                .clone()
                .or_else(|| active_conversation.map(str::to_string)),
            serial,
        })
    }

    pub fn settle(
        &mut self,
        bot_id: &str,
        block_id: &str,
        serial: u64,
        result: ChecklistResult,
    ) -> bool {
        let Some(entry) = self
            .entries
            .get_mut(&(bot_id.to_string(), block_id.to_string()))
        else {
            return false;
        };
        if entry.request.as_ref().map(|(id, _)| *id) != Some(serial) {
            return false;
        }
        let saving = matches!(entry.request.take(), Some((_, Request::Save)));
        match result {
            Ok(view) => {
                entry.loaded = true;
                if !entry.save_failed {
                    entry.failure = None;
                }
                entry.saved = view
                    .iter()
                    .flat_map(|view| &view.items)
                    .map(|item| (item.item_id.clone(), item.checked))
                    .collect();
                entry.conversation_id = view.and_then(|view| view.conversation_id);
            }
            Err(failure) => {
                entry.failure = Some(failure);
                entry.save_failed = saving;
            }
        }
        entry.shown.clone_from(&entry.saved);
        true
    }

    pub fn release(&mut self) {
        for entry in self.entries.values_mut() {
            entry.request = None;
            entry.loaded = false;
            entry.failure = None;
            entry.save_failed = false;
            entry.shown.clone_from(&entry.saved);
        }
    }

    pub fn remove_bot(&mut self, bot_id: &str) {
        self.entries.retain(|(owner, _), _| owner != bot_id);
    }

    pub fn shown(&self, bot_id: &str, block_id: &str) -> Option<&HashMap<String, bool>> {
        self.entry(bot_id, block_id).map(|entry| &entry.shown)
    }

    pub fn is_saving(&self, bot_id: &str, block_id: &str) -> bool {
        matches!(
            self.entry(bot_id, block_id)
                .and_then(|e| e.request.as_ref()),
            Some((_, Request::Save))
        )
    }

    pub fn is_loading_first(&self, bot_id: &str, block_id: &str) -> bool {
        self.entry(bot_id, block_id)
            .is_some_and(|entry| !entry.loaded && entry.request.is_some())
    }

    pub fn failure(&self, bot_id: &str, block_id: &str) -> Option<&ChecklistFailure> {
        self.entry(bot_id, block_id)?.failure.as_ref()
    }

    pub fn can_retry_load(&self, bot_id: &str, block_id: &str) -> bool {
        self.entry(bot_id, block_id).is_some_and(|entry| {
            entry.request.is_none() && !entry.save_failed && entry.failure.is_some()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use desk_protocol::parity::BotResultChecklistItemView;

    fn view(checked: bool) -> BotResultChecklistView {
        BotResultChecklistView {
            bot_id: "bot".into(),
            block_id: "block".into(),
            conversation_id: Some("conv-saved".into()),
            items: vec![BotResultChecklistItemView {
                item_id: "one".into(),
                checked,
                updated_at: String::new(),
            }],
            is_run_done_truth: false,
            creates_approval: false,
        }
    }

    fn http(status: u16, code: &str) -> DeskError {
        DeskError::HttpStatus {
            status,
            message: format!(r#"{{"error":{{"code":"{code}"}}}}"#),
        }
    }

    fn shown(lists: &ResultChecklists) -> Option<bool> {
        lists.shown("bot", "block")?.get("one").copied()
    }

    fn ready() -> ResultChecklists {
        let mut lists = ResultChecklists::default();
        let serial = lists.begin_load("bot", "block").expect("load");
        assert!(!lists.can_toggle("bot", "block"));
        assert!(lists.settle("bot", "block", serial, Ok(Some(view(false)))));
        lists
    }

    #[test]
    fn saves_once_with_the_saved_conversation_and_keeps_the_server_answer() {
        let mut lists = ready();
        let save = lists
            .begin_save("bot", "block", "one", true, Some("conv-active"))
            .expect("first save");
        assert_eq!(save.conversation_id.as_deref(), Some("conv-saved"));
        assert_eq!(shown(&lists), Some(true));
        assert!(
            lists
                .begin_save("bot", "block", "one", false, None)
                .is_none(),
            "a second click while saving must not send again"
        );
        assert!(lists.settle("bot", "block", save.serial, Ok(Some(view(true)))));
        assert_eq!(shown(&lists), Some(true));
        assert!(lists.can_toggle("bot", "block"));
    }

    #[test]
    fn refused_save_goes_back_to_the_saved_state() {
        let mut lists = ready();
        let save = lists
            .begin_save("bot", "block", "one", true, None)
            .expect("save");
        let refused = save_result(Err(http(409, "checklist_conversation_mismatch")));
        lists.settle("bot", "block", save.serial, refused);
        assert_eq!(shown(&lists), Some(false));
        assert!(
            lists
                .failure("bot", "block")
                .is_some_and(|f| f.message.contains("다른 대화"))
        );
        assert!(lists.can_toggle("bot", "block"), "the user can try again");
    }

    #[test]
    fn read_only_answer_locks_the_switches() {
        let mut lists = ready();
        let save = lists
            .begin_save("bot", "block", "one", true, None)
            .expect("save");
        let refused = save_result(Err(http(403, "readonly_forbidden")));
        lists.settle("bot", "block", save.serial, refused);
        assert!(!lists.can_toggle("bot", "block"));
        assert!(!lists.can_retry_load("bot", "block"));

        let refresh = lists.begin_load("bot", "block").expect("refresh");
        lists.settle("bot", "block", refresh, Ok(Some(view(false))));
        assert!(
            !lists.can_toggle("bot", "block"),
            "a later read must not unlock a read-only device"
        );
        assert!(lists.failure("bot", "block").is_some());
    }

    #[test]
    fn a_missing_checklist_is_empty_and_a_failed_load_can_be_retried() {
        let mut lists = ResultChecklists::default();
        let serial = lists.begin_load("bot", "block").expect("load");
        let failed = load_result(Err(http(500, "internal")));
        lists.settle("bot", "block", serial, failed);
        assert!(!lists.can_toggle("bot", "block"));
        assert!(!lists.needs_load("bot", "block"), "no automatic retry loop");
        assert!(lists.can_retry_load("bot", "block"));

        let serial = lists.begin_load("bot", "block").expect("retry");
        let empty = load_result(Err(http(404, "checklist_not_found")));
        lists.settle("bot", "block", serial, empty);
        assert!(lists.can_toggle("bot", "block"));
        assert_eq!(shown(&lists), None);
        let save = lists.begin_save("bot", "block", "one", true, Some("conv-active"));
        assert_eq!(
            save.and_then(|save| save.conversation_id).as_deref(),
            Some("conv-active")
        );
    }

    #[test]
    fn a_reply_from_before_the_toggle_or_the_disconnect_is_ignored() {
        let mut lists = ready();
        let old = lists.begin_load("bot", "block").expect("refresh");
        let save = lists
            .begin_save("bot", "block", "one", true, None)
            .expect("toggle during refresh");
        assert!(!lists.settle("bot", "block", old, Ok(Some(view(false)))));
        assert_eq!(shown(&lists), Some(true));

        lists.release();
        assert_eq!(shown(&lists), Some(false));
        assert!(!lists.settle("bot", "block", save.serial, Ok(Some(view(true)))));
        assert!(!lists.can_toggle("bot", "block"));
        assert!(lists.needs_load("bot", "block"));
    }
}
