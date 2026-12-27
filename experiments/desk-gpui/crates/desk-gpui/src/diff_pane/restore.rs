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
    Loading,
    LoadError,
    ScopeMismatch,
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
            Self::Loading => lang.text("변경 내역을 불러오는 중이에요.", "Loading diff changes…"),
            Self::LoadError => lang.text(
                "변경 내역을 불러오지 못해 되돌릴 수 없어요.",
                "Cannot restore because the diff failed to load.",
            ),
            Self::ScopeMismatch => lang.text(
                "선택한 범위의 변경 내역을 먼저 새로고침하세요.",
                "Refresh the diff for the selected scope first.",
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
    pub loading: bool,
    pub has_error: bool,
    pub loaded_matches_scope: bool,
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
    if ctx.loading {
        return Err(RestoreBlockReason::Loading);
    }
    if ctx.has_error {
        return Err(RestoreBlockReason::LoadError);
    }
    match ctx.scope {
        DiffScopeChoice::Session => {}
        DiffScopeChoice::Turn if ctx.selected_turn_id.is_some_and(|s| !s.trim().is_empty()) => {}
        DiffScopeChoice::Turn | DiffScopeChoice::Uncommitted => {
            return Err(RestoreBlockReason::UnsupportedScope);
        }
    }
    if !ctx.loaded_matches_scope {
        return Err(RestoreBlockReason::ScopeMismatch);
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
    let explicit_paths: Vec<String> = paths
        .into_iter()
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .collect();
    if explicit_paths.is_empty() {
        return None;
    }
    match scope {
        DiffScopeChoice::Session => Some((
            RestoreTarget::SessionBaseline,
            RestoreFilesRequest::for_session_baseline(explicit_paths),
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
                RestoreFilesRequest::for_turn(tid.to_string(), explicit_paths),
            ))
        }
        DiffScopeChoice::Uncommitted => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreConfirmState {
    pub session_id: String,
    pub connection_generation: u64,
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
        let count = self.request.paths.len();
        if count == 1 {
            let path = &self.request.paths[0];
            match lang {
                NaraDisplayLang::Ko => format!("{path} 파일을 {target} 상태로 되돌립니다."),
                NaraDisplayLang::En => format!("Restore {path} to {target}."),
            }
        } else {
            match lang {
                NaraDisplayLang::Ko => {
                    format!("표시된 파일 {count}개를 {target} 상태로 되돌립니다.")
                }
                NaraDisplayLang::En => {
                    format!("Restore {count} shown files to {target}?")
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
pub enum RestoreNoticeKind {
    RestoredCount(usize),
    Error(String),
    Blocked(RestoreBlockReason),
}

impl RestoreNoticeKind {
    pub fn is_error(&self) -> bool {
        !matches!(self, Self::RestoredCount(_))
    }

    pub fn text(&self, lang: NaraDisplayLang) -> String {
        match self {
            Self::RestoredCount(0) => lang
                .text("되돌릴 파일이 없어요", "Nothing to restore")
                .to_string(),
            Self::RestoredCount(1) => lang
                .text("파일 1개를 되돌렸어요", "Restored 1 file")
                .to_string(),
            Self::RestoredCount(count) => match lang {
                NaraDisplayLang::Ko => format!("파일 {count}개를 되돌렸어요"),
                NaraDisplayLang::En => format!("Restored {count} files"),
            },
            Self::Error(err) => {
                if err == "server_disconnected" {
                    lang.text(
                        "되돌리기 실패: Nara 서버에 연결되지 않았습니다.",
                        "Restore failed: Not connected to Nara server.",
                    )
                    .to_string()
                } else {
                    format!("{}: {err}", lang.text("되돌리기 실패", "Restore failed"))
                }
            }
            Self::Blocked(reason) => reason.message(lang).to_string(),
        }
    }

    pub fn from_response(resp: &RestoreFilesResponse) -> Self {
        Self::RestoredCount(resp.restored.len() + resp.deleted.len())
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
    pub notice: Option<RestoreNoticeKind>,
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
        connection_generation: u64,
        ctx: &RestoreContext<'_>,
        turns: &[DiffTurn],
        paths: Vec<String>,
        removes_file: bool,
    ) -> Result<(), RestoreBlockReason> {
        if let Err(reason) = evaluate_restore_eligibility(ctx) {
            self.confirm = None;
            self.notice = Some(RestoreNoticeKind::Blocked(reason));
            return Err(reason);
        }
        let Some((target, request)) =
            build_restore_request(ctx.scope, ctx.selected_turn_id, turns, paths)
        else {
            let reason = if ctx.scope == DiffScopeChoice::Uncommitted {
                RestoreBlockReason::UnsupportedScope
            } else {
                RestoreBlockReason::NoChanges
            };
            self.confirm = None;
            self.notice = Some(RestoreNoticeKind::Blocked(reason));
            return Err(reason);
        };
        if !request.is_valid() {
            self.confirm = None;
            self.notice = Some(RestoreNoticeKind::Blocked(
                RestoreBlockReason::UnsupportedScope,
            ));
            return Err(RestoreBlockReason::UnsupportedScope);
        }
        self.confirm = Some(RestoreConfirmState {
            session_id,
            connection_generation,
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

    pub fn revalidate_confirm(
        &mut self,
        active_session_id: Option<&str>,
        current_generation: u64,
        ctx: &RestoreContext<'_>,
    ) {
        let Some(confirm) = self.confirm.as_ref() else {
            return;
        };
        if active_session_id != Some(confirm.session_id.as_str())
            || confirm.connection_generation != current_generation
        {
            self.confirm = None;
            return;
        }
        if let Err(reason) = evaluate_restore_eligibility(ctx) {
            self.confirm = None;
            self.notice = Some(RestoreNoticeKind::Blocked(reason));
        }
    }

    pub fn take_confirmed(
        &mut self,
        active_session_id: Option<&str>,
        current_generation: u64,
        ctx: &RestoreContext<'_>,
    ) -> Result<(String, u64, RestoreFilesRequest), RestoreBlockReason> {
        let Some(confirm) = self.confirm.as_ref() else {
            return Err(RestoreBlockReason::NoSession);
        };
        if active_session_id != Some(confirm.session_id.as_str())
            || confirm.connection_generation != current_generation
        {
            self.confirm = None;
            return Err(RestoreBlockReason::Offline);
        }
        if let Err(reason) = evaluate_restore_eligibility(ctx) {
            self.confirm = None;
            self.notice = Some(RestoreNoticeKind::Blocked(reason));
            return Err(reason);
        }
        if confirm.request.paths.is_empty() || !confirm.request.is_valid() {
            self.confirm = None;
            self.notice = Some(RestoreNoticeKind::Blocked(RestoreBlockReason::NoChanges));
            return Err(RestoreBlockReason::NoChanges);
        }
        let state = self.confirm.take().expect("confirmed state");
        self.in_flight = true;
        self.notice = None;
        Ok((state.session_id, state.connection_generation, state.request))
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
            loading: false,
            has_error: false,
            loaded_matches_scope: true,
            scope,
            selected_turn_id: turn_id,
            file_count: 2,
        }
    }

    #[test]
    fn eligibility_fails_closed_for_unavailable_states() {
        let mut ctx = eligible_ctx(DiffScopeChoice::Session, None);
        assert_eq!(evaluate_restore_eligibility(&ctx), Ok(()));

        ctx.loading = true;
        assert_eq!(
            evaluate_restore_eligibility(&ctx),
            Err(RestoreBlockReason::Loading)
        );
        ctx.loading = false;

        ctx.has_error = true;
        assert_eq!(
            evaluate_restore_eligibility(&ctx),
            Err(RestoreBlockReason::LoadError)
        );
        ctx.has_error = false;

        ctx.loaded_matches_scope = false;
        assert_eq!(
            evaluate_restore_eligibility(&ctx),
            Err(RestoreBlockReason::ScopeMismatch)
        );
        ctx.loaded_matches_scope = true;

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
    fn confirm_requires_explicit_paths_and_revalidates_generation_and_status() {
        let mut ui = RestoreUiState::default();
        let turns = vec![DiffTurn {
            id: "t-2".into(),
            index: 2,
            label: "Turn 2".into(),
            at: "2026-12-01T00:00:00Z".into(),
        }];
        let ctx = eligible_ctx(DiffScopeChoice::Turn, Some("t-2"));
        assert_eq!(
            ui.request_confirm("sess-1".into(), 7, &ctx, &turns, vec![], false),
            Err(RestoreBlockReason::NoChanges)
        );

        ui.request_confirm(
            "sess-1".into(),
            7,
            &ctx,
            &turns,
            vec!["src/lib.rs".into()],
            false,
        )
        .expect("open confirm");
        ui.cancel_confirm();
        assert!(ui.take_confirmed(Some("sess-1"), 7, &ctx).is_err());
        assert!(!ui.in_flight);

        ui.request_confirm(
            "sess-1".into(),
            7,
            &ctx,
            &turns,
            vec!["src/lib.rs".into()],
            true,
        )
        .expect("reopen confirm");
        assert_eq!(
            ui.take_confirmed(Some("sess-1"), 8, &ctx),
            Err(RestoreBlockReason::Offline)
        );
        assert!(ui.confirm.is_none());

        ui.request_confirm(
            "sess-1".into(),
            8,
            &ctx,
            &turns,
            vec!["src/lib.rs".into()],
            true,
        )
        .expect("reopen confirm 2");
        let mut running_ctx = ctx;
        running_ctx.turn_running = true;
        ui.revalidate_confirm(Some("sess-1"), 8, &running_ctx);
        assert!(ui.confirm.is_none());
        assert_eq!(
            ui.notice,
            Some(RestoreNoticeKind::Blocked(RestoreBlockReason::TurnRunning))
        );

        ui.request_confirm(
            "sess-1".into(),
            8,
            &ctx,
            &turns,
            vec!["src/lib.rs".into()],
            true,
        )
        .expect("reopen confirm 3");
        let (sid, req_gen, req) = ui
            .take_confirmed(Some("sess-1"), 8, &ctx)
            .expect("confirmed request");
        assert_eq!(sid, "sess-1");
        assert_eq!(req_gen, 8);
        assert_eq!(req.turn_id.as_deref(), Some("t-2"));
        assert_eq!(req.paths, vec!["src/lib.rs".to_string()]);
        assert!(ui.in_flight);
    }

    #[test]
    fn live_localization_updates_restore_notices_and_buttons() {
        let resp = RestoreFilesResponse {
            index: 0,
            restored: vec!["a.rs".into(), "b.rs".into()],
            deleted: vec![],
            lesson_capture_failed: false,
        };
        let notice = RestoreNoticeKind::from_response(&resp);
        assert_eq!(notice.text(NaraDisplayLang::Ko), "파일 2개를 되돌렸어요");
        assert_eq!(notice.text(NaraDisplayLang::En), "Restored 2 files");
        let offline = RestoreNoticeKind::Error("server_disconnected".into());
        assert_ne!(
            offline.text(NaraDisplayLang::Ko),
            offline.text(NaraDisplayLang::En)
        );
        assert_ne!(
            restore_button_label(NaraDisplayLang::Ko),
            restore_button_label(NaraDisplayLang::En)
        );
    }
}
