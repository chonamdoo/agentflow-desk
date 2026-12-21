use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use desk_protocol::{
    DeskClient, PersonalBotSummary, PersonalChatAnswer, PersonalChatItem, PersonalConnection,
    PersonalConnectionRow, PersonalGrantKey, PersonalMailTarget, PersonalManagementResponse,
    PersonalOAuthCompleteResponse, PersonalRequestGuard, PersonalRevokePreviewResponse,
    PersonalService, PersonalWorkflowSummary, personal_connection_is_current,
    personal_error_label_ko, personal_error_reason,
};
use gpui::{
    Context, FocusHandle, Focusable, FontWeight, InteractiveElement, IntoElement, KeyDownEvent,
    ParentElement, Render, SharedString, Styled, Window, div, prelude::*, px, rgb, rgba,
};
use serde_json::{Value, json};

use crate::composer::ComposerBuffer;
use crate::theme::{
    StatusTone, ThemeMode, ThemePalette, danger_pill_colors, dim, opacity, primary_action_style,
    radius, space, status_pill, type_scale,
};

#[derive(Debug, Clone, PartialEq, Eq)]
enum PersonalFieldKey {
    ClientId,
    Alias,
    QueryDate,
    QuerySearch,
    QueryMinutes,
}

#[derive(Debug, Clone)]
struct PendingOAuth {
    service: PersonalService,
    state: String,
    session: String,
    authorize_url: String,
    expires_at: i64,
}

#[derive(Debug, Clone)]
struct SelectedScope {
    bot_id: String,
    conversation_id: String,
    workflows: Vec<PersonalWorkflowSummary>,
}

#[derive(Debug, Clone)]
struct VerifiedAnswer {
    connection_id: String,
    connection_version: i64,
    grant: PersonalGrantKey,
    query: Value,
    answer: PersonalChatAnswer,
}

#[derive(Debug, Clone)]
struct VerifiedWorkflowOutcome {
    connection_id: String,
    connection_version: i64,
    grant: PersonalGrantKey,
    summary: String,
}

pub struct PersonalConnectionsView {
    pub focus_handle: FocusHandle,
    pub theme_mode: ThemeMode,
    pub gate_blocked: bool,
    client_slot: Option<Arc<Mutex<Option<DeskClient>>>>,
    runtime: Option<Arc<tokio::runtime::Runtime>>,
    guard: PersonalRequestGuard,
    active_task: Option<tokio::task::AbortHandle>,
    management: Option<PersonalManagementResponse>,
    selected_connection_id: Option<String>,
    selected_service: Option<PersonalService>,
    pending_oauth: Option<PendingOAuth>,
    remember_secrets: bool,
    busy: bool,
    notice: Option<String>,
    error_message: Option<String>,
    active_field: Option<PersonalFieldKey>,
    client_id_buf: ComposerBuffer,
    alias_buf: ComposerBuffer,
    query_date_buf: ComposerBuffer,
    query_search_buf: ComposerBuffer,
    query_minutes_buf: ComposerBuffer,
    bots: Vec<PersonalBotSummary>,
    scope: Option<SelectedScope>,
    answer: Option<VerifiedAnswer>,
    workflow_outcome: Option<VerifiedWorkflowOutcome>,
    selected_mail_target: Option<PersonalMailTarget>,
    confirm_disconnect: bool,
    revoke_preview: Option<PersonalRevokePreviewResponse>,
    personal_action_cap_allowed: bool,
    actions_panel: crate::parity_panels::PersonalActionsPanelState,
}

impl Focusable for PersonalConnectionsView {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

fn service_name_ko(kind: &str) -> &'static str {
    match kind {
        "gmail" => "Gmail",
        "google_calendar" => "Google 캘린더",
        _ => "개인 계정",
    }
}

fn status_badge_ko(status: &str) -> (&'static str, StatusTone) {
    match status {
        "readable" => ("조회 허용됨", StatusTone::Done),
        "connected" => ("연결됨", StatusTone::Done),
        "reauth_required" => ("재인증 필요", StatusTone::Failed),
        "insufficient_scope" => ("권한 부족", StatusTone::Needs),
        "source_unavailable" => ("일시 장애", StatusTone::Failed),
        "refresh_required" => ("인증 갱신 필요", StatusTone::Needs),
        "cleanup_pending" => ("해제 중", StatusTone::Needs),
        _ => ("상태 미확인", StatusTone::Idle),
    }
}

fn operation_name_ko(op: &str) -> &'static str {
    match op {
        "mail.list" => "메일 목록",
        "mail.read" => "선택한 메일 본문",
        "calendar.availability" => "빈 시간",
        _ => "조회",
    }
}

fn provider_status_ko(status: &str) -> &'static str {
    match status {
        "verified" => "최근 조회 성공",
        "reauth_required" => "제공자 재인증 필요",
        _ => "제공자 상태 미확인",
    }
}

fn connection_ready(c: &PersonalConnection) -> bool {
    (c.status == "readable" || c.status == "connected") && c.provider_status != "reauth_required"
}

fn grant_allowed(c: &PersonalConnection, key: &PersonalGrantKey) -> bool {
    c.grants.iter().any(|g| {
        g.valid
            && g.bot_id == key.bot_id
            && g.context_kind == key.context_kind
            && g.context_id == key.context_id
            && g.operation == key.operation
    })
}

fn default_seoul_date() -> String {
    let now = chrono::Utc::now() + chrono::Duration::hours(9);
    now.format("%Y-%m-%d").to_string()
}

fn set_buf_text(buf: &mut ComposerBuffer, text: &str) {
    *buf = ComposerBuffer::new();
    buf.replace_text_in_range(None, text);
}

fn next_day_iso(date: &str) -> String {
    chrono::NaiveDate::parse_from_str(date.trim(), "%Y-%m-%d")
        .ok()
        .and_then(|d| d.succ_opt())
        .map(|d| format!("{d}T00:00:00+09:00"))
        .unwrap_or_else(|| format!("{}T23:59:59+09:00", date.trim()))
}

