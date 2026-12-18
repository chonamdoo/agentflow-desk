use super::{DiffPane, FileFilterHook, InspectorTab};
use crate::composer::ComposerBuffer;
use crate::theme::{ThemePalette, radius, space, type_scale};
use desk_protocol::lsp::{
    InstallState, Location, Operation, ReadQuery, ReadResult, ServerStatus, language_for,
};
use desk_protocol::{DeskClient, DeskError};
use gpui::{
    Context, InteractiveElement, IntoElement, ParentElement, ScrollStrategy, Styled, Window, div,
    prelude::*, px, rgb,
};

use desk_protocol::types::SessionFileContentResponse;
use ring::digest::{SHA256, digest};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tokio::sync::oneshot;

type Submission = (String, [u8; 32]);

#[derive(Clone)]
struct Edits {
    base: [u8; 32],
    lines: HashMap<usize, String>,
}

impl Edits {
    fn matching<'a>(
        saved: &'a HashMap<String, Self>,
        file: &SessionFileContentResponse,
    ) -> Option<&'a Self> {
        saved
            .get(&file.path)
            .filter(|doc| doc.base == preview_hash(&file.content))
    }

    fn line<'a>(
        saved: &'a HashMap<String, Self>,
        file: &'a SessionFileContentResponse,
        line: usize,
    ) -> Option<&'a str> {
        Self::matching(saved, file)
            .and_then(|doc| doc.lines.get(&line))
            .map(String::as_str)
            .or_else(|| file.content.lines().nth(line))
    }
}

type Columns = HashMap<String, HashMap<(u32, u32), usize>>;

fn verify_positions(
    positions: &mut Columns,
    path: &str,
    source: &str,
    edits: Option<&Edits>,
    locations: &[&Location],
) {
    let lines = source.lines().collect::<Vec<_>>();
    let columns = positions.entry(path.into()).or_default();
    for loc in locations {
        let line = loc.range.start_line as usize;
        let byte = loc.range.start_character as usize;
        if let Some(text) = edits
            .and_then(|doc| doc.lines.get(&line))
            .map(String::as_str)
            .or_else(|| lines.get(line).copied())
            && let Some(col) = column_in_line(text, byte)
        {
            columns.insert((loc.range.start_line, loc.range.start_character), col);
        }
    }
}

struct DiagnosticRevision {
    preview: [u8; 32],
    submitted: [u8; 32],
    minimum_version: i64,
    version: i64,
    generation: u64,
}

fn preview_hash(text: &str) -> [u8; 32] {
    digest(&SHA256, text.as_bytes())
        .as_ref()
        .try_into()
        .expect("SHA-256")
}

#[derive(Default)]
pub(super) struct Analysis {
    pub(super) available: bool,
    generation: u64,
    cycle: Option<u64>,
    pending: bool,
    task: Option<tokio::task::AbortHandle>,
    submission: Option<oneshot::Receiver<Submission>>,
    revisions: HashMap<(String, u32), DiagnosticRevision>,
    edits: Arc<HashMap<String, Edits>>,
    columns: Columns,
    history_cycle: Option<u64>,
    line: usize,
    pub(super) draft: Option<ComposerBuffer>,
    result: Option<Result<ReadResult, &'static str>>,
}

impl Analysis {
    pub(super) fn reset(&mut self) {
        self.invalidate();
        self.draft = None;
        self.cycle = None;
        self.line = 0;
    }

    fn record_submission(&mut self, path: &str, preview: [u8; 32]) {
        for ((document, _), last) in &mut self.revisions {
            if document == path && last.submitted != preview {
                last.minimum_version = last.minimum_version.saturating_add(1);
                last.submitted = preview;
            }
        }
    }

    fn accept_diagnostics(&mut self, path: &str, preview: [u8; 32], result: &ReadResult) -> bool {
        let (Some(version), Some(generation)) =
            (result.document_version, result.diagnostics_generation)
        else {
            return false;
        };
        if version < 1 || generation == 0 {
            return false;
        }
        let key = (path.to_owned(), result.pid);
        if let Some(last) = self.revisions.get(&key)
            && (version < last.minimum_version
                || generation < last.generation
                || (last.preview != preview
                    && (version == last.version || generation == last.generation)))
        {
            return false;
        }
        self.revisions.insert(
            key,
            DiagnosticRevision {
                preview,
                submitted: preview,
                minimum_version: version,
                version,
                generation,
            },
        );
        true
    }

