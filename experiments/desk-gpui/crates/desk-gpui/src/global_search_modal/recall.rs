use super::*;
use crate::backend::BackendController;
use crate::thread_pane::{
    ThreadPane,
    chat_send::{Chat, Origin},
};
use crate::ui_components::{render_block_scroll_viewport, render_note_panel};
use desk_protocol::recall::{
    MemoryStatus, OwnerResults, OwnerSource, QuoteRef, RecallMemories, RecallSelection,
};
use desk_protocol::{Capabilities, CapabilityId, DeskClient, DeskError, is_capability_available};
use ring::rand::{SecureRandom, SystemRandom};

#[derive(Default)]
pub(super) struct Recall {
    host: Option<Host>,
    page: Option<Page>,
    request: Option<Arc<()>>,
    completed: Option<&'static str>,
}

#[derive(Clone)]
struct Host {
    backend: Arc<BackendController>,
    pane: Entity<ThreadPane>,
    generation: u64,
    cycle: Option<u64>,
    origin: Option<Origin>,
    project: Option<String>,
    caps: Option<Capabilities>,
}

fn selection(
    quotes: Vec<QuoteRef>,
    excluded: Vec<String>,
) -> Result<Option<RecallSelection>, &'static str> {
    if quotes.is_empty() && excluded.is_empty() {
        return Ok(None);
    }
    let mut nonce = [0u8; 16];
    SystemRandom::new()
        .fill(&mut nonce)
        .map_err(|_| "요청 번호를 만들 수 없어요.")?;
    RecallSelection::new(
        format!("mac-{:032x}", u128::from_le_bytes(nonce)),
        quotes,
        excluded,
    )
    .map(Some)
    .map_err(|_| "선택할 수 있는 기억 수를 확인하세요.")
}

fn without_revoked(
    current: &RecallSelection,
    id: &str,
    rebuild: impl FnOnce(Vec<QuoteRef>, Vec<String>) -> Result<Option<RecallSelection>, &'static str>,
) -> Result<Option<RecallSelection>, &'static str> {
    let excluded = current
        .exclusions()
        .iter()
        .filter(|s| *s != id)
        .cloned()
        .collect();
    rebuild(current.quotes().to_vec(), excluded)
}

impl Host {
    fn remove_revoked(&self, id: &str, cx: &mut App) -> Result<(), &'static str> {
        if self.client(cx).is_none() {
            return Ok(());
        }
        self.pane.update(cx, |pane, cx| {
            if let Some(current) = pane.recall_selection()
                && current.exclusions().iter().any(|s| s == id)
            {
                let next = without_revoked(current, id, selection)?;
                pane.remove_revoked_recall(next, cx);
            }
            Ok(())
        })
    }

    fn client(&self, cx: &App) -> Option<DeskClient> {
        let pane = self.pane.read(cx);
        if pane.send_connection() != Some(self.generation) || pane.draft_origin() != self.origin {
            return None;
        }
        self.backend
            .client_for_view(self.generation)
            .filter(|c| self.cycle == Some(c.gate().connection_cycle()) && !c.gate().is_revoked())
    }
}