impl PersonalConnectionsView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut query_date_buf = ComposerBuffer::new();
        set_buf_text(&mut query_date_buf, &default_seoul_date());
        let mut query_minutes_buf = ComposerBuffer::new();
        set_buf_text(&mut query_minutes_buf, "60");
        Self {
            focus_handle: cx.focus_handle(),
            theme_mode: ThemeMode::Dark,
            gate_blocked: false,
            client_slot: None,
            runtime: None,
            guard: PersonalRequestGuard::default(),
            active_task: None,
            management: None,
            selected_connection_id: None,
            selected_service: None,
            pending_oauth: None,
            remember_secrets: false,
            busy: false,
            notice: None,
            error_message: None,
            active_field: None,
            client_id_buf: ComposerBuffer::new(),
            alias_buf: ComposerBuffer::new(),
            query_date_buf,
            query_search_buf: ComposerBuffer::new(),
            query_minutes_buf,
            bots: Vec::new(),
            scope: None,
            answer: None,
            workflow_outcome: None,
            selected_mail_target: None,
            confirm_disconnect: false,
            revoke_preview: None,
            personal_action_cap_allowed: false,
            actions_panel: crate::parity_panels::PersonalActionsPanelState::default(),
        }
    }

    pub fn set_backend_context(
        &mut self,
        client_slot: Arc<Mutex<Option<DeskClient>>>,
        runtime: Arc<tokio::runtime::Runtime>,
        cx: &mut Context<Self>,
    ) {
        self.client_slot = Some(client_slot);
        self.runtime = Some(runtime);
        self.reload(cx);
    }

    pub fn set_gate_blocked(&mut self, blocked: bool, cx: &mut Context<Self>) {
        if self.gate_blocked != blocked {
            self.gate_blocked = blocked;
            if blocked {
                self.invalidate_transient_state();
            }
            cx.notify();
        }
    }

    pub fn set_personal_action_capability(
        &mut self,
        caps: Option<&desk_protocol::Capabilities>,
        cx: &mut Context<Self>,
    ) {
        let allowed = desk_protocol::parity::is_personal_action_available(caps);
        if self.personal_action_cap_allowed != allowed {
            self.personal_action_cap_allowed = allowed;
            if !allowed {
                self.actions_panel.actions.clear();
                self.actions_panel.state = crate::parity_panels::ParityLoadState::Forbidden(
                    "개인 작업 실행 권한이 확인되지 않았습니다.".to_string(),
                );
            }
            cx.notify();
        }
    }

    pub fn reload_personal_actions(&mut self, cx: &mut Context<Self>) {
        if !self.personal_action_cap_allowed {
            self.actions_panel.actions.clear();
            self.actions_panel.state = crate::parity_panels::ParityLoadState::Forbidden(
                "개인 작업 실행 권한이 확인되지 않았습니다.".to_string(),
            );
            cx.notify();
            return;
        }
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.actions_panel.state = crate::parity_panels::ParityLoadState::Failed(err);
                cx.notify();
                return;
            }
        };
        self.actions_panel.state = crate::parity_panels::ParityLoadState::Loading;
        self.spawn_task(
            cx,
            async move { client.list_personal_actions().await },
            move |view, result, _| match result {
                Ok(actions) => {
                    view.actions_panel.state = if actions.is_empty() {
                        crate::parity_panels::ParityLoadState::Empty
                    } else {
                        crate::parity_panels::ParityLoadState::Ready
                    };
                    view.actions_panel.actions = actions;
                }
                Err(err) => {
                    view.actions_panel.state = if err.is_forbidden() {
                        crate::parity_panels::ParityLoadState::Forbidden(err.to_string())
                    } else {
                        crate::parity_panels::ParityLoadState::Failed(err.to_string())
                    };
                }
            },
        );
    }

    pub fn execute_personal_action(&mut self, action_id: String, cx: &mut Context<Self>) {
        if !self.personal_action_cap_allowed || self.gate_blocked {
            self.error_message =
                Some("개인 작업 실행 권한이 없거나 안전 게이트가 닫혀 있습니다.".to_string());
            cx.notify();
            return;
        }
        let Some(cached) = self
            .actions_panel
            .actions
            .iter()
            .find(|a| a.action_id == action_id)
            .cloned()
        else {
            return;
        };
        if !cached.can_execute() {
            self.error_message = Some("승인 완료된 대기 작업만 실행할 수 있습니다.".to_string());
            cx.notify();
            return;
        }
        let Some(expected_decision) = cached.decision() else {
            self.error_message = Some("승인 결속 정보가 부족합니다.".to_string());
            cx.notify();
            return;
        };
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        self.actions_panel.busy_action_id = Some(action_id.clone());
        self.spawn_task(
            cx,
            async move {
                let latest = client.get_personal_action(&action_id).await?;
                if !latest.can_execute() || latest.decision().as_ref() != Some(&expected_decision) {
                    return Err(desk_protocol::DeskError::Protocol(
                        "permission_changed".to_string(),
                    ));
                }
                client
                    .execute_personal_action(&action_id, &expected_decision)
                    .await
            },
            move |view, result, _| {
                view.actions_panel.busy_action_id = None;
                match result {
                    Ok(outcome) => view.actions_panel.apply_outcome(outcome),
                    Err(err) => {
                        let code = personal_error_reason(&err);
                        view.error_message = Some(personal_error_label_ko(&code).to_string());
                    }
                }
            },
        );
    }

    pub fn reconcile_personal_action(&mut self, action_id: String, cx: &mut Context<Self>) {
        if !self.personal_action_cap_allowed {
            return;
        }
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        self.actions_panel.busy_action_id = Some(action_id.clone());
        self.spawn_task(
            cx,
            async move { client.reconcile_personal_action(&action_id, None).await },
            move |view, result, _| {
                view.actions_panel.busy_action_id = None;
                match result {
                    Ok(outcome) => view.actions_panel.apply_outcome(outcome),
                    Err(err) => {
                        let code = personal_error_reason(&err);
                        view.error_message = Some(personal_error_label_ko(&code).to_string());
                    }
                }
            },
        );
    }

    pub fn load_personal_action_audit(&mut self, action_id: String, cx: &mut Context<Self>) {
        if !self.personal_action_cap_allowed {
            return;
        }
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        self.spawn_task(
            cx,
            async move {
                let entries = client.get_personal_action_audit(&action_id).await?;
                Ok((action_id, entries))
            },
            move |view, result, _| match result {
                Ok((id, entries)) => view.actions_panel.apply_audit(id, entries),
                Err(err) => {
                    let code = personal_error_reason(&err);
                    view.error_message = Some(personal_error_label_ko(&code).to_string());
                }
            },
        );
    }

    fn current_client(&self) -> Result<DeskClient, String> {
        let slot = self
            .client_slot
            .as_ref()
            .ok_or_else(|| "서버 연결이 아직 초기화되지 않았습니다.".to_string())?;
        let guard = slot
            .lock()
            .map_err(|_| "클라이언트 잠금 오류".to_string())?;
        guard
            .as_ref()
            .cloned()
            .ok_or_else(|| "실행 중인 AgentFlow 서버에 연결되어 있지 않습니다.".to_string())
    }

    fn invalidate_transient_state(&mut self) {
        self.guard.advance();
        if let Some(handle) = self.active_task.take() {
            handle.abort();
        }
        if let Some(pending) = self.pending_oauth.take()
            && let (Ok(client), Some(runtime)) = (self.current_client(), self.runtime.clone())
        {
            runtime.spawn(async move {
                let _ = client
                    .cancel_personal_oauth(&pending.service.kind, &pending.state, &pending.session)
                    .await;
            });
        }
        self.busy = false;
        self.answer = None;
        self.workflow_outcome = None;
        self.selected_mail_target = None;
        self.confirm_disconnect = false;
        self.revoke_preview = None;
    }

    fn clear_results(&mut self) {
        self.answer = None;
        self.workflow_outcome = None;
        self.selected_mail_target = None;
    }

    fn selected_connection(&self) -> Option<&PersonalConnection> {
        let target_id = self.selected_connection_id.as_deref()?;
        self.management
            .as_ref()?
            .connections
            .iter()
            .find_map(|row| row.as_active().filter(|c| c.connection_id == target_id))
    }

    fn apply_management(&mut self, fresh: PersonalManagementResponse) {
        let prev_selected = self.selected_connection().cloned();
        let next_selected = self
            .selected_connection_id
            .as_deref()
            .and_then(|id| {
                fresh
                    .connections
                    .iter()
                    .find_map(|row| row.as_active().filter(|c| c.connection_id == id))
            })
            .cloned();
        if prev_selected
            .as_ref()
            .map(|c| (&c.connection_id, c.version, &c.grants))
            != next_selected
                .as_ref()
                .map(|c| (&c.connection_id, c.version, &c.grants))
        {
            self.clear_results();
            self.confirm_disconnect = false;
            self.revoke_preview = None;
            if let Some(conn) = &next_selected {
                set_buf_text(&mut self.alias_buf, conn.alias.as_deref().unwrap_or(""));
            } else {
                self.selected_connection_id = None;
                self.scope = None;
            }
        }
        self.management = Some(fresh);
    }

    fn spawn_task<T, F, A>(&mut self, cx: &mut Context<Self>, work: F, apply: A) -> u64
    where
        T: Send + 'static,
        F: std::future::Future<Output = Result<T, desk_protocol::DeskError>> + Send + 'static,
        A: FnOnce(&mut Self, Result<T, desk_protocol::DeskError>, &mut Context<Self>) + 'static,
    {
        let req_seq = self.guard.advance();
        if let Some(handle) = self.active_task.take() {
            handle.abort();
        }
        let Some(runtime) = self.runtime.clone() else {
            self.error_message = Some("백엔드 런타임이 준비되지 않았습니다.".to_string());
            cx.notify();
            return req_seq;
        };
        self.busy = true;
        self.error_message = None;
        cx.notify();
        let (tx, rx) = async_channel::bounded::<Result<T, desk_protocol::DeskError>>(1);
        let join = runtime.spawn(async move {
            let outcome = work.await;
            let _ = tx.send(outcome).await;
        });
        self.active_task = Some(join.abort_handle());
        cx.spawn(async move |this, cx| {
            if let Ok(result) = rx.recv().await {
                let _ = this.update(cx, |view, cx| {
                    if !view.guard.matches(req_seq) {
                        return;
                    }
                    view.active_task = None;
                    view.busy = false;
                    apply(view, result, cx);
                    cx.notify();
                });
            }
        })
        .detach();
        req_seq
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        if self.gate_blocked || self.pending_oauth.is_some() {
            return;
        }
        let client = match self.current_client() {
            Ok(c) => c,
            Err(_) => return,
        };
        self.spawn_task(
            cx,
            async move { client.get_personal_management().await },
            |view, result, _| match result {
                Ok(page) => view.apply_management(page),
                Err(err) => {
                    let code = personal_error_reason(&err);
                    view.management = None;
                    view.clear_results();
                    view.error_message = Some(personal_error_label_ko(&code).to_string());
                }
            },
        );
    }

    fn select_connection(&mut self, connection_id: String, cx: &mut Context<Self>) {
        self.invalidate_transient_state();
        self.selected_service = None;
        self.selected_connection_id = Some(connection_id.clone());
        self.scope = None;
        if let Some(conn) = self.selected_connection().cloned() {
            set_buf_text(&mut self.alias_buf, conn.alias.as_deref().unwrap_or(""));
        }
        self.reload(cx);
    }

    fn start_service_connect(&mut self, service: PersonalService, cx: &mut Context<Self>) {
        self.invalidate_transient_state();
        self.selected_connection_id = None;
        self.selected_service = Some(service);
        self.remember_secrets = false;
        self.notice = None;
        self.error_message = None;
        cx.notify();
    }

    fn begin_oauth(&mut self, cx: &mut Context<Self>) {
        let Some(service) = self.selected_service.clone() else {
            return;
        };
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        let client_id = if service.configured {
            None
        } else {
            let trimmed = self.client_id_buf.text().trim().to_string();
            if trimmed.is_empty() {
                self.error_message = Some("OAuth 클라이언트 ID를 입력하세요.".to_string());
                cx.notify();
                return;
            }
            Some(trimmed)
        };
        let remember = self.remember_secrets;
        let svc_clone = service.clone();
        self.spawn_task(
            cx,
            async move {
                client
                    .start_personal_oauth(
                        &svc_clone.kind,
                        client_id.as_deref(),
                        remember,
                        &svc_clone.scopes,
                    )
                    .await
            },
            move |view, result, cx| match result {
                Ok(started) => {
                    let authorize_url = started.authorize_url.clone();
                    let pending = PendingOAuth {
                        service: service.clone(),
                        state: started.state,
                        session: started.session,
                        authorize_url: authorize_url.clone(),
                        expires_at: started.expires_at,
                    };
                    view.pending_oauth = Some(pending.clone());
                    view.notice =
                        Some("브라우저에서 Google 계정을 선택하고 권한을 확인하세요.".to_string());
                    cx.open_url(&authorize_url);
                    view.poll_oauth_completion(pending, cx);
                }
                Err(err) => {
                    let code = personal_error_reason(&err);
                    view.error_message = Some(personal_error_label_ko(&code).to_string());
                }
            },
        );
    }

    fn poll_oauth_completion(&mut self, pending: PendingOAuth, cx: &mut Context<Self>) {
        let client = match self.current_client() {
            Ok(c) => c,
            Err(_) => return,
        };
        self.spawn_task(
            cx,
            async move {
                loop {
                    let now_ms = chrono::Utc::now().timestamp_millis();
                    if now_ms >= pending.expires_at {
                        return Err(desk_protocol::DeskError::Protocol(
                            "reauth_required".to_string(),
                        ));
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
                    match client
                        .complete_personal_oauth(
                            &pending.service.kind,
                            &pending.state,
                            &pending.session,
                        )
                        .await?
                    {
                        PersonalOAuthCompleteResponse::Waiting { .. } => continue,
                        PersonalOAuthCompleteResponse::Linked { connection_id, .. } => {
                            let page = client.get_personal_management().await?;
                            return Ok((connection_id, page));
                        }
                    }
                }
            },
            |view, result, _| {
                view.pending_oauth = None;
                match result {
                    Ok((connection_id, page)) => {
                        view.selected_service = None;
                        view.selected_connection_id = Some(connection_id);
                        view.apply_management(page);
                        view.notice =
                            Some("인증이 끝났습니다. 허용할 작업을 선택하세요.".to_string());
                    }
                    Err(err) => {
                        let code = personal_error_reason(&err);
                        view.error_message = Some(personal_error_label_ko(&code).to_string());
                    }
                }
            },
        );
    }

    fn save_alias(&mut self, cx: &mut Context<Self>) {
        let Some(conn) = self.selected_connection().cloned() else {
            return;
        };
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        let alias = self.alias_buf.text().to_string();
        self.clear_results();
        self.spawn_task(
            cx,
            async move {
                client
                    .set_personal_alias(&conn.connection_id, conn.version, &alias)
                    .await?;
                client.get_personal_management().await
            },
            |view, result, _| match result {
                Ok(page) => {
                    view.apply_management(page);
                    view.notice = Some("별칭을 저장했습니다.".to_string());
                }
                Err(err) => {
                    let code = personal_error_reason(&err);
                    view.error_message = Some(personal_error_label_ko(&code).to_string());
                }
            },
        );
    }

    fn refresh_connection(&mut self, cx: &mut Context<Self>) {
        let Some(conn) = self.selected_connection().cloned() else {
            return;
        };
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        self.clear_results();
        self.spawn_task(
            cx,
            async move {
                client
                    .refresh_personal_oauth(&conn.connector_id, &conn.connection_id)
                    .await?;
                client.get_personal_management().await
            },
            |view, result, _| match result {
                Ok(page) => {
                    view.apply_management(page);
                    view.notice = Some("인증을 갱신했습니다.".to_string());
                }
                Err(err) => {
                    let code = personal_error_reason(&err);
                    view.error_message = Some(personal_error_label_ko(&code).to_string());
                }
            },
        );
    }

    fn load_bots(&mut self, cx: &mut Context<Self>) {
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        self.clear_results();
        self.spawn_task(
            cx,
            async move { client.list_active_personal_bots().await },
            |view, result, _| match result {
                Ok(bots) => {
                    view.scope = None;
                    view.notice = Some(if bots.is_empty() {
                        "활성 봇이 없습니다.".to_string()
                    } else {
                        "봇을 선택하세요.".to_string()
                    });
                    view.bots = bots;
                }
                Err(err) => {
                    let code = personal_error_reason(&err);
                    view.error_message = Some(personal_error_label_ko(&code).to_string());
                }
            },
        );
    }

    fn select_bot(&mut self, bot_id: String, cx: &mut Context<Self>) {
        let Some(conn) = self.selected_connection().cloned() else {
            return;
        };
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        self.clear_results();
        self.scope = None;
        self.spawn_task(
            cx,
            async move {
                let conversation_id = client.resolve_personal_direct_conversation(&bot_id).await?;
                let workflows = if conn.kind == "gmail" {
                    client
                        .list_personal_bot_workflows(&bot_id, &conn.connection_id)
                        .await?
                } else {
                    Vec::new()
                };
                Ok(SelectedScope {
                    bot_id,
                    conversation_id,
                    workflows,
                })
            },
            |view, result, _| match result {
                Ok(scope) => {
                    view.scope = Some(scope);
                }
                Err(err) => {
                    let code = personal_error_reason(&err);
                    view.error_message = Some(personal_error_label_ko(&code).to_string());
                }
            },
        );
    }

    fn toggle_grant(&mut self, grant: PersonalGrantKey, allow: bool, cx: &mut Context<Self>) {
        let Some(conn) = self.selected_connection().cloned() else {
            return;
        };
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        self.clear_results();
        self.spawn_task(
            cx,
            async move {
                client
                    .set_personal_permission(&conn.connection_id, &grant, allow)
                    .await?;
                client.get_personal_management().await
            },
            move |view, result, _| match result {
                Ok(page) => {
                    view.apply_management(page);
                    view.notice = Some(
                        if allow {
                            "조회 허용을 저장했습니다."
                        } else {
                            "조회 허용을 해제했습니다."
                        }
                        .to_string(),
                    );
                }
                Err(err) => {
                    let code = personal_error_reason(&err);
                    view.error_message = Some(personal_error_label_ko(&code).to_string());
                }
            },
        );
    }

    fn execute_read(
        &mut self,
        target: Option<(Value, PersonalMailTarget)>,
        cx: &mut Context<Self>,
    ) {
        let Some(conn) = self.selected_connection().cloned() else {
            return;
        };
        let Some(scope) = self.scope.clone() else {
            return;
        };
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        let date = self.query_date_buf.text().trim().to_string();
        let start = format!("{date}T00:00:00+09:00");
        let end = next_day_iso(&date);
        let operation = if conn.kind == "google_calendar" {
            "calendar.availability"
        } else if target.is_some() {
            "mail.read"
        } else {
            "mail.list"
        };
        let (base_query, args) = if let Some((verified_query, mail_target)) = target {
            (
                verified_query.clone(),
                json!({
                    "search": verified_query,
                    "target": mail_target,
                }),
            )
        } else {
            let base = if conn.kind == "google_calendar" {
                let mins = self
                    .query_minutes_buf
                    .text()
                    .trim()
                    .parse::<i64>()
                    .unwrap_or(60)
                    .clamp(1, 1440);
                json!({
                    "start": start,
                    "end": end,
                    "timeZone": "Asia/Seoul",
                    "calendars": ["primary"],
                    "minMinutes": mins,
                })
            } else {
                json!({
                    "start": start,
                    "end": end,
                    "timeZone": "Asia/Seoul",
                    "mailbox": "INBOX",
                    "limit": 10,
                    "search": self.query_search_buf.text().trim(),
                })
            };
            (base.clone(), base)
        };
        let expected_grant = PersonalGrantKey {
            bot_id: scope.bot_id.clone(),
            context_kind: "direct".to_string(),
            context_id: scope.conversation_id.clone(),
            operation: operation.to_string(),
        };
        let request_id = format!(
            "gpui-{}-{}",
            self.guard.current().wrapping_add(1),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        );
        self.clear_results();
        let grant_for_apply = expected_grant.clone();
        self.spawn_task(
            cx,
            async move {
                let answer = client
                    .execute_personal_chat_read(
                        &scope.bot_id,
                        &scope.conversation_id,
                        &conn.connection_id,
                        operation,
                        &request_id,
                        args,
                    )
                    .await?;
                let fresh = client.get_personal_management().await?;
                if !personal_connection_is_current(&fresh, &conn, Some(&expected_grant)) {
                    return Err(desk_protocol::DeskError::Protocol(
                        "permission_changed".to_string(),
                    ));
                }
                Ok((answer, fresh, conn.connection_id, conn.version, base_query))
            },
            move |view, result, _| match result {
                Ok((answer, fresh, connection_id, connection_version, query)) => {
                    view.apply_management(fresh);
                    if view.selected_connection().is_some_and(|c| {
                        c.connection_id == connection_id
                            && c.version == connection_version
                            && connection_ready(c)
                            && grant_allowed(c, &grant_for_apply)
                    }) {
                        view.answer = Some(VerifiedAnswer {
                            connection_id,
                            connection_version,
                            grant: grant_for_apply,
                            query,
                            answer,
                        });
                    }
                }
                Err(err) => {
                    let code = personal_error_reason(&err);
                    view.error_message = Some(personal_error_label_ko(&code).to_string());
                }
            },
        );
    }

    fn run_workflow(&mut self, workflow: PersonalWorkflowSummary, cx: &mut Context<Self>) {
        let Some(conn) = self.selected_connection().cloned() else {
            return;
        };
        let Some(scope) = self.scope.clone() else {
            return;
        };
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        let expected_grant = PersonalGrantKey {
            bot_id: scope.bot_id.clone(),
            context_kind: "workflow".to_string(),
            context_id: workflow.workflow_id.clone(),
            operation: "mail.list".to_string(),
        };
        let tz = workflow
            .definition
            .steps
            .first()
            .and_then(|s| s.args.as_ref())
            .and_then(|a| a.get("timeZone"))
            .and_then(Value::as_str)
            .unwrap_or("Asia/Seoul")
            .to_string();
        let run_id = format!(
            "gpui-wf-{}-{}",
            self.guard.current().wrapping_add(1),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        );
        self.clear_results();
        let grant_for_apply = expected_grant.clone();
        self.spawn_task(
            cx,
            async move {
                let outcome = client
                    .run_personal_bot_workflow(&scope.bot_id, &workflow.workflow_id, &run_id)
                    .await?;
                let fresh = client.get_personal_management().await?;
                if !personal_connection_is_current(&fresh, &conn, Some(&expected_grant)) {
                    return Err(desk_protocol::DeskError::Protocol(
                        "permission_changed".to_string(),
                    ));
                }
                let summary = format!(
                    "{} #{} · {} · 조회 {}건 · 필터 통과 {}건",
                    service_name_ko(&conn.kind),
                    conn.number,
                    tz,
                    outcome.read_count,
                    outcome.filtered_count
                );
                Ok((summary, fresh, conn.connection_id, conn.version))
            },
            move |view, result, _| match result {
                Ok((summary, fresh, connection_id, connection_version)) => {
                    view.apply_management(fresh);
                    if view.selected_connection().is_some_and(|c| {
                        c.connection_id == connection_id
                            && c.version == connection_version
                            && connection_ready(c)
                            && grant_allowed(c, &grant_for_apply)
                    }) {
                        view.workflow_outcome = Some(VerifiedWorkflowOutcome {
                            connection_id,
                            connection_version,
                            grant: grant_for_apply,
                            summary,
                        });
                    }
                }
                Err(err) => {
                    let code = personal_error_reason(&err);
                    view.error_message = Some(personal_error_label_ko(&code).to_string());
                }
            },
        );
    }

    fn unlink_connection(
        &mut self,
        connection_id: String,
        reauth_kind: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        self.clear_results();
        self.confirm_disconnect = false;
        self.revoke_preview = None;
        self.spawn_task(
            cx,
            async move {
                client.unlink_personal_connection(&connection_id).await?;
                client.get_personal_management().await
            },
            move |view, result, _| match result {
                Ok(page) => {
                    view.selected_connection_id = None;
                    view.scope = None;
                    if let Some(kind) = reauth_kind {
                        view.selected_service =
                            page.services.iter().find(|s| s.kind == kind).cloned();
                        view.remember_secrets = false;
                    }
                    view.apply_management(page);
                    view.notice = Some(
                        "로컬 연결을 해제했습니다. 제공자 취소는 요청하지 않았습니다.".to_string(),
                    );
                }
                Err(err) => {
                    let code = personal_error_reason(&err);
                    view.error_message = Some(personal_error_label_ko(&code).to_string());
                }
            },
        );
    }

    fn load_revoke_preview(&mut self, cx: &mut Context<Self>) {
        let Some(conn) = self.selected_connection().cloned() else {
            return;
        };
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        self.spawn_task(
            cx,
            async move {
                client
                    .preview_personal_revoke(&conn.connector_id, &conn.connection_id)
                    .await
            },
            |view, result, _| match result {
                Ok(preview) => {
                    view.revoke_preview = Some(preview);
                }
                Err(err) => {
                    let code = personal_error_reason(&err);
                    view.error_message = Some(personal_error_label_ko(&code).to_string());
                }
            },
        );
    }

    fn confirm_provider_revoke(&mut self, cx: &mut Context<Self>) {
        let Some(conn) = self.selected_connection().cloned() else {
            return;
        };
        let Some(preview) = self.revoke_preview.clone() else {
            return;
        };
        let client = match self.current_client() {
            Ok(c) => c,
            Err(err) => {
                self.error_message = Some(err);
                cx.notify();
                return;
            }
        };
        self.clear_results();
        self.confirm_disconnect = false;
        self.revoke_preview = None;
        self.spawn_task(
            cx,
            async move {
                let outcome = client
                    .confirm_personal_revoke(
                        &conn.connector_id,
                        &conn.connection_id,
                        &preview.preview_id,
                    )
                    .await?;
                let page = client.get_personal_management().await?;
                Ok((outcome, page))
            },
            |view, result, _| match result {
                Ok((outcome, page)) => {
                    view.selected_connection_id = None;
                    view.scope = None;
                    view.apply_management(page);
                    let local_label = if outcome.local_deleted {
                        "로컬 삭제 완료"
                    } else {
                        "로컬 정리 대기"
                    };
                    let remote_label = match outcome.remote.as_str() {
                        "accepted" => "접수",
                        "failed" => "실패",
                        _ => "미확인",
                    };
                    view.notice = Some(format!("{local_label} · 제공자 취소 {remote_label}"));
                }
                Err(err) => {
                    let code = personal_error_reason(&err);
                    view.error_message = Some(personal_error_label_ko(&code).to_string());
                }
            },
        );
    }

    fn active_buffer_mut(&mut self) -> Option<&mut ComposerBuffer> {
        match self.active_field.as_ref()? {
            PersonalFieldKey::ClientId => Some(&mut self.client_id_buf),
            PersonalFieldKey::Alias => Some(&mut self.alias_buf),
            PersonalFieldKey::QueryDate => Some(&mut self.query_date_buf),
            PersonalFieldKey::QuerySearch => Some(&mut self.query_search_buf),
            PersonalFieldKey::QueryMinutes => Some(&mut self.query_minutes_buf),
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        if key == "escape" {
            self.active_field = None;
            self.selected_service = None;
            self.invalidate_transient_state();
            cx.notify();
            return;
        }
        if key == "enter" {
            match self.active_field.clone() {
                Some(PersonalFieldKey::ClientId) => self.begin_oauth(cx),
                Some(PersonalFieldKey::Alias) => self.save_alias(cx),
                Some(
                    PersonalFieldKey::QueryDate
                    | PersonalFieldKey::QuerySearch
                    | PersonalFieldKey::QueryMinutes,
                ) => self.execute_read(None, cx),
                None => {}
            }
            return;
        }
        if let Some(buf) = self.active_buffer_mut() {
            if key == "backspace" {
                buf.backspace();
                cx.notify();
            } else if key == "delete" {
                buf.delete();
                cx.notify();
            } else if key == "left" {
                buf.move_left();
                cx.notify();
            } else if key == "right" {
                buf.move_right();
                cx.notify();
            } else if let Some(ch) = event.keystroke.key_char.as_deref() {
                if !event.keystroke.modifiers.platform && !event.keystroke.modifiers.control {
                    buf.replace_text_in_range(None, ch);
                    cx.notify();
                }
            }
        }
    }

    fn render_pill_button(
        &self,
        id: SharedString,
        label: String,
        enabled: bool,
        danger: bool,
        primary: bool,
        palette: &'static ThemePalette,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let (bg, fg, border_col) = if danger {
            let (dfg, dbg, dborder) = danger_pill_colors(palette);
            (dbg, dfg, dborder)
        } else if primary {
            let (pbg, pfg) = primary_action_style(palette, enabled);
            (pbg, pfg, pbg)
        } else {
            (
                rgb(palette.s2).into(),
                rgb(palette.fg2).into(),
                rgba(palette.line2),
            )
        };
        div()
            .id(id)
            .flex_shrink_0()
            .whitespace_nowrap()
            .px(px(space::S2_5U))
            .py(px(space::legacy::PX5))
            .rounded(px(radius::MD))
            .bg(bg)
            .border_1()
            .border_color(border_col)
            .text_size(px(type_scale::legacy::T11_5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(fg)
            .when(enabled, |d| {
                d.cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        on_click(this, window, cx);
                    }))
            })
            .when(!enabled, |d| d.opacity(opacity::MUTED))
            .child(label)
    }

    fn render_text_field(
        &self,
        id: SharedString,
        key: PersonalFieldKey,
        label: &'static str,
        placeholder: &'static str,
        value: &str,
        palette: &'static ThemePalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let is_active =
            self.active_field.as_ref() == Some(&key) && self.focus_handle.is_focused(window);
        let display = if value.is_empty() { placeholder } else { value };
        let fg = if value.is_empty() {
            rgb(palette.fg3)
        } else {
            rgb(palette.fg)
        };
        div()
            .flex_1()
            .min_w(px(dim::legacy::D180))
            .flex()
            .flex_col()
            .gap(px(space::S1U))
            .child(
                div()
                    .text_size(px(type_scale::legacy::T11_5))
                    .text_color(rgb(palette.fg2))
                    .child(label),
            )
            .child(
                div()
                    .id(id)
                    .w_full()
                    .overflow_hidden()
                    .px(px(space::S2_5U))
                    .py(px(space::S1_5U))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.sunk))
                    .border_1()
                    .border_color(if is_active {
                        palette.active_border()
                    } else {
                        rgba(palette.line2)
                    })
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(fg)
                    .cursor_text()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.active_field = Some(key.clone());
                        window.focus(&this.focus_handle);
                        cx.notify();
                    }))
                    .child(display.to_string()),
            )
    }
}

