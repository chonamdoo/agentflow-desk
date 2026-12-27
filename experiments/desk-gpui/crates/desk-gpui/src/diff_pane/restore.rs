use desk_protocol::{DiffChange, DiffTurn, RestoreFilesRequest, RestoreFilesResponse};

use crate::diff_pane::DiffScopeChoice;
use crate::ui_components::nara::NaraDisplayLang;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RestoreTarget {
    SessionBaseline,
    Turn { turn_id: String, label: String },
}

impl RestoreTarget {
    pub fn summary(&self, lang: NaraDisplayLang) -> String {
        match self {
            Self::SessionBaseline => lang.text("세션 시작 시점", "Session baseline").to_string(),
            Self::Turn { label, .. } => match lang {
                NaraDisplayLang::Ko => format!("{label} 이전"),
                NaraDisplayLang::En => format!("Before {label}"),
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestoreBlockReason {
    NoSession,
    InFlight,
    Archived,
    ReadOnly,
    Offline,
    CapabilityUnavailable,
    TurnRunning,
    UnsupportedScope,
    NoChanges,
}

impl RestoreBlockReason {
    pub const fn message(self, lang: NaraDisplayLang) -> &'static str {
        match self {
            Self::NoSession => lang.text("선택된 세션이 없어요.", "No active session selected."),
            Self::InFlight => lang.text("파일을 되돌리는 중…", "Restoring files…"),
            Self::Archived => lang.text(
                "보관한 세션의 파일은 되돌릴 수 없어요.",
                "Files cannot be restored in an archived session.",
            ),
            Self::ReadOnly => lang.text(
                "읽기 전용 세션의 파일은 되돌릴 수 없어요.",
                "Files cannot be restored in a read-only session.",
            ),
            Self::Offline => lang.text(
                "오프라인 상태라 파일을 되돌릴 수 없어요.",
                "Offline: files cannot be restored.",
            ),
            Self::CapabilityUnavailable => lang.text(
                "이 서버에서는 체크포인트 되돌리기를 지원하지 않아요.",
                "Checkpoint restore is not available on this server.",
            ),
            Self::TurnRunning => lang.text(
                "진행 중인 턴이 끝난 뒤 되돌릴 수 있어요.",
                "Stop or wait for the active turn before restoring files.",
            ),
            Self::UnsupportedScope => lang.text(
                "되돌릴 턴이나 전체 세션을 선택하세요.",
                "Pick a turn or the whole session to restore.",
            ),
            Self::NoChanges => {
                lang.text("되돌릴 변경 파일이 없어요.", "No changed files to restore.")
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct RestoreContext<'a> {
    pub has_session: bool,
    pub connected: bool,
    pub archived: bool,
    pub read_only: bool,
    pub capability_available: bool,
    pub turn_running: bool,
    pub in_flight: bool,
    pub scope: DiffScopeChoice,
    pub selected_turn_id: Option<&'a str>,
    pub file_count: usize,
}

pub fn evaluate_restore_eligibility(ctx: &RestoreContext<'_>) -> Result<(), RestoreBlockReason> {
    if !ctx.has_session {
        return Err(RestoreBlockReason::NoSession);
    }
    if ctx.in_flight {
        return Err(RestoreBlockReason::InFlight);
    }
    if ctx.archived {
        return Err(RestoreBlockReason::Archived);
    }
    if ctx.read_only {
        return Err(RestoreBlockReason::ReadOnly);
    }
    if !ctx.connected {
        return Err(RestoreBlockReason::Offline);
    }
    if !ctx.capability_available {
        return Err(RestoreBlockReason::CapabilityUnavailable);
    }
    if ctx.turn_running {
        return Err(RestoreBlockReason::TurnRunning);
    }
    match ctx.scope {
        DiffScopeChoice::Session => {}
        DiffScopeChoice::Turn if ctx.selected_turn_id.is_some_and(|s| !s.trim().is_empty()) => {}
        DiffScopeChoice::Turn | DiffScopeChoice::Uncommitted => {
            return Err(RestoreBlockReason::UnsupportedScope);
        }
    }
    if ctx.file_count == 0 {
        return Err(RestoreBlockReason::NoChanges);
    }
    Ok(())
}

pub fn build_restore_request(
    scope: DiffScopeChoice,
    selected_turn_id: Option<&str>,
    turns: &[DiffTurn],
    paths: Vec<String>,
) -> Option<(RestoreTarget, RestoreFilesRequest)> {
    match scope {
        DiffScopeChoice::Session => Some((
            RestoreTarget::SessionBaseline,
            RestoreFilesRequest::for_session_baseline(paths),
        )),
        DiffScopeChoice::Turn => {
            let tid = selected_turn_id?.trim();
            if tid.is_empty() {
                return None;
            }
            let label = turns
                .iter()
                .find(|t| t.id == tid)
                .map(|t| t.label.clone())
                .unwrap_or_else(|| tid.to_string());
            Some((
                RestoreTarget::Turn {
                    turn_id: tid.to_string(),
                    label,
                },
                RestoreFilesRequest::for_turn(tid.to_string(), paths),
            ))
        }
        DiffScopeChoice::Uncommitted => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreConfirmState {
    pub session_id: String,
    pub target: RestoreTarget,
    pub request: RestoreFilesRequest,
    pub removes_file: bool,
}

impl RestoreConfirmState {
    pub fn title(&self, lang: NaraDisplayLang) -> &'static str {
        if self.request.paths.len() == 1 {
            lang.text("파일을 되돌릴까요?", "Restore this file?")
        } else {
            lang.text("체크포인트로 되돌릴까요?", "Restore from checkpoint?")
        }
    }

    pub fn description(&self, lang: NaraDisplayLang) -> String {
        let target = self.target.summary(lang);
        if self.request.paths.len() == 1 {
            let path = &self.request.paths[0];
            match lang {
                NaraDisplayLang::Ko => format!("{path} 파일을 {target} 상태로 되돌립니다."),
                NaraDisplayLang::En => format!("Restore {path} to {target}."),
            }
        } else {
            match lang {
                NaraDisplayLang::Ko => {
                    format!("이 Diff의 모든 파일을 {target} 상태로 되돌립니다.")
                }
                NaraDisplayLang::En => {
                    format!("Put every file in this diff back to {target}?")
                }
            }
        }
    }

    pub fn removes_notice(&self, lang: NaraDisplayLang) -> Option<&'static str> {
        self.removes_file.then_some(lang.text(
            "되돌리면 새로 추가된 파일이 지워져요.",
            "Restoring deletes this file.",
        ))
    }

    pub fn is_single_file_removal(change: DiffChange) -> bool {
        matches!(change, DiffChange::Add | DiffChange::Rename)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreNotice {
    pub is_error: bool,
    pub text: String,
}

impl RestoreNotice {
    pub fn from_response(resp: &RestoreFilesResponse, lang: NaraDisplayLang) -> Self {
        let count = resp.restored.len() + resp.deleted.len();
        let text = if count == 0 {
            lang.text("되돌릴 파일이 없어요", "Nothing to restore")
                .to_string()
        } else if count == 1 {
            lang.text("파일 1개를 되돌렸어요", "Restored 1 file")
                .to_string()
        } else {
            match lang {
                NaraDisplayLang::Ko => format!("파일 {count}개를 되돌렸어요"),
                NaraDisplayLang::En => format!("Restored {count} files"),
            }
        };
        Self {
            is_error: false,
            text,
        }
    }

    pub fn from_error(err: &str, lang: NaraDisplayLang) -> Self {
        Self {
            is_error: true,
            text: format!("{}: {err}", lang.text("되돌리기 실패", "Restore failed")),
        }
    }

    pub fn from_block(reason: RestoreBlockReason, lang: NaraDisplayLang) -> Self {
        Self {
            is_error: true,
            text: reason.message(lang).to_string(),
        }
    }
}

pub fn restore_button_label(lang: NaraDisplayLang) -> &'static str {
    lang.text("되돌리기", "Restore")
}

pub fn restore_file_button_label(lang: NaraDisplayLang) -> &'static str {
    lang.text("파일 되돌리기", "Restore file")
}

pub fn restore_confirm_label(lang: NaraDisplayLang) -> &'static str {
    lang.text("되돌리기", "Restore")
}

pub fn restore_cancel_label(lang: NaraDisplayLang) -> &'static str {
    lang.text("취소", "Cancel")
}

#[derive(Debug, Clone, Default)]
pub struct RestoreUiState {
    pub confirm: Option<RestoreConfirmState>,
    pub in_flight: bool,
    pub notice: Option<RestoreNotice>,
}

impl RestoreUiState {
    pub fn reset(&mut self) {
        self.confirm = None;
        self.in_flight = false;
        self.notice = None;
    }

    pub fn request_confirm(
        &mut self,
        session_id: String,
        ctx: &RestoreContext<'_>,
        turns: &[DiffTurn],
        paths: Vec<String>,
        removes_file: bool,
        lang: NaraDisplayLang,
    ) -> Result<(), RestoreBlockReason> {
        if let Err(reason) = evaluate_restore_eligibility(ctx) {
            self.notice = Some(RestoreNotice::from_block(reason, lang));
            return Err(reason);
        }
        let Some((target, request)) =
            build_restore_request(ctx.scope, ctx.selected_turn_id, turns, paths)
        else {
            let reason = RestoreBlockReason::UnsupportedScope;
            self.notice = Some(RestoreNotice::from_block(reason, lang));
            return Err(reason);
        };
        self.confirm = Some(RestoreConfirmState {
            session_id,
            target,
            request,
            removes_file,
        });
        self.notice = None;
        Ok(())
    }

    pub fn cancel_confirm(&mut self) {
        self.confirm = None;
    }

    pub fn take_confirmed(&mut self) -> Option<(String, RestoreFilesRequest)> {
        if self.in_flight {
            return None;
        }
        let state = self.confirm.take()?;
        self.in_flight = true;
        self.notice = None;
        Some((state.session_id, state.request))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eligible_ctx<'a>(scope: DiffScopeChoice, turn_id: Option<&'a str>) -> RestoreContext<'a> {
        RestoreContext {
            has_session: true,
            connected: true,
            archived: false,
            read_only: false,
            capability_available: true,
            turn_running: false,
            in_flight: false,
            scope,
            selected_turn_id: turn_id,
            file_count: 2,
        }
    }

    #[test]
    fn eligibility_fails_closed_for_unavailable_states() {
        let mut ctx = eligible_ctx(DiffScopeChoice::Session, None);
        assert_eq!(evaluate_restore_eligibility(&ctx), Ok(()));

        ctx.has_session = false;
        assert_eq!(
            evaluate_restore_eligibility(&ctx),
            Err(RestoreBlockReason::NoSession)
        );
        ctx.has_session = true;

        ctx.connected = false;
        assert_eq!(
            evaluate_restore_eligibility(&ctx),
            Err(RestoreBlockReason::Offline)
        );
        ctx.connected = true;

        ctx.archived = true;
        assert_eq!(
            evaluate_restore_eligibility(&ctx),
            Err(RestoreBlockReason::Archived)
        );
        ctx.archived = false;

        ctx.read_only = true;
        assert_eq!(
            evaluate_restore_eligibility(&ctx),
            Err(RestoreBlockReason::ReadOnly)
        );
        ctx.read_only = false;

        ctx.capability_available = false;
        assert_eq!(
            evaluate_restore_eligibility(&ctx),
            Err(RestoreBlockReason::CapabilityUnavailable)
        );
        ctx.capability_available = true;

        ctx.turn_running = true;
        assert_eq!(
            evaluate_restore_eligibility(&ctx),
            Err(RestoreBlockReason::TurnRunning)
        );
        ctx.turn_running = false;

        ctx.scope = DiffScopeChoice::Uncommitted;
        assert_eq!(
            evaluate_restore_eligibility(&ctx),
            Err(RestoreBlockReason::UnsupportedScope)
        );
        ctx.scope = DiffScopeChoice::Session;

        ctx.file_count = 0;
        assert_eq!(
            evaluate_restore_eligibility(&ctx),
            Err(RestoreBlockReason::NoChanges)
        );
    }

    #[test]
    fn confirm_cancel_does_nothing_and_confirm_emits_exact_request() {
        let mut ui = RestoreUiState::default();
        let turns = vec![DiffTurn {
            id: "t-2".into(),
            index: 2,
            label: "Turn 2".into(),
            at: "2026-12-01T00:00:00Z".into(),
        }];
        let ctx = eligible_ctx(DiffScopeChoice::Turn, Some("t-2"));
        ui.request_confirm(
            "sess-1".into(),
            &ctx,
            &turns,
            vec!["src/lib.rs".into()],
            false,
            NaraDisplayLang::En,
        )
        .expect("open confirm");
        ui.cancel_confirm();
        assert!(ui.take_confirmed().is_none());
        assert!(!ui.in_flight);

        ui.request_confirm(
            "sess-1".into(),
            &ctx,
            &turns,
            vec!["src/lib.rs".into()],
            true,
            NaraDisplayLang::Ko,
        )
        .expect("reopen confirm");
        assert!(
            ui.confirm
                .as_ref()
                .and_then(|c| c.removes_notice(NaraDisplayLang::Ko))
                .is_some()
        );
        let (sid, req) = ui.take_confirmed().expect("confirmed request");
        assert_eq!(sid, "sess-1");
        assert_eq!(req.turn_id.as_deref(), Some("t-2"));
        assert_eq!(req.index, None);
        assert_eq!(req.paths, vec!["src/lib.rs".to_string()]);
        assert!(req.is_valid());
        assert!(ui.in_flight);
    }

    #[test]
    fn localization_covers_notices_and_buttons() {
        let resp = RestoreFilesResponse {
            index: 0,
            restored: vec!["a.rs".into(), "b.rs".into()],
            deleted: vec![],
            lesson_capture_failed: false,
        };
        assert_eq!(
            RestoreNotice::from_response(&resp, NaraDisplayLang::Ko).text,
            "파일 2개를 되돌렸어요"
        );
        assert_eq!(
            RestoreNotice::from_response(&resp, NaraDisplayLang::En).text,
            "Restored 2 files"
        );
        assert_ne!(
            restore_button_label(NaraDisplayLang::Ko),
            restore_button_label(NaraDisplayLang::En)
        );
    }
}