    fn begin(&mut self) -> u64 {
        self.invalidate();
        self.pending = true;
        self.generation
    }

    fn accepts(&self, generation: u64) -> bool {
        self.pending && self.generation == generation
    }

    fn collect_submission(&mut self) {
        if let Some(mut submission) = self.submission.take()
            && let Ok((path, preview)) = submission.try_recv()
        {
            self.record_submission(&path, preview);
        }
    }

    fn finish(&mut self, serial: u64) -> bool {
        if !self.accepts(serial) {
            return false;
        }
        self.collect_submission();
        self.pending = false;
        self.task = None;
        true
    }

    pub(super) fn invalidate(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
        self.collect_submission();
        self.pending = false;
        self.result = None;
        self.columns.clear();
        self.generation = self.generation.wrapping_add(1);
    }
}

fn column_in_line(text: &str, byte: usize) -> Option<usize> {
    Some(text.get(..byte)?.chars().count() + 1)
}

fn visible_results<'a>(
    result: &'a ReadResult,
    files: &HashSet<&str>,
    columns: &Columns,
) -> (usize, Vec<(&'a Location, &'a str, usize)>) {
    let entries = result
        .diagnostics
        .iter()
        .map(|d| (&d.location, d.message.as_str()))
        .chain(result.locations.iter().map(|l| (l, "")));
    let mut count = 0;
    let mut visible = Vec::new();
    for (location, message) in entries {
        if location.range.encoding != "utf-8"
            || !files.contains(location.path.as_str())
            || language_for(&location.path).is_none()
        {
            continue;
        }
        let Some(&col) = columns
            .get(&location.path)
            .and_then(|doc| doc.get(&(location.range.start_line, location.range.start_character)))
        else {
            continue;
        };
        count += 1;
        if visible.len() < 100 {
            visible.push((location, message, col));
        }
    }
    (count, visible)
}

fn preview_text(
    text: &str,
    line: usize,
    replacement: &str,
    edits: Option<&Edits>,
) -> Option<String> {
    if replacement.contains(['\n', '\0'])
        || (replacement.contains('\r') && text.lines().nth(line) != Some(replacement))
    {
        return None;
    }
    let mut found = false;
    let mut preview = String::with_capacity(text.len());
    for (ix, part) in text.split_inclusive('\n').enumerate() {
        let value = if ix == line {
            found = true;
            Some(replacement)
        } else {
            edits.and_then(|doc| doc.lines.get(&ix)).map(String::as_str)
        };
        if let Some(value) = value {
            preview.push_str(value);
            if part.ends_with("\r\n") {
                preview.push_str("\r\n");
            } else if part.ends_with('\n') {
                preview.push('\n');
            }
        } else {
            preview.push_str(part);
        }
    }
    found.then_some(preview)
}

fn failure(error: DeskError) -> &'static str {
    match error {
        DeskError::HttpStatus {
            status: 401 | 403, ..
        }
        | DeskError::SessionRevoked => "이 기기에서는 코드를 분석할 권한이 없습니다.",
        DeskError::HttpStatus { status: 503, .. } => "언어 서버를 지금 사용할 수 없습니다.",
        _ => "분석할 수 없습니다. 파일을 다시 열고 시도하세요.",
    }
}

const NO_SERVER: &str = "언어 서버가 없습니다. 설치 없이 편집을 계속할 수 있습니다.";