enum Page {
    Loading,
    Notice(&'static str),
    Hits(OwnerResults),
    Source(OwnerSource),
    Memories(RecallMemories),
}

type RecallResult = Result<Result<Page, DeskError>, tokio::task::JoinError>;

fn recall_page(result: RecallResult) -> Page {
    match result {
        Ok(Ok(page)) => page,
        Ok(Err(error)) => Page::Notice(detail(&error)),
        Err(_) => Page::Notice(offline_search_error_message()),
    }
}

fn recall_allowed(caps: Option<&Capabilities>, required: CapabilityId, revoked: bool) -> bool {
    !revoked && is_capability_available(caps, required)
}

enum MemoryOperation {
    Approve(QuoteRef),
    List(Option<String>, Vec<String>),
    Revoke(String),
}

impl MemoryOperation {
    async fn execute_memory(self, client: DeskClient) -> Result<Page, DeskError> {
        match self {
            Self::Approve(reference) => {
                let result = client.approve_recall_memory(&reference).await?;
                if result.memory.status != MemoryStatus::Active {
                    return Ok(Page::Notice(
                        "기억을 사용할 수 없어요. 목록에서 상태를 확인하세요.",
                    ));
                }
                Ok(Page::Notice(if result.duplicate {
                    "이미 승인한 기억이에요."
                } else {
                    "새 대화에서 사용할 기억으로 승인했어요."
                }))
            }
            Self::List(project, excluded) => client
                .recall_memories(project.as_deref(), &excluded)
                .await
                .map(Page::Memories),
            Self::Revoke(id) => {
                let result = client.revoke_recall_memory(&id).await?;
                Ok(Page::Notice(if result.already_revoked {
                    "이미 철회한 기억이에요."
                } else {
                    "기억을 철회했어요."
                }))
            }
        }
    }
}

pub(crate) fn rejection(error: &DeskError) -> Option<&'static str> {
    let DeskError::HttpStatus { message, .. } = error else {
        return None;
    };
    let data: serde_json::Value = serde_json::from_str(message).ok()?;
    Some(
        match data
            .get("error")
            .and_then(|e| e.get("code"))
            .or_else(|| data.get("code"))?
            .as_str()?
        {
            "source_revision_mismatch" => "원문이 바뀌었어요. 새 원문을 확인하세요.",
            "source_item_not_found" => "원문을 찾을 수 없어요.",
            "approval_revoked" | "recall_memory_not_found" => "승인한 기억이 없거나 철회됐어요.",
            "cross_scope_recall_forbidden" => {
                "다른 프로젝트나 공유 범위의 발화는 사용할 수 없어요."
            }
            "recall_permission_denied" => "이 발화를 사용할 권한이 없어요.",
            "recall_budget_exceeded" => {
                "참고 자료의 크기 한도를 넘었어요. 더 짧은 원문을 선택하세요."
            }
            "idempotency_key_conflict" => "이전에 전송한 내용과 달라요. 대화 기록을 확인하세요.",
            _ => return None,
        },
    )
}

fn reason_caption(code: &str) -> &'static str {
    match code {
        "quoted_this_request" => "이번 요청에서 이미 인용했어요.",
        "excluded_this_request" => "이번 요청에서 제외했어요.",
        "duplicate_content" => "다른 기억과 내용이 같아요.",
        "not_first_delivery" => "새 대화의 첫 요청에서만 사용해요.",
        "approval_superseded" => "새 승인으로 교체했어요.",
        "approval_revoked" => "승인을 철회했어요.",
        "recall_budget_exceeded" => "사용할 수 있는 기억 한도를 넘었어요.",
        "source_revision_mismatch" => "원문이 바뀌었어요.",
        "source_item_not_found" | "recall_memory_not_found" => "기억이나 원문을 찾을 수 없어요.",
        "recall_permission_denied" | "cross_scope_recall_forbidden" => {
            "이 대화에서 사용할 권한이 없어요."
        }
        _ => "이 기억을 사용할 수 없어요.",
    }
}

fn detail(error: &DeskError) -> &'static str {
    rejection(error).unwrap_or(match error {
        DeskError::HttpStatus { status: 401, .. } | DeskError::SessionRevoked => {
            "로그인이 만료됐어요. 다시 연결하세요."
        }
        DeskError::HttpStatus { status: 403, .. } => "읽기 전용이거나 이 작업을 할 권한이 없어요.",
        DeskError::HttpStatus { status: 503, .. } => "서버에서 이 기능을 사용할 수 없어요.",
        DeskError::Transport(_) => "서버 연결을 확인한 뒤 다시 시도하세요.",
        DeskError::Protocol(reason) if reason == "source_revision_mismatch" => {
            "원문을 검증할 수 없어요."
        }
        _ => "결과를 확인할 수 없어요. 다시 조회하세요.",
    })
}