impl Render for PersonalConnectionsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = ThemePalette::for_mode(self.theme_mode);
        let mut root = div()
            .id("personal-connections-view")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .p(px(space::S4U))
            .rounded(px(radius::XL))
            .bg(rgb(palette.s1))
            .border_1()
            .border_color(rgba(palette.line));

        if self.gate_blocked {
            return root.child(
                div()
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(rgb(palette.fg3))
                    .child("서버가 연결 관리를 허용할 때 개인 계정을 설정할 수 있습니다."),
            );
        }

        let header = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(space::S2U))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U))
                    .child(
                        div()
                            .text_size(px(type_scale::BODY))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(palette.fg))
                            .child("개인 계정"),
                    )
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T12))
                            .text_color(rgb(palette.fg3))
                            .child(
                                "계정을 연결한 뒤 봇과 작업을 따로 허용하세요. 읽기만 가능합니다.",
                            ),
                    ),
            )
            .child(self.render_pill_button(
                "personal-refresh".into(),
                "새로고침".to_string(),
                !self.busy,
                false,
                false,
                palette,
                |this, _, cx| {
                    this.invalidate_transient_state();
                    this.reload(cx);
                },
                cx,
            ));
        root = root.child(header);

        if let Some(err) = self.error_message.as_deref() {
            let (dfg, dbg, dborder) = danger_pill_colors(palette);
            root = root.child(
                div()
                    .w_full()
                    .px(px(space::S3U))
                    .py(px(space::S2U))
                    .rounded(px(radius::MD))
                    .bg(dbg)
                    .border_1()
                    .border_color(dborder)
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(dfg)
                    .child(err.to_string()),
            );
        }

        if let Some(msg) = self.notice.as_deref() {
            root = root.child(
                div()
                    .w_full()
                    .px(px(space::S3U))
                    .py(px(space::S2U))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(rgba(palette.line2))
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(rgb(palette.fg))
                    .child(msg.to_string()),
            );
        }

        if let Some(page) = self.management.clone() {
            let mut service_row = div().w_full().flex().flex_wrap().gap(px(space::S2U));
            for svc in &page.services {
                let svc_clone = svc.clone();
                let label = format!("{} 연결", service_name_ko(&svc.kind));
                service_row = service_row.child(self.render_pill_button(
                    format!("personal-connect-{}", svc.kind).into(),
                    label,
                    !self.busy,
                    false,
                    false,
                    palette,
                    move |this, _, cx| this.start_service_connect(svc_clone.clone(), cx),
                    cx,
                ));
            }
            root = root.child(service_row);

            if let Some(svc) = self.selected_service.clone() {
                let mut oauth_card = div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(space::S2_5U))
                    .p(px(space::S3_5U))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.sunk))
                    .border_1()
                    .border_color(rgba(palette.line2))
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T12))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child(format!("{} 계정 선택", service_name_ko(&svc.kind))),
                    )
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T12))
                            .text_color(rgb(palette.fg2))
                            .child(if svc.kind == "gmail" {
                                "계정 확인과 메일 읽기 권한을 요청합니다."
                            } else {
                                "계정 확인과 기본 달력의 바쁜 시간 확인 권한을 요청합니다."
                            }),
                    );
                if !svc.configured {
                    let cid_text = self.client_id_buf.text().to_string();
                    oauth_card = oauth_card.child(self.render_text_field(
                        "personal-oauth-client-id".into(),
                        PersonalFieldKey::ClientId,
                        "OAuth 클라이언트 ID",
                        "클라이언트 ID 입력",
                        &cid_text,
                        palette,
                        window,
                        cx,
                    ));
                }
                let remember_label = if self.remember_secrets {
                    "[v] 이 기기에 인증 정보 저장"
                } else {
                    "[ ] 이 기기에 인증 정보 저장"
                };
                oauth_card = oauth_card.child(self.render_pill_button(
                    "personal-remember-toggle".into(),
                    remember_label.to_string(),
                    !self.busy,
                    false,
                    false,
                    palette,
                    |this, _, cx| {
                        this.remember_secrets = !this.remember_secrets;
                        cx.notify();
                    },
                    cx,
                ));
                let mut oauth_actions = div().flex().flex_wrap().gap(px(space::S2U));
                if let Some(pending) = self.pending_oauth.clone() {
                    let url_open = pending.authorize_url.clone();
                    oauth_actions = oauth_actions.child(self.render_pill_button(
                        "personal-open-google".into(),
                        "Google에서 계정 선택 및 인증".to_string(),
                        true,
                        false,
                        true,
                        palette,
                        move |_, _, cx| cx.open_url(&url_open),
                        cx,
                    ));
                } else {
                    oauth_actions = oauth_actions.child(self.render_pill_button(
                        "personal-prepare-login".into(),
                        "로그인 준비".to_string(),
                        !self.busy,
                        false,
                        true,
                        palette,
                        |this, _, cx| this.begin_oauth(cx),
                        cx,
                    ));
                }
                oauth_actions = oauth_actions.child(self.render_pill_button(
                    "personal-cancel-login".into(),
                    "취소".to_string(),
                    true,
                    false,
                    false,
                    palette,
                    |this, _, cx| {
                        this.invalidate_transient_state();
                        this.selected_service = None;
                        cx.notify();
                    },
                    cx,
                ));
                root = root.child(oauth_card.child(oauth_actions));
            }

            let mut list_col = div().w_full().flex().flex_col().gap(px(space::S2U));
            for row in &page.connections {
                match row {
                    PersonalConnectionRow::CleanupPending(pending) => {
                        let cid = pending.connection_id.clone();
                        list_col = list_col.child(
                            div()
                                .w_full()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .justify_between()
                                .gap(px(space::S2U))
                                .px(px(space::S3U))
                                .py(px(space::S2U))
                                .rounded(px(radius::MD))
                                .bg(rgb(palette.sunk))
                                .border_1()
                                .border_color(rgba(palette.line))
                                .child(status_pill(palette, "", "해제 중", StatusTone::Needs))
                                .child(
                                    self.render_pill_button(
                                        format!("personal-retry-cleanup-{}", pending.connection_id)
                                            .into(),
                                        "정리 재시도".to_string(),
                                        !self.busy,
                                        false,
                                        false,
                                        palette,
                                        move |this, _, cx| {
                                            this.unlink_connection(cid.clone(), None, cx);
                                        },
                                        cx,
                                    ),
                                ),
                        );
                    }
                    PersonalConnectionRow::Active(conn) => {
                        let cid = conn.connection_id.clone();
                        let is_selected =
                            self.selected_connection_id.as_deref() == Some(cid.as_str());
                        let (status_label, status_tone) = status_badge_ko(&conn.status);
                        let title = format!("{} #{}", service_name_ko(&conn.kind), conn.number);
                        list_col = list_col.child(
                            div()
                                .id(SharedString::from(format!("personal-conn-{cid}")))
                                .w_full()
                                .overflow_hidden()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(space::S2U))
                                .px(px(space::S3U))
                                .py(px(space::S2_5U))
                                .rounded(px(radius::MD))
                                .bg(rgb(palette.sunk))
                                .border_1()
                                .border_color(if is_selected {
                                    palette.active_border()
                                } else {
                                    rgba(palette.line)
                                })
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.select_connection(cid.clone(), cx);
                                }))
                                .child(
                                    div()
                                        .text_size(px(type_scale::legacy::T12))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.fg))
                                        .child(title),
                                )
                                .when_some(conn.alias.clone(), |d, alias| {
                                    d.child(
                                        div()
                                            .overflow_hidden()
                                            .text_size(px(type_scale::legacy::T12))
                                            .text_color(rgb(palette.fg2))
                                            .child(alias),
                                    )
                                })
                                .child(status_pill(palette, "", status_label, status_tone)),
                        );
                    }
                }
            }
            root = root.child(list_col);

            if let Some(conn) = self.selected_connection().cloned() {
                let svc = page.services.iter().find(|s| s.kind == conn.kind).cloned();
                let ready = connection_ready(&conn);
                let remember_text = match conn.remembered {
                    Some(true) => "기기에 저장됨",
                    Some(false) => "현재 세션에서만 사용",
                    None => "저장 여부 미확인",
                };
                let mut detail = div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(space::S3U))
                    .p(px(space::S3_5U))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.sunk))
                    .border_1()
                    .border_color(rgba(palette.line2))
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T12))
                            .text_color(rgb(palette.fg2))
                            .child(format!(
                                "{} · {}",
                                provider_status_ko(&conn.provider_status),
                                remember_text
                            )),
                    );

                let alias_text = self.alias_buf.text().to_string();
                detail = detail.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .items_end()
                        .gap(px(space::S2U))
                        .child(self.render_text_field(
                            "personal-alias-input".into(),
                            PersonalFieldKey::Alias,
                            "이 기기의 별칭",
                            "별칭 입력 (최대 40자)",
                            &alias_text,
                            palette,
                            window,
                            cx,
                        ))
                        .child(self.render_pill_button(
                            "personal-alias-save".into(),
                            "별칭 저장".to_string(),
                            !self.busy,
                            false,
                            false,
                            palette,
                            |this, _, cx| this.save_alias(cx),
                            cx,
                        )),
                );

                if conn.can_refresh == Some(true)
                    && (conn.status == "reauth_required" || conn.status == "refresh_required")
                {
                    detail = detail.child(self.render_pill_button(
                        "personal-refresh-oauth".into(),
                        "인증 갱신".to_string(),
                        !self.busy,
                        false,
                        true,
                        palette,
                        |this, _, cx| this.refresh_connection(cx),
                        cx,
                    ));
                }

                detail = detail.child(
                    div()
                        .text_size(px(type_scale::legacy::T12))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .child("허용한 작업"),
                );

                if conn.grants.is_empty() {
                    detail = detail.child(
                        div()
                            .text_size(px(type_scale::legacy::T12))
                            .text_color(rgb(palette.fg3))
                            .child("이 계정에 허용한 작업이 없습니다."),
                    );
                } else {
                    for g in &conn.grants {
                        let g_key = PersonalGrantKey {
                            bot_id: g.bot_id.clone(),
                            context_kind: g.context_kind.clone(),
                            context_id: g.context_id.clone(),
                            operation: g.operation.clone(),
                        };
                        let ctx_label = if g.context_kind == "direct" {
                            "비공개 대화"
                        } else {
                            "워크플로"
                        };
                        let bot_display = self
                            .bots
                            .iter()
                            .find(|b| b.bot_id == g.bot_id)
                            .map(|b| b.display_name.as_str())
                            .unwrap_or(&g.bot_id);
                        let valid_suffix = if g.valid { "" } else { " · 사용 불가" };
                        detail = detail.child(
                            div()
                                .w_full()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .justify_between()
                                .gap(px(space::S2U))
                                .child(
                                    div()
                                        .overflow_hidden()
                                        .text_size(px(type_scale::legacy::T12))
                                        .text_color(rgb(palette.fg2))
                                        .child(format!(
                                            "{bot_display} · {ctx_label} {} · {}{valid_suffix}",
                                            g.context_id,
                                            operation_name_ko(&g.operation)
                                        )),
                                )
                                .child(
                                    self.render_pill_button(
                                        format!(
                                            "personal-revoke-grant-{}-{}-{}",
                                            g.bot_id, g.context_id, g.operation
                                        )
                                        .into(),
                                        "허용 해제".to_string(),
                                        !self.busy,
                                        false,
                                        false,
                                        palette,
                                        move |this, _, cx| {
                                            this.toggle_grant(g_key.clone(), false, cx);
                                        },
                                        cx,
                                    ),
                                ),
                        );
                    }
                }

                if ready {
                    if let Some(svc) = svc {
                        detail = detail.child(self.render_pill_button(
                            "personal-load-bots".into(),
                            "봇 목록 불러오기".to_string(),
                            !self.busy,
                            false,
                            false,
                            palette,
                            |this, _, cx| this.load_bots(cx),
                            cx,
                        ));
                        if !self.bots.is_empty() {
                            let mut bot_row =
                                div().w_full().flex().flex_wrap().gap(px(space::S1_5U));
                            for b in self.bots.clone() {
                                let bid = b.bot_id.clone();
                                let selected_bot =
                                    self.scope.as_ref().is_some_and(|s| s.bot_id == bid);
                                bot_row = bot_row.child(self.render_pill_button(
                                    format!("personal-bot-{bid}").into(),
                                    format!("{} · {}", b.display_name, b.bot_id),
                                    !self.busy,
                                    false,
                                    selected_bot,
                                    palette,
                                    move |this, _, cx| this.select_bot(bid.clone(), cx),
                                    cx,
                                ));
                            }
                            detail = detail.child(bot_row);
                        }

                        if let Some(scope) = self.scope.clone() {
                            detail = detail.child(
                                div()
                                    .text_size(px(type_scale::legacy::T12))
                                    .text_color(rgb(palette.fg2))
                                    .child(format!("비공개 대화 {}", scope.conversation_id)),
                            );
                            let mut op_row = div().flex().flex_wrap().gap(px(space::S2U));
                            let mail_list_key = PersonalGrantKey {
                                bot_id: scope.bot_id.clone(),
                                context_kind: "direct".to_string(),
                                context_id: scope.conversation_id.clone(),
                                operation: "mail.list".to_string(),
                            };
                            let has_mail_list = grant_allowed(&conn, &mail_list_key);
                            for op in &svc.operations {
                                let op_key = PersonalGrantKey {
                                    bot_id: scope.bot_id.clone(),
                                    context_kind: "direct".to_string(),
                                    context_id: scope.conversation_id.clone(),
                                    operation: op.clone(),
                                };
                                if !grant_allowed(&conn, &op_key) {
                                    let enabled =
                                        !self.busy && (op != "mail.read" || has_mail_list);
                                    op_row = op_row.child(self.render_pill_button(
                                        format!("personal-grant-op-{op}").into(),
                                        format!("{} 허용", operation_name_ko(op)),
                                        enabled,
                                        false,
                                        true,
                                        palette,
                                        move |this, _, cx| {
                                            this.toggle_grant(op_key.clone(), true, cx);
                                        },
                                        cx,
                                    ));
                                }
                            }
                            detail = detail.child(op_row);

                            for wf in &scope.workflows {
                                let wf_key = PersonalGrantKey {
                                    bot_id: scope.bot_id.clone(),
                                    context_kind: "workflow".to_string(),
                                    context_id: wf.workflow_id.clone(),
                                    operation: "mail.list".to_string(),
                                };
                                let wf_clone = wf.clone();
                                let wf_allowed = grant_allowed(&conn, &wf_key);
                                detail = detail.child(
                                    div()
                                        .w_full()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(space::S2U))
                                        .child(
                                            div()
                                                .text_size(px(type_scale::legacy::T12))
                                                .text_color(rgb(palette.fg2))
                                                .child(format!("워크플로 · {}", wf.name)),
                                        )
                                        .child(if wf_allowed {
                                            self.render_pill_button(
                                                format!("personal-wf-run-{}", wf.workflow_id)
                                                    .into(),
                                                "새로 조회".to_string(),
                                                !self.busy,
                                                false,
                                                true,
                                                palette,
                                                move |this, _, cx| {
                                                    this.run_workflow(wf_clone.clone(), cx);
                                                },
                                                cx,
                                            )
                                        } else {
                                            self.render_pill_button(
                                                format!("personal-wf-grant-{}", wf.workflow_id)
                                                    .into(),
                                                "워크플로 허용".to_string(),
                                                !self.busy,
                                                false,
                                                false,
                                                palette,
                                                move |this, _, cx| {
                                                    this.toggle_grant(wf_key.clone(), true, cx);
                                                },
                                                cx,
                                            )
                                        }),
                                );
                            }

                            let primary_op = if conn.kind == "gmail" {
                                "mail.list"
                            } else {
                                "calendar.availability"
                            };
                            let primary_key = PersonalGrantKey {
                                bot_id: scope.bot_id.clone(),
                                context_kind: "direct".to_string(),
                                context_id: scope.conversation_id.clone(),
                                operation: primary_op.to_string(),
                            };
                            if grant_allowed(&conn, &primary_key) {
                                let date_val = self.query_date_buf.text().to_string();
                                let mut q_row = div()
                                    .w_full()
                                    .flex()
                                    .flex_wrap()
                                    .items_end()
                                    .gap(px(space::S2U))
                                    .child(self.render_text_field(
                                        "personal-query-date".into(),
                                        PersonalFieldKey::QueryDate,
                                        "조회 날짜 · 서울",
                                        "YYYY-MM-DD",
                                        &date_val,
                                        palette,
                                        window,
                                        cx,
                                    ));
                                if conn.kind == "google_calendar" {
                                    let min_val = self.query_minutes_buf.text().to_string();
                                    q_row = q_row.child(self.render_text_field(
                                        "personal-query-minutes".into(),
                                        PersonalFieldKey::QueryMinutes,
                                        "최소 빈 시간(분)",
                                        "60",
                                        &min_val,
                                        palette,
                                        window,
                                        cx,
                                    ));
                                } else {
                                    let search_val = self.query_search_buf.text().to_string();
                                    q_row = q_row.child(self.render_text_field(
                                        "personal-query-search".into(),
                                        PersonalFieldKey::QuerySearch,
                                        "받은편지함 검색어",
                                        "검색어 입력",
                                        &search_val,
                                        palette,
                                        window,
                                        cx,
                                    ));
                                }
                                q_row = q_row.child(self.render_pill_button(
                                    "personal-run-query".into(),
                                    if conn.kind == "google_calendar" {
                                        "기본 달력 빈 시간 조회".to_string()
                                    } else {
                                        "메일 목록 조회".to_string()
                                    },
                                    !self.busy,
                                    false,
                                    true,
                                    palette,
                                    |this, _, cx| this.execute_read(None, cx),
                                    cx,
                                ));
                                detail = detail.child(q_row);
                            }
                        }
                    }
                }

                if let Some(wf_out) = self.workflow_outcome.clone() {
                    if wf_out.connection_id == conn.connection_id
                        && wf_out.connection_version == conn.version
                        && ready
                        && grant_allowed(&conn, &wf_out.grant)
                    {
                        detail = detail.child(
                            div()
                                .w_full()
                                .flex()
                                .flex_col()
                                .gap(px(space::S2U))
                                .p(px(space::S3U))
                                .rounded(px(radius::MD))
                                .bg(rgb(palette.s1))
                                .border_1()
                                .border_color(rgba(palette.line))
                                .child(
                                    div()
                                        .text_size(px(type_scale::legacy::T12))
                                        .text_color(rgb(palette.fg))
                                        .child(wf_out.summary),
                                )
                                .child(self.render_pill_button(
                                    "personal-wf-close".into(),
                                    "결과 닫기".to_string(),
                                    !self.busy,
                                    false,
                                    false,
                                    palette,
                                    |this, _, cx| {
                                        this.workflow_outcome = None;
                                        cx.notify();
                                    },
                                    cx,
                                )),
                        );
                    }
                }

                if let Some(verified) = self.answer.clone() {
                    if verified.connection_id == conn.connection_id
                        && verified.connection_version == conn.version
                        && ready
                        && grant_allowed(&conn, &verified.grant)
                    {
                        let mail_read_allowed = self.scope.as_ref().is_some_and(|s| {
                            grant_allowed(
                                &conn,
                                &PersonalGrantKey {
                                    bot_id: s.bot_id.clone(),
                                    context_kind: "direct".to_string(),
                                    context_id: s.conversation_id.clone(),
                                    operation: "mail.read".to_string(),
                                },
                            )
                        });
                        let mut result_box = div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .gap(px(space::S2U))
                            .p(px(space::S3U))
                            .rounded(px(radius::MD))
                            .bg(rgb(palette.s1))
                            .border_1()
                            .border_color(rgba(palette.line))
                            .child(
                                div()
                                    .text_size(px(type_scale::legacy::T12))
                                    .text_color(rgb(palette.fg))
                                    .child(verified.answer.summary.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(type_scale::legacy::T11_5))
                                    .text_color(rgb(palette.fg3))
                                    .child(format!(
                                        "{} #{} · {} · {}",
                                        service_name_ko(&conn.kind),
                                        conn.number,
                                        verified.answer.result.time_zone,
                                        verified.answer.result.observed_at
                                    )),
                            );
                        if verified.answer.result.status == "partial" {
                            result_box = result_box.child(
                                div()
                                    .text_size(px(type_scale::legacy::T12))
                                    .text_color(rgb(palette.fg2))
                                    .child(format!(
                                        "일부 누락 · {}건",
                                        verified.answer.result.missing
                                    )),
                            );
                        }
                        if verified.answer.result.next_cursor.is_some() {
                            result_box = result_box.child(
                                div()
                                    .text_size(px(type_scale::legacy::T12))
                                    .text_color(rgb(palette.fg2))
                                    .child("다음 페이지가 있습니다. 조건을 좁혀 주세요."),
                            );
                        }
                        for (idx, item) in verified.answer.result.items.iter().enumerate() {
                            match item {
                                PersonalChatItem::Text { text } => {
                                    result_box = result_box.child(
                                        div()
                                            .overflow_hidden()
                                            .text_size(px(type_scale::legacy::T12))
                                            .text_color(rgb(palette.fg))
                                            .child(text.clone()),
                                    );
                                }
                                PersonalChatItem::Slot { start, end } => {
                                    result_box = result_box.child(
                                        div()
                                            .text_size(px(type_scale::legacy::T12))
                                            .text_color(rgb(palette.fg))
                                            .child(format!("{start} ~ {end}")),
                                    );
                                }
                                PersonalChatItem::Mail(mail) => {
                                    let mail_clone = mail.clone();
                                    let can_open = mail_read_allowed
                                        && verified.answer.result.status == "ok"
                                        && verified.answer.result.next_cursor.is_none();
                                    result_box = result_box.child(
                                        div()
                                            .w_full()
                                            .flex()
                                            .flex_wrap()
                                            .items_center()
                                            .gap(px(space::S2U))
                                            .child(
                                                div()
                                                    .overflow_hidden()
                                                    .text_size(px(type_scale::legacy::T12))
                                                    .text_color(rgb(palette.fg))
                                                    .child(format!(
                                                        "{} · {} · {}",
                                                        mail.subject, mail.sender, mail.received_at
                                                    )),
                                            )
                                            .when(can_open, |d| {
                                                d.child(self.render_pill_button(
                                                    format!("personal-mail-select-{idx}").into(),
                                                    "상세 선택".to_string(),
                                                    !self.busy,
                                                    false,
                                                    false,
                                                    palette,
                                                    move |this, _, cx| {
                                                        this.selected_mail_target =
                                                            Some(mail_clone.clone());
                                                        cx.notify();
                                                    },
                                                    cx,
                                                ))
                                            }),
                                    );
                                }
                            }
                        }
                        if let Some(target) = self.selected_mail_target.clone() {
                            let verified_query = verified.query.clone();
                            result_box = result_box.child(self.render_pill_button(
                                "personal-mail-open-confirmed".into(),
                                "선택한 메일 다시 확인 후 열기".to_string(),
                                !self.busy,
                                false,
                                true,
                                palette,
                                move |this, _, cx| {
                                    this.execute_read(
                                        Some((verified_query.clone(), target.clone())),
                                        cx,
                                    );
                                },
                                cx,
                            ));
                        }
                        result_box = result_box.child(self.render_pill_button(
                            "personal-result-close".into(),
                            "결과 닫기".to_string(),
                            !self.busy,
                            false,
                            false,
                            palette,
                            |this, _, cx| {
                                this.clear_results();
                                cx.notify();
                            },
                            cx,
                        ));
                        detail = detail.child(result_box);
                    }
                }

                let mut actions_card = div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(space::S2U))
                    .p(px(space::S3U))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.s1))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(type_scale::BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child("승인된 개인 작업"),
                            )
                            .child(self.render_pill_button(
                                "personal-actions-refresh".into(),
                                "목록 새로고침".to_string(),
                                !self.busy && self.personal_action_cap_allowed,
                                false,
                                false,
                                palette,
                                |this, _, cx| this.reload_personal_actions(cx),
                                cx,
                            )),
                    );
                if let Some(notice) = &self.actions_panel.notice {
                    actions_card = actions_card.child(
                        div()
                            .text_size(px(type_scale::UI))
                            .text_color(rgb(palette.fg2))
                            .child(notice.clone()),
                    );
                }
                if let Some(banner) = crate::parity_panels::render_parity_state_banner(
                    &self.actions_panel.state,
                    palette,
                ) {
                    actions_card = actions_card.child(banner);
                }
                for action in &self.actions_panel.actions {
                    if action.connection_id != conn.connection_id {
                        continue;
                    }
                    let is_busy = self.actions_panel.busy_action_id.as_deref()
                        == Some(action.action_id.as_str());
                    let can_use = self.personal_action_cap_allowed && !self.gate_blocked;
                    let mut action_btns = div().flex().flex_wrap().gap(px(space::S2U));
                    if can_use && action.can_execute() && !is_busy {
                        let aid_exec = action.action_id.clone();
                        action_btns = action_btns.child(self.render_pill_button(
                            format!("pa-exec-{}", action.action_id).into(),
                            "실행".to_string(),
                            true,
                            false,
                            true,
                            palette,
                            move |this, _, cx| this.execute_personal_action(aid_exec.clone(), cx),
                            cx,
                        ));
                    }
                    if can_use && action.requires_reconcile() && !is_busy {
                        let aid_rec = action.action_id.clone();
                        action_btns = action_btns.child(self.render_pill_button(
                            format!("pa-reconcile-{}", action.action_id).into(),
                            "실행 결과 확인".to_string(),
                            true,
                            false,
                            false,
                            palette,
                            move |this, _, cx| this.reconcile_personal_action(aid_rec.clone(), cx),
                            cx,
                        ));
                    }
                    if can_use {
                        let aid_aud = action.action_id.clone();
                        action_btns = action_btns.child(self.render_pill_button(
                            format!("pa-audit-{}", action.action_id).into(),
                            "변경 기록".to_string(),
                            true,
                            false,
                            false,
                            palette,
                            move |this, _, cx| this.load_personal_action_audit(aid_aud.clone(), cx),
                            cx,
                        ));
                    }
                    let mut action_row = div()
                        .flex()
                        .flex_col()
                        .gap(px(space::S1U))
                        .p(px(space::S2U))
                        .rounded(px(radius::MD))
                        .bg(rgb(palette.s2))
                        .child(
                            div()
                                .text_size(px(type_scale::UI))
                                .text_color(rgb(palette.fg))
                                .child(format!(
                                    "{} · {} ({})",
                                    action.action_kind, action.target_ref, action.state
                                )),
                        )
                        .child(action_btns);
                    if let Some(entries) = self.actions_panel.audit_by_action.get(&action.action_id)
                    {
                        for entry in entries {
                            action_row = action_row.child(
                                div()
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.fg3))
                                    .child(format!(
                                        "{} · {} · {}",
                                        entry.event_kind, entry.actor, entry.outcome_code
                                    )),
                            );
                        }
                    }
                    actions_card = actions_card.child(action_row);
                }
                detail = detail.child(actions_card);

                detail = detail.child(self.render_pill_button(
                    "personal-disconnect-toggle".into(),
                    "연결 해제 및 재인증".to_string(),
                    !self.busy,
                    false,
                    false,
                    palette,
                    |this, _, cx| {
                        this.clear_results();
                        this.confirm_disconnect = !this.confirm_disconnect;
                        this.revoke_preview = None;
                        cx.notify();
                    },
                    cx,
                ));

                if self.confirm_disconnect {
                    let affected_bots = conn
                        .grants
                        .iter()
                        .map(|g| g.bot_id.as_str())
                        .collect::<HashSet<_>>()
                        .len();
                    let affected_workflows = conn
                        .grants
                        .iter()
                        .filter(|g| g.context_kind == "workflow")
                        .map(|g| g.context_id.as_str())
                        .collect::<HashSet<_>>()
                        .len();
                    let cid_local = conn.connection_id.clone();
                    let cid_reauth = conn.connection_id.clone();
                    let kind_reauth = conn.kind.clone();
                    let mut disconnect_box = div()
                        .w_full()
                                                .flex()
                        .flex_col()
                        .gap(px(space::S2U))
                        .p(px(space::S3U))
                        .rounded(px(radius::MD))
                        .bg(rgb(palette.s1))
                        .border_1()
                        .border_color(rgba(palette.line2))
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T12))
                                .text_color(rgb(palette.fg2))
                                .child(format!(
                                    "영향받는 봇 {affected_bots}개 · 자동화 {affected_workflows}개 · 작업 허용 {}개가 사라집니다. 기존 대화는 남습니다. 삭제하려면 해당 대화의 삭제 메뉴를 사용하세요.",
                                    conn.grants.len()
                                )),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T12))
                                .text_color(rgb(palette.fg3))
                                .child("로컬 해제와 재인증은 제공자 권한을 취소하지 않습니다. 다시 연결하면 작업을 새로 허용해야 합니다."),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(px(space::S2U))
                                .child(self.render_pill_button(
                                    "personal-local-unlink".into(),
                                    "로컬 연결 해제".to_string(),
                                    !self.busy,
                                    true,
                                    false,
                                    palette,
                                    move |this, _, cx| {
                                        this.unlink_connection(cid_local.clone(), None, cx);
                                    },
                                    cx,
                                ))
                                .child(self.render_pill_button(
                                    "personal-unlink-reauth".into(),
                                    "해제 후 재인증".to_string(),
                                    !self.busy,
                                    true,
                                    false,
                                    palette,
                                    move |this, _, cx| {
                                        this.unlink_connection(
                                            cid_reauth.clone(),
                                            Some(kind_reauth.clone()),
                                            cx,
                                        );
                                    },
                                    cx,
                                )),
                        );

                    if let Some(preview) = self.revoke_preview.clone() {
                        disconnect_box = disconnect_box.child(
                            div()
                                .text_size(px(type_scale::legacy::T12))
                                .text_color(rgb(palette.fg2))
                                .child(format!(
                                    "같은 계정의 연결 {}개에 재인증이 필요할 수 있습니다. 다른 앱에도 영향을 줄 수 있습니다.",
                                    preview.affected.len()
                                )),
                        );
                        disconnect_box = disconnect_box.child(self.render_pill_button(
                            "personal-provider-revoke-confirm".into(),
                            "제공자 권한 취소 확인".to_string(),
                            !self.busy,
                            true,
                            false,
                            palette,
                            |this, _, cx| this.confirm_provider_revoke(cx),
                            cx,
                        ));
                    } else {
                        disconnect_box = disconnect_box.child(self.render_pill_button(
                            "personal-provider-revoke-preview".into(),
                            "제공자 취소 영향 확인".to_string(),
                            !self.busy,
                            false,
                            false,
                            palette,
                            |this, _, cx| this.load_revoke_preview(cx),
                            cx,
                        ));
                    }
                    detail = detail.child(disconnect_box);
                }

                root = root.child(detail);
            }
        }

        root
    }
}