fn unavailable_message(status: ServerStatus) -> &'static str {
    match status.install_state {
        InstallState::PendingApproval => {
            "설치 승인을 기다리고 있습니다. 편집을 계속할 수 있습니다."
        }
        InstallState::Installing => "언어 서버를 설치하고 있습니다. 잠시 후 다시 시도하세요.",
        InstallState::Cancelled => "설치를 취소했습니다. 설치 없이 편집을 계속할 수 있습니다.",
        InstallState::Installed => "언어 서버를 실행할 수 없습니다. 설치 상태를 확인하세요.",
        InstallState::NotInstalled if status.last_install_error.is_some() => {
            "설치에 실패했습니다. 설치 없이 편집을 계속할 수 있습니다."
        }
        InstallState::NotInstalled => NO_SERVER,
    }
}

fn missing_server(error: &DeskError) -> bool {
    matches!(error, DeskError::HttpStatus { status: 503, message }
        if serde_json::from_str::<serde_json::Value>(message).is_ok_and(|v|
          v.pointer("/error/code").and_then(|v| v.as_str()) == Some("lsp_not_installed")))
}

struct AnalysisRequest {
    project: String,
    session: String,
    root: String,
    path: String,
    original: String,
    preview: String,
    line: u32,
    character: u32,
    operation: Operation,
    cycle: u64,
    edits: Arc<HashMap<String, Edits>>,
}

impl AnalysisRequest {
    async fn execute(
        &self,
        client: &DeskClient,
        submitted: oneshot::Sender<Submission>,
    ) -> Result<(ReadResult, Columns), &'static str> {
        let changed = "프로젝트나 파일이 바뀌었습니다. 파일을 다시 여세요.";
        let valid =
            || !client.gate().is_revoked() && client.gate().connection_cycle() == self.cycle;
        if client.config().is_remote_attach() || !valid() {
            return Err(changed);
        }
        let snapshot = client
            .get_session_snapshot(&self.session, Some(1))
            .await
            .map_err(failure)?;
        if snapshot.session.id != self.session
            || snapshot.session.project_id.as_ref() != Some(&self.project)
            || snapshot.project_archived
        {
            return Err(changed);
        }
        let files = client
            .list_session_files(&self.session)
            .await
            .map_err(failure)?;
        if files.root != self.root
            || !files
                .entries
                .iter()
                .any(|f| f.kind == "file" && f.path == self.path)
        {
            return Err(changed);
        }
        let check_version = async || {
            let file = client
                .read_session_file(&self.session, &self.path)
                .await
                .map_err(failure)?;
            if file.binary
                || file.truncated
                || file.path != self.path
                || file.content != self.original
                || !valid()
            {
                return Err(changed);
            }
            Ok(())
        };
        check_version().await?;
        submitted
            .send((self.path.clone(), preview_hash(&self.preview)))
            .map_err(|_| changed)?;
        let result = client
            .query_lsp(ReadQuery {
                worktree_root: &self.root,
                operation: self.operation,
                path: &self.path,
                line: self.line,
                character: self.character,
                buffer_text: &self.preview,
            })
            .await;
        let reply = match result {
            Err(ref error) if missing_server(error) && valid() => {
                return Err(client
                    .lsp_status(&self.path)
                    .await
                    .map(unavailable_message)
                    .map_err(failure)?);
            }
            other => other.map_err(failure)?,
        };
        let files: HashSet<_> = files
            .entries
            .iter()
            .filter(|f| f.kind == "file")
            .map(|f| f.path.as_str())
            .collect();
        let mut by_file = HashMap::<&str, Vec<&Location>>::new();
        for loc in reply
            .locations
            .iter()
            .chain(reply.diagnostics.iter().map(|d| &d.location))
        {
            if loc.range.encoding == "utf-8"
                && files.contains(loc.path.as_str())
                && language_for(&loc.path).is_some()
            {
                by_file.entry(&loc.path).or_default().push(loc);
            }
        }
        let mut columns = Columns::new();
        for (path, locations) in by_file {
            if !valid() {
                return Err(changed);
            }
            if path == self.path {
                verify_positions(
                    &mut columns,
                    path,
                    &self.original,
                    self.edits.get(path),
                    &locations,
                );
            } else if let Ok(file) = client.read_session_file(&self.session, path).await
                && file.path == path
                && !file.binary
                && !file.truncated
            {
                verify_positions(
                    &mut columns,
                    path,
                    &file.content,
                    Edits::matching(&self.edits, &file),
                    &locations,
                );
            }
        }
        check_version().await?;
        Ok((reply, columns))
    }
}