impl Recall {
    pub(super) fn open(&self) -> bool {
        self.page.is_some()
    }
    pub(super) fn cancel(&mut self) {
        self.page = None;
        self.request = None;
    }
}

fn capabilities(caps: Option<&Capabilities>) -> (bool, bool) {
    (
        is_capability_available(caps, CapabilityId::SessionsConversationQuote),
        is_capability_available(caps, CapabilityId::SessionsApprovedRecall),
    )
}

impl GlobalSearchModal {
    #[cfg(feature = "test-support")]
    pub(crate) fn settled_recall_notice(&self) -> Option<&'static str> {
        match (&self.recall.request, &self.recall.page) {
            (None, Some(Page::Notice(message))) => Some(*message),
            _ => None,
        }
    }

    pub(crate) fn open_recall_context(
        &mut self,
        backend: Arc<BackendController>,
        pane: Entity<ThreadPane>,
        project: Option<String>,
        caps: Option<&Capabilities>,
        cx: &mut Context<Self>,
    ) {
        let generation = backend.connection_generation();
        let cycle = backend
            .client_for_view(generation)
            .map(|c| c.gate().connection_cycle());
        let origin = pane.read(cx).draft_origin();
        let (quote, memory) = capabilities(caps);
        pane.update(cx, |pane, cx| {
            pane.sync_recall_access(cycle, quote, memory, cx)
        });
        self.recall = Recall {
            host: Some(Host {
                backend,
                pane,
                generation,
                cycle,
                origin,
                project,
                caps: caps.cloned(),
            }),
            ..Default::default()
        };
    }

    pub(crate) fn check_recall_access(
        &mut self,
        backend: &BackendController,
        pane: &Entity<ThreadPane>,
        caps: Option<&Capabilities>,
        cx: &mut Context<Self>,
    ) {
        let (quote, memory) = capabilities(caps);
        let cycle = pane
            .read(cx)
            .send_connection()
            .and_then(|g| backend.client_for_view(g))
            .filter(|c| !c.gate().is_revoked())
            .map(|c| c.gate().connection_cycle());
        pane.update(cx, |pane, cx| {
            pane.sync_recall_access(cycle, quote, memory, cx)
        });
        if let Some(host) = &self.recall.host
            && ((quote, memory) != capabilities(host.caps.as_ref()) || host.client(cx).is_none())
        {
            self.recall = Recall::default();
            cx.notify();
        }
    }

    fn notice(&mut self, reason: &'static str, cx: &mut Context<Self>) {
        self.recall.request = None;
        self.recall.page = Some(Page::Notice(reason));
        cx.notify();
    }

    fn begin_recall(
        &mut self,
        required: CapabilityId,
        cx: &mut Context<Self>,
    ) -> Option<(Host, DeskClient, Arc<()>)> {
        if self.memory_change_pending || self.recall.request.is_some() {
            return None;
        }
        let host = self.recall.host.as_ref()?;
        if !recall_allowed(
            host.caps.as_ref(),
            required,
            self.gen_state.is_auth_revoked(),
        ) {
            return None;
        }
        let Some(client) = host.client(cx) else {
            self.notice(offline_search_error_message(), cx);
            return None;
        };
        self.debounce_task = None;
        self.gen_state.cancel_active_query();
        self.recall.completed = None;
        let key = Arc::new(());
        self.recall.request = Some(key.clone());
        self.selected_index = 0;
        self.recall.page = Some(Page::Loading);
        self.scroll_handle.set_offset(Point::default());
        cx.notify();
        Some((host.clone(), client, key))
    }

    fn finish_recall(&mut self, key: &Arc<()>, cx: &mut Context<Self>) -> bool {
        if !self
            .recall
            .request
            .as_ref()
            .is_some_and(|k| Arc::ptr_eq(k, key))
        {
            return false;
        }
        self.recall.request = None;
        if self
            .recall
            .host
            .as_ref()
            .and_then(|h| h.client(cx))
            .is_none()
        {
            self.notice(offline_search_error_message(), cx);
            return false;
        }
        true
    }

    fn perform_memory(&mut self, operation: MemoryOperation, cx: &mut Context<Self>) {
        let Some((host, client, key)) = self.begin_recall(CapabilityId::SessionsApprovedRecall, cx)
        else {
            return;
        };
        let changing = !matches!(operation, MemoryOperation::List(..));
        let revoked = match &operation {
            MemoryOperation::Revoke(id) => Some(id.clone()),
            _ => None,
        };
        self.memory_change_pending = changing;
        let task = host.backend.runtime.spawn(operation.execute_memory(client));
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                let mut rebuild_error = None;
                if changing {
                    this.memory_change_pending = false;
                    if result.as_ref().is_ok_and(|outcome| outcome.is_ok())
                        && let Some(id) = &revoked
                    {
                        rebuild_error = host.remove_revoked(id, cx).err();
                    }
                    cx.notify();
                }
                if !this.finish_recall(&key, cx) {
                    return;
                }
                if let Some(message) = rebuild_error {
                    this.notice(message, cx);
                    return;
                }
                if changing && let Ok(Ok(Page::Notice(message))) = result {
                    this.list_memories(cx);
                    this.recall.completed = Some(message);
                    return;
                }
                this.recall.page = Some(recall_page(result));
                cx.notify();
            });
        })
        .detach();
    }

    fn perform_quote<F>(&mut self, execute: impl FnOnce(DeskClient) -> F, cx: &mut Context<Self>)
    where
        F: std::future::Future<Output = Result<Page, DeskError>> + Send + 'static,
    {
        let Some((host, client, key)) =
            self.begin_recall(CapabilityId::SessionsConversationQuote, cx)
        else {
            return;
        };
        let task = host.backend.runtime.spawn(execute(client));
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.finish_recall(&key, cx) {
                    this.recall.page = Some(recall_page(result));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn list_memories(&mut self, cx: &mut Context<Self>) {
        let Some(host) = &self.recall.host else {
            return;
        };
        let excluded = host
            .pane
            .read(cx)
            .recall_selection()
            .map(|s| s.exclusions().to_vec())
            .unwrap_or_default();
        self.perform_memory(MemoryOperation::List(host.project.clone(), excluded), cx)
    }

    fn select_recall(
        &mut self,
        quote: Option<QuoteRef>,
        toggle: Option<String>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(host) = self.recall.host.as_ref() else {
            return false;
        };
        let (quote_enabled, memory_enabled) = capabilities(host.caps.as_ref());
        if self.gen_state.is_auth_revoked()
            || (quote.is_some() && !quote_enabled)
            || (toggle.is_some() && !memory_enabled)
        {
            return false;
        }
        let Some(origin) = &host.origin else {
            self.notice("대화를 먼저 선택하세요.", cx);
            return false;
        };
        if host.client(cx).is_none() {
            self.notice(offline_search_error_message(), cx);
            return false;
        }
        let current = host.pane.read(cx).recall_selection();
        let mut excluded = current.map(|s| s.exclusions().to_vec()).unwrap_or_default();
        let quotes = quote
            .map(|r| vec![r])
            .or_else(|| current.map(|s| s.quotes().to_vec()))
            .unwrap_or_default();
        let toggled = toggle.is_some();
        if let Some(id) = toggle {
            if excluded.contains(&id) {
                excluded.retain(|s| s != &id);
            } else {
                excluded.push(id);
            }
        }
        let next = match selection(quotes, excluded) {
            Ok(next) => next,
            Err(message) => {
                self.notice(message, cx);
                return false;
            }
        };
        if !host.pane.update(cx, |pane, cx| {
            pane.choose_recall(host.generation, origin, next, cx)
        }) {
            self.notice("현재 대화에서는 선택할 수 없어요.", cx);
            return false;
        }
        if !toggled {
            self.recall.cancel();
            (self.callbacks.on_close)();
        }
        true
    }

    pub(super) fn recall_actions(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let h = self.recall.host.as_ref()?;
        let mut row = render_wrap_row_tight_clamped()
            .flex_shrink_0()
            .px(px(space::S4U))
            .py(px(space::S2U));
        if h.client(cx).is_none() || self.gen_state.is_auth_revoked() {
            return Some(row.child(offline_search_error_message()));
        }
        if self.memory_change_pending {
            return Some(row.child("승인 기억을 변경하고 있어요…"));
        }
        if is_capability_available(h.caps.as_ref(), CapabilityId::SessionsConversationQuote) {
            row = row.child(
                render_filter_pill(
                    "recall-owned",
                    if self.recall.open() {
                        "내 발화 찾기"
                    } else {
                        "내 발화 찾기 ⌥↩"
                    },
                    false,
                    palette,
                )
                .on_click(cx.listener(|this, _, _, cx| this.owner_page(None, cx))),
            );
        } else {
            row = row.child("내 발화 인용 미지원");
        }
        if is_capability_available(h.caps.as_ref(), CapabilityId::SessionsApprovedRecall) {
            row = row.child(
                render_filter_pill("recall-list", "승인 기억 관리", false, palette)
                    .on_click(cx.listener(|this, _, _, cx| this.list_memories(cx))),
            );
        } else {
            row = row.child("승인 기억 미지원");
        }
        Some(
            row.text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg3)),
        )
    }

    pub(super) fn handle_recall_key(
        &mut self,
        event: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;
        let choose = key == "enter" && mods.alt && !mods.platform && !mods.control && !mods.shift;
        let Some(host) = self.recall.host.as_ref() else {
            return false;
        };
        if self.memory_change_pending
            || self.gen_state.is_auth_revoked()
            || !is_capability_available(host.caps.as_ref(), CapabilityId::SessionsConversationQuote)
            || host.client(cx).is_none()
            || mods.platform
            || mods.control
            || mods.shift
            || event.is_held
        {
            return false;
        }
        match self.recall.page.as_ref() {
            None if choose => self.owner_page(None, cx),
            None => return false,
            Some(Page::Hits(results)) if !results.hits.is_empty() => {
                if !mods.alt && matches!(key, "up" | "down") {
                    let delta = if key == "up" { -1 } else { 1 };
                    self.selected_index = self
                        .selected_index
                        .saturating_add_signed(delta)
                        .min(results.hits.len() - 1);
                    self.reveal_selected_hit();
                    cx.notify();
                } else if key == "enter"
                    && !mods.alt
                    && let Some(hit) = results.hits.get(self.selected_index)
                {
                    self.open_owner_source(
                        hit.message.session_id.clone(),
                        hit.message.item_id.clone(),
                        cx,
                    );
                } else {
                    return false;
                }
            }
            Some(Page::Source(_))
                if choose
                    && !event.is_held
                    && matches!(
                        host.origin.as_ref().map(|o| &o.chat),
                        Some(Chat::Existing(_))
                    ) =>
            {
                self.quote_source(cx);
            }
            _ => return false,
        }
        true
    }

    fn owner_page(&mut self, cursor: Option<String>, cx: &mut Context<Self>) {
        let mut query = ServerTranscriptSearchQuery::new(self.query_buffer.text().trim());
        if query.validate().is_err() {
            self.notice("검색어를 1~200자로 입력하세요.", cx);
            return;
        }
        query.project_id = self.project_filter.clone();
        query.include_archived = Some(self.include_archived);
        query.cursor = cursor;
        self.perform_quote(
            move |client| async move {
                client
                    .search_owner_transcripts(&query)
                    .await
                    .map(Page::Hits)
            },
            cx,
        )
    }

    fn open_owner_source(&mut self, session: String, item: String, cx: &mut Context<Self>) {
        self.perform_quote(
            move |client| async move { client.owner_source(&session, &item).await.map(Page::Source) },
            cx,
        )
    }

    fn recall_origin_label(&self, sid: &str) -> String {
        let title = self
            .sessions
            .get(sid)
            .map(|s| s.title.trim())
            .filter(|t| !t.is_empty())
            .unwrap_or(sid);
        truncate_utf8_preview(title, 48, "…")
    }

    pub(super) fn render_recall(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let header = render_wrap_row_tight_clamped()
            .child("내 발화와 승인 기억")
            .child(
                render_filter_pill("recall-back", "검색으로", false, palette).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.recall.cancel();
                        this.schedule_debounced_search(cx);
                        cx.notify();
                    }),
                ),
            )
            .child(
                render_filter_pill("recall-close", "닫기", false, palette).on_click(cx.listener(
                    |this, _, _, _| {
                        this.recall.cancel();
                        (this.callbacks.on_close)();
                    },
                )),
            );
        let mut body = div()
            .w_full()
            .px(px(space::S4U))
            .py(px(space::S2U))
            .text_size(px(type_scale::XS2))
            .text_color(rgb(palette.fg));
        let Some(host) = self.recall.host.as_ref() else {
            return body;
        };
        let active = host.client(cx).is_some() && !self.gen_state.is_auth_revoked();
        let panel = || {
            render_note_panel(palette)
                .flex()
                .flex_col()
                .gap(px(space::S2U))
                .mb(px(space::S2U))
        };
        if !active {
            body = body.child(offline_search_error_message());
        } else {
            match self.recall.page.as_ref() {
                Some(Page::Notice(message)) => body = body.child(*message),
                Some(Page::Loading) => body = body.child("확인하고 있어요…"),
                Some(Page::Hits(results)) => {
                    if results.hits.is_empty() {
                        body = body.child("직접 작성한 발화를 찾지 못했어요.");
                    }
                    let slots = Rc::clone(&self.hit_row_bounds);
                    body = body.on_children_prepainted(move |children, _, _| {
                        *slots.borrow_mut() = children.into_iter().collect();
                    });
                    for (i, hit) in results.hits.iter().enumerate() {
                        let sid = hit.message.session_id.clone();
                        let iid = hit.message.item_id.clone();
                        body = body.child(
                            panel()
                                .child(format!(
                                    "나 · {} · {}",
                                    format_hit_timestamp(&hit.message.created_at),
                                    self.recall_origin_label(&sid)
                                ))
                                .child(hit.snippet.clone())
                                .child(
                                    render_filter_pill(
                                        ("recall-source", i),
                                        if i == self.selected_index {
                                            "원문 확인 ↩"
                                        } else {
                                            "원문 확인"
                                        },
                                        i == self.selected_index,
                                        palette,
                                    )
                                    .on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            this.open_owner_source(sid.clone(), iid.clone(), cx)
                                        },
                                    )),
                                ),
                        );
                    }
                    if let Some(cursor) = results.next_cursor.clone() {
                        body = body.child(
                            render_filter_pill("recall-next", "다음 결과", false, palette)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.owner_page(Some(cursor.clone()), cx)
                                })),
                        );
                    }
                }
                Some(Page::Source(source)) => {
                    body = body.child(
                        panel()
                            .child(format!(
                                "나 · {} · {} · {}",
                                format_hit_timestamp(&source.message.created_at),
                                self.recall_origin_label(&source.message.session_id),
                                truncate_utf8_preview(&source.message.item_id, 12, "…")
                            ))
                            .child(source.text.clone()),
                    );
                    let mut actions = render_wrap_row_tight_clamped();
                    if matches!(
                        host.origin.as_ref().map(|o| &o.chat),
                        Some(Chat::Existing(_))
                    ) {
                        actions = actions.child(
                            render_filter_pill("recall-quote", "이번만 인용 ⌥↩", false, palette)
                                .on_click(cx.listener(|this, _, _, cx| this.quote_source(cx))),
                        );
                    } else {
                        actions = actions.child("기존 대화에서만 인용할 수 있어요.");
                    }
                    if is_capability_available(
                        host.caps.as_ref(),
                        CapabilityId::SessionsApprovedRecall,
                    ) {
                        actions = actions.child(
                            render_filter_pill(
                                "recall-approve",
                                "다음 대화에서도 사용",
                                false,
                                palette,
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.approve_source(cx))),
                        );
                    }
                    body = body.child(actions);
                }
                Some(Page::Memories(result)) => {
                    if !is_capability_available(
                        host.caps.as_ref(),
                        CapabilityId::SessionsApprovedRecall,
                    ) {
                        return body;
                    }
                    let excluded = host
                        .pane
                        .read(cx)
                        .recall_selection()
                        .map_or(&[][..], |s| s.exclusions());
                    if let Some(message) = self.recall.completed {
                        body = body.child(message);
                    }
                    if result.items.is_empty() {
                        body = body.child("승인한 기억이 없어요.");
                    }
                    if let Some(plan) = &result.next_session {
                        body = body.child(format!(
                            "다음 대화에 사용할 기억 {}건 · {}바이트",
                            plan.memory_ids.len(),
                            plan.total_bytes
                        ));
                    }
                    for (i, m) in result.items.iter().enumerate() {
                        let status = match m.status {
                            MemoryStatus::Active => "승인",
                            MemoryStatus::Revoked => "철회",
                            MemoryStatus::Superseded => "교체",
                            MemoryStatus::Invalidated => "사용 불가",
                        };
                        let skipped = result
                            .next_session
                            .as_ref()
                            .and_then(|p| p.skipped.iter().find(|s| s.memory_id == m.memory_id));
                        let reason = skipped
                            .map(|s| s.reason_code.as_str())
                            .or(m.status_reason.as_deref());
                        let mut item = panel().child(format!(
                            "{} · {} · {} · {}",
                            status,
                            format_hit_timestamp(&m.approved_at),
                            m.source_session_id,
                            m.source_item_id
                        ));
                        if let Some(reason) = reason {
                            item = item.child(reason_caption(reason));
                        }
                        if m.status == MemoryStatus::Active {
                            let mut actions = render_wrap_row_tight_clamped();
                            let id = m.memory_id.clone();
                            let omit = excluded.contains(&id);
                            if host.origin.is_some() {
                                actions = actions.child(
                                    render_filter_pill(
                                        ("recall-omit", i),
                                        if omit {
                                            "제외 취소"
                                        } else {
                                            "이번만 제외"
                                        },
                                        omit,
                                        palette,
                                    )
                                    .on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            if this.select_recall(None, Some(id.clone()), cx) {
                                                this.list_memories(cx);
                                            }
                                        },
                                    )),
                                );
                            }
                            let revoke_id = m.memory_id.clone();
                            actions = actions.child(
                                render_filter_pill(
                                    ("recall-revoke", i),
                                    "승인 철회",
                                    false,
                                    palette,
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.perform_memory(
                                            MemoryOperation::Revoke(revoke_id.clone()),
                                            cx,
                                        )
                                    },
                                )),
                            );
                            item = item.child(actions);
                        }
                        body = body.child(item);
                    }
                }
                None => {}
            }
        }
        let viewport = render_block_scroll_viewport("recall-body", &self.scroll_handle, body);
        let footer = if self.recall.request.is_none() {
            self.recall_actions(palette, cx).unwrap_or_else(div)
        } else {
            div()
        };
        build_global_search_card_shell(palette, header, div(), viewport, footer)
    }

    fn current_quote(&mut self, cx: &mut Context<Self>) -> Option<QuoteRef> {
        let Some(Page::Source(source)) = self.recall.page.as_ref() else {
            return None;
        };
        match source.quote_ref() {
            Ok(reference) => Some(reference),
            Err(err) => {
                self.notice(detail(&err), cx);
                None
            }
        }
    }

    fn approve_source(&mut self, cx: &mut Context<Self>) {
        if let Some(reference) = self.current_quote(cx) {
            self.perform_memory(MemoryOperation::Approve(reference), cx);
        }
    }

    fn quote_source(&mut self, cx: &mut Context<Self>) {
        if let Some(reference) = self.current_quote(cx) {
            self.select_recall(Some(reference), None, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recall_dispatch_requires_own_capability_and_live_session() {
        use desk_protocol::{CAPABILITIES_SCHEMA, CapabilityState, CapabilityUnavailableReason};
        let memory = CapabilityId::SessionsApprovedRecall;
        let quote = CapabilityId::SessionsConversationQuote;
        let mut caps = Capabilities {
            schema: CAPABILITIES_SCHEMA,
            items: [(quote.id().into(), CapabilityState::Available)].into(),
            ..Default::default()
        };
        assert!(!recall_allowed(None, memory, false));
        assert!(recall_allowed(Some(&caps), quote, false));
        assert!(!recall_allowed(Some(&caps), memory, false));
        caps.items.insert(
            memory.id().into(),
            CapabilityState::Unavailable {
                reason: CapabilityUnavailableReason::Disabled,
            },
        );
        assert!(!recall_allowed(Some(&caps), memory, false));
        caps.items
            .insert(memory.id().into(), CapabilityState::Available);
        caps.items.remove(quote.id());
        assert!(recall_allowed(Some(&caps), memory, false));
        assert!(!recall_allowed(Some(&caps), quote, false));
        assert!(!recall_allowed(Some(&caps), memory, true));
        caps.schema += 1;
        assert!(!recall_allowed(Some(&caps), memory, false));
    }

    #[test]
    fn recall_revocation_removes_only_selected_id_and_rotates_request_key() {
        let selected = selection(vec![], vec!["m1".into(), "m2".into()])
            .unwrap()
            .unwrap();
        let kept = without_revoked(&selected, "m1", selection)
            .unwrap()
            .unwrap();
        assert_eq!(kept.exclusions(), ["m2"]);
        assert_ne!(
            serde_json::to_value(&selected).unwrap()["clientMessageId"],
            serde_json::to_value(&kept).unwrap()["clientMessageId"]
        );
        assert!(without_revoked(&kept, "m2", selection).unwrap().is_none());
    }

    #[test]
    fn recall_revocation_failure_preserves_remaining_exclusions() {
        let mut selected = selection(vec![], vec!["m1".into(), "m2".into()]).unwrap();
        let result = without_revoked(selected.as_ref().unwrap(), "m1", |_, excluded| {
            assert_eq!(excluded, ["m2"]);
            Err("요청 번호를 만들 수 없어요.")
        })
        .map(|next| selected = next);
        assert_eq!(result, Err("요청 번호를 만들 수 없어요."));
        assert_eq!(selected.unwrap().exclusions(), ["m1", "m2"]);
    }

    #[test]
    fn recall_timestamp_matches_local_clock_and_handles_invalid_payload() {
        let source = "2026-12-17T14:00:00Z";
        let local = chrono::DateTime::parse_from_rfc3339(source)
            .unwrap()
            .with_timezone(&chrono::Local);
        assert_eq!(
            format_hit_timestamp(source),
            local.format("%Y-%m-%d %H:%M").to_string()
        );
        assert_eq!(format_hit_timestamp("시간 미확인"), "시간 미확인");
    }

    #[test]
    fn recall_displays_only_error_category_without_original_text() {
        let error = DeskError::HttpStatus {
            status: 422,
            message:
                serde_json::json!({"error":{"code":"recall_budget_exceeded","message":"private"}})
                    .to_string(),
        };
        let detail = detail(&error);
        assert!(detail.contains("한도"));
        assert!(!detail.contains("private"));
    }
}