impl DiffPane {
    fn remember_draft(&mut self) {
        let (Some(file), Some(draft)) = (&self.loaded_file, &self.analysis.draft) else {
            return;
        };
        let line = self.analysis.line;
        let Some(original) = file.content.lines().nth(line) else {
            return;
        };
        let docs = Arc::make_mut(&mut self.analysis.edits);
        let base = preview_hash(&file.content);
        if docs.get(&file.path).is_some_and(|doc| doc.base != base) {
            docs.remove(&file.path);
        }
        if draft.text() == original {
            if let Some(doc) = docs.get_mut(&file.path) {
                doc.lines.remove(&line);
                if doc.lines.is_empty() {
                    docs.remove(&file.path);
                }
            }
        } else {
            docs.entry(file.path.clone())
                .or_insert_with(|| Edits {
                    base,
                    lines: HashMap::new(),
                })
                .lines
                .insert(line, draft.text().to_owned());
        }
    }

    pub(super) fn clear_analysis(&mut self) {
        self.reset_analysis();
        self.analysis.revisions.clear();
        self.analysis.edits = Arc::default();
        self.analysis.history_cycle = None;
    }

    pub(super) fn reset_analysis(&mut self) {
        self.remember_draft();
        if self.analysis.draft.is_some() {
            self.filter_focused = false;
        }
        self.analysis.reset();
    }

    pub(crate) fn analysis_enabled(&self) -> bool {
        self.analysis.available
            && self.inspector_visible
            && self.active_tab == InspectorTab::Files
            && self.session_id.is_some()
            && self.browser_project.is_some()
            && self.workbench_client.as_ref().is_some_and(|client| {
                !client.config().is_remote_attach()
                    && !client.gate().is_revoked()
                    && self
                        .analysis
                        .cycle
                        .is_none_or(|cycle| cycle == client.gate().connection_cycle())
            })
            && self.file_list.as_ref().is_some_and(|files| {
                files.entries.iter().any(|entry| {
                    entry.kind == "file"
                        && Some(entry.path.as_str()) == self.selected_file_path.as_deref()
                })
            })
            && self.files_error.is_none()
            && self.file_error.is_none()
            && !self.file_loading
            && self.loaded_file.as_ref().is_some_and(|file| {
                !file.truncated
                    && !file.binary
                    && !file.content.is_empty()
                    && self.selected_file_path.as_deref() == Some(&file.path)
                    && language_for(&file.path).is_some()
            })
    }

    pub(crate) fn select_analysis_line(&mut self, line: usize, column: usize) {
        if !self.analysis_enabled() {
            return;
        }
        let cycle = self
            .workbench_client
            .as_ref()
            .map(|client| client.gate().connection_cycle());
        if self.analysis.history_cycle != cycle {
            self.clear_analysis();
            self.analysis.history_cycle = cycle;
        }
        if let Some(draft) = self.analysis.draft.as_mut()
            && self.analysis.line == line
        {
            if draft.text().is_char_boundary(column) && draft.cursor_utf8() != column {
                draft.set_selection_utf8(column, column);
                self.analysis.invalidate();
            }
            return;
        }
        let Some(original) = self
            .loaded_file
            .as_ref()
            .and_then(|f| Edits::line(&self.analysis.edits, f, line))
        else {
            return;
        };
        if !original.is_char_boundary(column) {
            return;
        }
        let mut draft = ComposerBuffer::with_max_bytes(original.len().max(8192));
        draft.replace_text_in_range(None, original);
        draft.set_selection_utf8(column, column);
        self.remember_draft();
        self.analysis.invalidate();
        self.analysis.cycle = self
            .workbench_client
            .as_ref()
            .map(|client| client.gate().connection_cycle());
        self.analysis.line = line;
        self.analysis.draft = Some(draft);
        self.viewer_lines_scroll
            .scroll_to_item_strict(line, ScrollStrategy::Center);
    }

    fn analysis_request(&self, operation: Operation) -> Option<AnalysisRequest> {
        if !self.analysis_enabled() {
            return None;
        }
        let draft = self.analysis.draft.as_ref()?;
        if draft.is_composing() {
            return None;
        }
        let file = self.loaded_file.as_ref()?;
        let preview = preview_text(
            &file.content,
            self.analysis.line,
            draft.text(),
            Edits::matching(&self.analysis.edits, file),
        )?;
        Some(AnalysisRequest {
            project: self.browser_project.clone()?,
            session: self.session_id.clone()?,
            root: self.file_list.as_ref()?.root.clone(),
            path: file.path.clone(),
            original: file.content.clone(),
            preview,
            line: self.analysis.line.try_into().ok()?,
            character: draft.cursor_utf8().try_into().ok()?,
            operation,
            edits: self.analysis.edits.clone(),
            cycle: self.workbench_client.as_ref()?.gate().connection_cycle(),
        })
    }

    fn start_analysis(&mut self, operation: Operation, cx: &mut Context<Self>) {
        self.remember_draft();
        let Some(request) = self.analysis_request(operation) else {
            if self.analysis_enabled() && self.analysis.draft.is_some() {
                self.analysis.invalidate();
                self.analysis.result = Some(Err("입력을 마치고 줄바꿈 없이 한 줄씩 분석하세요."));
                cx.notify();
            }
            return;
        };
        let (Some(runtime), Some(client)) =
            (self.live_runtime.clone(), self.workbench_client.clone())
        else {
            return;
        };
        let serial = self.analysis.begin();
        let cycle = request.cycle;
        let submitted = preview_hash(&request.preview);
        let (tx, rx) = oneshot::channel();
        self.analysis.submission = Some(rx);
        let position = (request.line, request.character);
        let task = runtime.spawn(async move { request.execute(&client, tx).await });
        self.analysis.task = Some(task.abort_handle());
        cx.spawn(async move |this, cx| {
            let result = task.await.unwrap_or(Err("분석이 중단됐습니다."));
            let _ = this.update(cx, |pane, cx| {
                if !pane.analysis.accepts(serial) {
                    return;
                }
                if result.as_ref().is_ok_and(|(reply, _)| !reply.supported) {
                    pane.analysis.submission = None;
                }
                pane.analysis.finish(serial);
                if let Some(current) = pane.analysis_request(operation)
                    && current.cycle == cycle
                    && (current.line, current.character) == position
                    && preview_hash(&current.preview) == submitted
                {
                    pane.analysis.result = Some(result.and_then(|(reply, columns)| {
                        if operation == Operation::Diagnostics
                            && reply.supported
                            && !pane
                                .analysis
                                .accept_diagnostics(&current.path, submitted, &reply)
                        {
                            Err("현재 미리보기의 진단을 확인할 수 없습니다. 다시 시도하세요.")
                        } else {
                            pane.analysis.columns = columns;
                            Ok(reply)
                        }
                    }));
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn follow_location(&mut self, path: String, line: usize, byte: usize, cx: &mut Context<Self>) {
        if self.selected_file_path.as_ref() == Some(&path) {
            self.select_analysis_line(line, byte);
            cx.notify();
            return;
        }
        let (Some(runtime), Some(client), Some(session)) = (
            self.live_runtime.clone(),
            self.workbench_client.clone(),
            self.session_id.clone(),
        ) else {
            return;
        };
        let serial = self.analysis.begin();
        let target = path.clone();
        let task = runtime.spawn(async move { client.read_session_file(&session, &target).await });
        self.analysis.task = Some(task.abort_handle());
        cx.spawn(async move |this, cx| {
            let file = task.await.ok().and_then(Result::ok);
            let _ = this.update(cx, |pane, cx| {
                if !pane.analysis.finish(serial) {
                    return;
                }
                if !pane.analysis_enabled() {
                    cx.notify();
                    return;
                }
                if let Some(file) = file
                    && file.path == path
                    && !file.truncated
                    && !file.binary
                    && Edits::line(&pane.analysis.edits, &file, line)
                        .is_some_and(|text| text.is_char_boundary(byte))
                    && pane.file_list.as_ref().is_some_and(|files| {
                        files
                            .entries
                            .iter()
                            .any(|entry| entry.kind == "file" && entry.path == path)
                    })
                {
                    pane.reset_analysis();
                    pane.selected_file_path = Some(path.clone());
                    pane.apply_file_content(&path, file);
                    pane.select_analysis_line(line, byte);
                } else {
                    pane.analysis.result = Some(Err("이 위치로 이동할 수 없습니다."));
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn render_analysis(
        &self,
        palette: &'static ThemePalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let button = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .cursor_pointer()
                .px(px(space::S2U))
                .py(px(space::S1U))
                .rounded(px(radius::SM))
                .bg(rgb(palette.s2))
                .hover(|s| s.bg(rgb(palette.s3)))
                .child(label)
        };
        let mut panel = div()
            .flex()
            .flex_col()
            .gap(px(space::S1U))
            .p(px(space::S2U))
            .min_w_0()
            .bg(rgb(palette.s1))
            .text_size(px(type_scale::XS2))
            .text_color(rgb(palette.fg2));
        let Some(draft) = &self.analysis.draft else {
            return panel.child(button("lsp-open", "코드 분석 · 줄을 선택하세요").on_click(
                cx.listener(|pane, _, window, cx| {
                    pane.select_analysis_line(0, 0);
                    pane.focus_filter(window, cx);
                }),
            ));
        };
        let line = self.analysis.line;
        let column = draft.text()[..draft.cursor_utf8()].chars().count() + 1;
        let focused = self.filter_focused && self.focus_handle.is_focused(window);
        let file = self.loaded_file.as_ref().expect("open code file");
        if let Some(original) = file.content.lines().nth(line)
            && draft.text() != original
        {
            panel = panel.child(
                div()
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .child(format!("변경 전 · {original}")),
            );
        }
        panel = panel
            .child(format!(
                "{}행 {}열 · 변경 미리보기 · 파일에 저장하지 않음",
                line + 1,
                column
            ))
            .child(
                div()
                    .id("lsp-draft")
                    .cursor_text()
                    .overflow_hidden()
                    .w_full()
                    .bg(rgb(palette.sunk))
                    .on_click(cx.listener(|pane, _, window, cx| pane.focus_filter(window, cx)))
                    .child(FileFilterHook {
                        pane: cx.entity(),
                        palette,
                        placeholder: "이 줄에 변경할 내용을 입력하세요",
                        text: draft.text().to_string(),
                        selected: draft.selected_range(),
                        marked: draft.marked_range(),
                        focused,
                        caret_visible: focused,
                    }),
            );
        let mut actions = div().flex().flex_wrap().gap(px(space::S1U));
        if !self.analysis.pending {
            for (id, label, operation) in [
                ("lsp-diagnostics", "진단", Operation::Diagnostics),
                ("lsp-definition", "정의", Operation::Definition),
                ("lsp-references", "참조", Operation::References),
            ] {
                actions = actions.child(button(id, label).on_click(
                    cx.listener(move |pane, _, _, cx| pane.start_analysis(operation, cx)),
                ));
            }
        } else {
            actions = actions
                .child("분석 중…")
                .child(button("lsp-cancel", "조회 취소").on_click(cx.listener(
                    |pane, _, _, cx| {
                        pane.analysis.invalidate();
                        cx.notify();
                    },
                )));
        }
        if self.analysis.edits.contains_key(&file.path)
            || file.content.lines().nth(line) != Some(draft.text())
        {
            actions = actions.child(button("lsp-discard", "이 파일 변경 버리기").on_click(
                cx.listener(|pane, _, _, cx| {
                    pane.reset_analysis();
                    if let Some(path) = pane.selected_file_path.as_ref() {
                        Arc::make_mut(&mut pane.analysis.edits).remove(path);
                    }
                    cx.notify();
                }),
            ));
        }
        panel = panel.child(
            actions.child(
                button("lsp-close", "닫기").on_click(cx.listener(|pane, _, _, cx| {
                    pane.reset_analysis();
                    cx.notify();
                })),
            ),
        );
        let result = match self.analysis.result.as_ref() {
            None => return panel,
            Some(Err(msg)) => return panel.child(*msg),
            Some(Ok(result)) if !result.supported => {
                return panel.child("이 언어 서버가 지원하지 않는 조회입니다.");
            }
            Some(Ok(result)) => result,
        };
        let files = self
            .file_list
            .iter()
            .flat_map(|list| &list.entries)
            .filter(|entry| entry.kind == "file")
            .map(|entry| entry.path.as_str())
            .collect();
        let (total, entries) = visible_results(result, &files, &self.analysis.columns);
        if total == 0 {
            return panel.child("표시할 조회 결과가 없습니다.");
        }
        let mut rows = div()
            .id("lsp-results")
            .overflow_y_scroll()
            .max_h(px(crate::theme::dim::legacy::D80));
        for (ix, (loc, message, col)) in entries.into_iter().enumerate() {
            let target_line = loc.range.start_line as usize;
            let byte = loc.range.start_character as usize;
            let path = loc.path.clone();
            let col_text = format!(" {col}열");
            let generation = self.analysis.generation;
            rows = rows.child(
                div()
                    .id(("lsp-row", ix))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(palette.s2)))
                    .on_click(cx.listener(move |pane, _, _, cx| {
                        if pane.analysis.generation != generation || !pane.analysis_enabled() {
                            return;
                        }
                        pane.follow_location(path.clone(), target_line, byte, cx);
                    }))
                    .child(format!(
                        "{} · {}행{} {}",
                        loc.path,
                        target_line + 1,
                        col_text,
                        message
                    )),
            );
        }
        panel
            .child(format!("{total}건 · 최대 100건 표시"))
            .child(rows)
    }
}

#[cfg(all(feature = "test-support", unix))]
#[path = "../../tests/lsp_real_server_journey.rs"]
pub mod journey;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_analysis_preview_preserves_other_lines_and_rejects_multiline_edits() {
        let source = "가😀\r\nsecond\r\n";
        assert_eq!(
            preview_text(source, 1, "변경", None).as_deref(),
            Some("가😀\r\n변경\r\n")
        );
        assert_eq!(preview_text(source, 2, "missing", None), None);
        assert_eq!(preview_text(source, 0, "extra\nline", None), None);
        let cr = "let a = 1;\rlet b = 2;";
        assert_eq!(preview_text(cr, 0, cr, None).as_deref(), Some(cr));
        assert_eq!(preview_text(cr, 0, "a\rb", None), None);
        assert_eq!(language_for("../secret.rs"), None);
        assert_eq!(language_for("/tmp/x.rs"), None);
        assert_eq!(language_for("src/a.tsx"), Some("type_script"));
    }

    #[test]
    fn code_analysis_uses_utf8_bytes_and_rejects_invalid_locations() {
        let source = "가😀let target = 3;\n";
        assert_eq!(column_in_line(source, 7), Some(3));
        assert_eq!(column_in_line(source, 5), None);
        assert_eq!(column_in_line(source, 99), None);
    }

    #[test]
    fn code_analysis_rejects_internally_consistent_diagnostics_for_old_preview() {
        let reply = |version: Option<i64>, generation: u64| {
            serde_json::from_value::<ReadResult>(serde_json::json!({
                "source":"afdesk_lsp_manager", "language":"rust", "worktreeRoot":"/project",
                "operation":"diagnostics", "supported":true, "pid":42,
                "documentVersion":version, "diagnosticsGeneration":generation, "locations":[],
                "diagnostics":[{"path":"src/lib.rs", "documentVersion":version,
                    "generation":generation, "message":"old", "range":{"startLine":0,"startCharacter":0,"encoding":"utf-8"}}]
            })).unwrap()
        };
        let mut state = Analysis::default();
        let original = preview_hash("한😀원본");
        let edited = preview_hash("한😀변경");
        assert!(state.accept_diagnostics("a.rs", original, &reply(Some(1), 1)));
        let (tx, rx) = oneshot::channel();
        state.submission = Some(rx);
        state.invalidate();
        assert!(tx.send(("a.rs".into(), edited)).is_err());
        let (tx, rx) = oneshot::channel();
        state.submission = Some(rx);
        tx.send(("a.rs".into(), edited)).unwrap();
        state.invalidate();
        state.reset();
        state.record_submission("a.rs", original);
        assert!(!state.accept_diagnostics("a.rs", original, &reply(Some(2), 2)));
        assert!(state.accept_diagnostics("a.rs", original, &reply(Some(3), 3)));
        assert!(!state.accept_diagnostics("src/lib.rs", original, &reply(None, 1)));
        assert!(state.accept_diagnostics("src/lib.rs", original, &reply(Some(3), 5)));
        state.reset();
        assert!(state.accept_diagnostics("other.rs", edited, &reply(Some(3), 5)));
        assert!(!state.accept_diagnostics("src/lib.rs", edited, &reply(Some(3), 5)));
        assert!(!state.accept_diagnostics("src/lib.rs", edited, &reply(Some(3), 6)));
        assert!(!state.accept_diagnostics("src/lib.rs", edited, &reply(Some(4), 5)));
        assert!(state.accept_diagnostics("src/lib.rs", edited, &reply(Some(4), 6)));
        assert!(state.accept_diagnostics("src/lib.rs", edited, &reply(Some(4), 6)));
        assert!(!state.accept_diagnostics("src/lib.rs", edited, &reply(Some(3), 5)));
    }

    #[test]
    fn code_analysis_filters_before_count_and_limit_and_keeps_empty_draft_column() {
        use serde_json::json;
        let entry = |path: &str, line: u32, byte: u32, encoding: &str| {
            json!({
                "path":path,"range":{"startLine":line,"startCharacter":byte,"encoding":encoding}
            })
        };
        let mut result = serde_json::from_value::<ReadResult>(json!({
            "source":"afdesk_lsp_manager","language":"rust","worktreeRoot":"/project",
            "operation":"definition","supported":true,"pid":42,
            "locations":vec![entry("external.rs",0,0,"utf-8");100],"diagnostics":[]
        }))
        .unwrap();
        let files = HashSet::from(["a.rs", "b.rs"]);
        let mut columns = Columns::new();
        for _ in 0..100 {
            result
                .locations
                .push(serde_json::from_value(entry("b.rs", 0, 1, "utf-8")).unwrap());
        }
        verify_positions(
            &mut columns,
            "b.rs",
            "😀\n",
            None,
            &result
                .locations
                .iter()
                .filter(|l| l.path == "b.rs")
                .collect::<Vec<_>>(),
        );
        for l in [
            entry("a.rs", 0, 0, "utf-16"),
            entry("a.rs", 0, 3, "utf-8"),
            entry("a.rs", 1, 2, "utf-8"),
            entry("a.rs", 4, 0, "utf-8"),
        ] {
            result.locations.push(serde_json::from_value(l).unwrap());
        }
        assert_eq!(visible_results(&result, &files, &columns).0, 0);
        for _ in 0..101 {
            result
                .locations
                .push(serde_json::from_value(entry("a.rs", 0, 0, "utf-8")).unwrap());
        }
        verify_positions(
            &mut columns,
            "a.rs",
            "\n😀",
            None,
            &result
                .locations
                .iter()
                .filter(|l| l.path == "a.rs")
                .collect::<Vec<_>>(),
        );
        let (count, rows) = visible_results(&result, &files, &columns);
        assert_eq!(count, 101);
        assert_eq!(rows.len(), 100);
        assert_eq!(rows[0].2, 1);
        assert_eq!(
            crate::diff_pane::single_line_input("가\r\n나\r다\n라"),
            "가 나 다 라"
        );
    }

    #[test]
    fn code_analysis_invalidates_late_results_on_return_to_same_document() {
        let mut state = Analysis::default();
        let generation = state.begin();
        state.reset();
        assert!(!state.accepts(generation));
        let fresh = state.begin();
        assert!(state.accepts(fresh));
        assert!(!state.finish(generation));
        assert!(state.pending);
        assert!(state.finish(fresh));
        assert!(!state.pending && state.task.is_none());
        assert!(!state.accepts(generation));
    }
}
