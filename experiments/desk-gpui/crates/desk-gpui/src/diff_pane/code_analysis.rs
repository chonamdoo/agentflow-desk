use super::{DiffPane, FileFilterHook, InspectorTab};
use crate::composer::ComposerBuffer;
use crate::theme::{ThemePalette, dim, radius, space, type_scale};
use desk_protocol::lsp::{
    HeldDocument, InstallState, Operation, ReadQuery, ReadResult, ServerStatus, language_for,
};
use desk_protocol::types::SessionFileContentResponse;
use desk_protocol::{DeskClient, DeskError};
use gpui::{
    Context, InteractiveElement, ParentElement, ScrollStrategy, Styled, Window, div, prelude::*,
    px, rgb,
};
use ring::digest::{SHA256, digest};
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};
use tokio::sync::OwnedMutexGuard;

const MAX_ROWS: usize = 100;
const MIN_DRAFT_BYTES: usize = 8192;
const LINE_BREAK: &str =
    "한 줄 안에 줄바꿈 문자가 있습니다. 줄바꿈을 지우거나 변경을 버린 뒤 다시 시도하세요.";
const CHANGED: &str = "프로젝트나 파일이 바뀌었습니다. 파일을 다시 여세요.";
const INTERRUPTED: &str = "분석이 중단됐습니다. 다시 시도하세요.";
const UNCONFIRMED: &str = "현재 미리보기의 진단을 확인할 수 없습니다. 다시 시도하세요.";
const MISMATCH: &str =
    "미리보기가 서버가 분석한 내용과 달라 이동할 수 없습니다. 그 파일을 열어 다시 분석하세요.";
const UNPROVEN: &str =
    "서버가 분석한 내용을 알 수 없어 이동할 수 없습니다. 그 파일을 열어 진단하세요.";
const UNVERIFIABLE: &str =
    "서버의 현재 내용을 확인할 수 없어 이동할 수 없습니다. 파일 목록에서 직접 여세요.";
const NO_SERVER: &str = "언어 서버가 없습니다. 설치 없이 편집을 계속할 수 있습니다.";

type Lines = BTreeMap<usize, String>;
type Proof = Result<Held, &'static str>;
type Proofs = HashMap<String, Revision>;
type Slot = Arc<tokio::sync::Mutex<Doc>>;
type Outcome = Result<Report, &'static str>;

fn fingerprint(text: &str) -> Vec<u8> {
    digest(&SHA256, text.as_bytes()).as_ref().to_vec()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(super) fn is_single_line(text: &str) -> bool {
    !text.contains(['\r', '\n', '\0'])
}

fn compose(content: &str, lines: &Lines) -> Result<String, &'static str> {
    let count = content.lines().count();
    if lines
        .iter()
        .any(|(ix, text)| *ix >= count || !is_single_line(text))
    {
        return Err(LINE_BREAK);
    }
    let mut preview = String::with_capacity(content.len());
    for (ix, part) in content.split_inclusive('\n').enumerate() {
        let body = part
            .strip_suffix("\r\n")
            .or_else(|| part.strip_suffix('\n'))
            .unwrap_or(part);
        let text = lines.get(&ix).map_or(body, String::as_str);
        if !is_single_line(text) {
            return Err(LINE_BREAK);
        }
        preview.push_str(text);
        preview.push_str(&part[body.len()..]);
    }
    Ok(preview)
}

#[derive(Clone, Default)]
struct FileDraft {
    base: Vec<u8>,
    lines: Lines,
}

#[derive(Clone, Default)]
struct Drafts(HashMap<String, FileDraft>);

impl Drafts {
    fn pending(&self, file: &SessionFileContentResponse) -> Option<&Lines> {
        self.0
            .get(&file.path)
            .filter(|draft| draft.base == fingerprint(&file.content))
            .map(|draft| &draft.lines)
    }

    fn line<'a>(&'a self, file: &'a SessionFileContentResponse, ix: usize) -> Option<&'a str> {
        self.pending(file)
            .and_then(|lines| lines.get(&ix))
            .map(String::as_str)
            .or_else(|| file.content.lines().nth(ix))
    }

    fn text(&self, file: &SessionFileContentResponse) -> Option<String> {
        match self.pending(file) {
            None => Some(file.content.clone()),
            Some(lines) => compose(&file.content, lines).ok(),
        }
    }

    fn set(&mut self, file: &SessionFileContentResponse, ix: usize, text: &str) {
        let base = fingerprint(&file.content);
        let draft = self.0.entry(file.path.clone()).or_default();
        if draft.base != base {
            *draft = FileDraft {
                base,
                lines: Lines::new(),
            };
        }
        draft.lines.insert(ix, text.to_owned());
    }

    fn unset(&mut self, file: &SessionFileContentResponse, ix: usize) {
        if self.pending(file).is_none() {
            return;
        }
        if let Some(draft) = self.0.get_mut(&file.path) {
            draft.lines.remove(&ix);
            if draft.lines.is_empty() {
                self.0.remove(&file.path);
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Held {
    preview: Vec<u8>,
    revision: Option<(u32, i64)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Revision {
    epoch: u64,
    pid: u32,
    preview: Vec<u8>,
    version: i64,
    generation: u64,
}

impl Revision {
    fn follows(&self, last: &Self) -> bool {
        if (self.epoch, self.pid) != (last.epoch, last.pid) {
            return true;
        }
        match self.version.cmp(&last.version) {
            Ordering::Less => false,
            Ordering::Equal => self.preview == last.preview && self.generation >= last.generation,
            Ordering::Greater => self.generation > last.generation,
        }
    }
}

#[derive(Clone, Copy)]
struct Before {
    held: bool,
    unsettled: Option<u64>,
}

#[derive(Default)]
struct Doc {
    last: Option<Revision>,
    held: bool,
    unsettled: Option<u64>,
}

impl Doc {
    fn begin(&mut self, epoch: u64) -> Before {
        let before = Before {
            held: self.held,
            unsettled: self.unsettled.filter(|failed| *failed == epoch),
        };
        self.held = false;
        self.unsettled = Some(epoch);
        before
    }

    fn settle(&mut self, before: Before, sent: &Target, epoch: u64, reply: &ReadResult) -> bool {
        if sent.operation == Operation::Diagnostics && reply.supported {
            self.held = self.confirm(sent, epoch, reply);
            self.unsettled = (!self.held).then_some(epoch);
            return self.held;
        }
        self.unsettled = before.unsettled;
        self.held = before.held
            && self.last.as_ref().is_some_and(|last| {
                last.epoch == epoch && last.pid == reply.pid && last.preview == sent.preview
            });
        self.unsettled.is_none()
    }

    fn confirm(&mut self, sent: &Target, epoch: u64, reply: &ReadResult) -> bool {
        let (Some(version), Some(generation)) =
            (reply.document_version, reply.diagnostics_generation)
        else {
            return false;
        };
        let next = Revision {
            epoch,
            pid: reply.pid,
            preview: sent.preview.clone(),
            version,
            generation,
        };
        if version < 1
            || generation == 0
            || self.last.as_ref().is_some_and(|last| !next.follows(last))
        {
            return false;
        }
        self.last = Some(next);
        true
    }
}

#[derive(Clone, Default)]
struct Ledger(Arc<Mutex<HashMap<(String, String), Slot>>>);

impl Ledger {
    fn slot(&self, root: &str, path: &str) -> Slot {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry((root.to_owned(), path.to_owned()))
            .or_default()
            .clone()
    }

    fn proofs(&self, root: &str, epoch: u64) -> Proofs {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|((held_root, _), _)| held_root == root)
            .filter_map(|((_, path), slot)| {
                let doc = slot.try_lock().ok()?;
                let last = doc.last.as_ref()?;
                (doc.held && last.epoch == epoch).then(|| (path.clone(), last.clone()))
            })
            .collect()
    }
}

fn connected(client: &DeskClient, cycle: u64) -> bool {
    !client.config().is_remote_attach()
        && !client.gate().is_revoked()
        && client.gate().connection_cycle() == cycle
}

async fn send_lsp_query(
    client: &DeskClient,
    mut doc: OwnedMutexGuard<Doc>,
    target: Target,
    text: String,
    epoch: u64,
    cycle: u64,
) -> Result<(bool, Result<ReadResult, DeskError>), &'static str> {
    let client = client.clone();
    tokio::spawn(async move {
        if !connected(&client, cycle) {
            return Err(CHANGED);
        }
        let before = doc.begin(epoch);
        let result = client
            .query_lsp(ReadQuery {
                worktree_root: &target.root,
                operation: target.operation,
                path: &target.path,
                line: target.line,
                character: target.character,
                buffer_text: &text,
            })
            .await;
        let trusted = result
            .as_ref()
            .is_ok_and(|reply| doc.settle(before, &target, epoch, reply));
        drop(doc);
        Ok((trusted, result))
    })
    .await
    .unwrap_or(Err(INTERRUPTED))
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Target {
    session: String,
    root: String,
    path: String,
    preview: Vec<u8>,
    line: u32,
    character: u32,
    operation: Operation,
}

#[derive(Debug)]
struct Row {
    path: String,
    line: usize,
    byte: usize,
    column: usize,
    message: String,
    proof: Proof,
}

#[derive(Debug)]
struct Report {
    reply: ReadResult,
    total: usize,
    rows: Vec<Row>,
}

fn result_paths(reply: &ReadResult, project_files: &HashSet<String>) -> HashSet<String> {
    reply
        .locations
        .iter()
        .chain(reply.diagnostics.iter().map(|item| &item.location))
        .map(|location| &location.path)
        .filter(|path| project_files.contains(*path) && language_for(path).is_some())
        .cloned()
        .collect()
}

fn target_proof(
    proofs: &Proofs,
    pid: u32,
    file: &SessionFileContentResponse,
    drafts: &Drafts,
) -> Proof {
    let server = proofs
        .get(&file.path)
        .filter(|last| last.pid == pid)
        .ok_or(UNPROVEN)?;
    drafts
        .text(file)
        .map(|text| fingerprint(&text))
        .filter(|local| *local == server.preview)
        .map(|preview| Held {
            preview,
            revision: Some((pid, server.version)),
        })
        .ok_or(MISMATCH)
}

fn locate(
    reply: &ReadResult,
    sources: &HashMap<String, SessionFileContentResponse>,
    drafts: &Drafts,
    sent: &Target,
    trusted: bool,
    proofs: &Proofs,
) -> (usize, Vec<Row>) {
    let targets: HashMap<&str, (&SessionFileContentResponse, Proof)> = sources
        .iter()
        .map(|(path, file)| {
            let proof = if *path == sent.path {
                trusted
                    .then(|| Held {
                        preview: sent.preview.clone(),
                        revision: None,
                    })
                    .ok_or(UNPROVEN)
            } else {
                target_proof(proofs, reply.pid, file, drafts)
            };
            (path.as_str(), (file, proof))
        })
        .collect();
    let mut total = 0;
    let mut rows = Vec::new();
    let entries = reply
        .diagnostics
        .iter()
        .map(|item| (&item.location, item.message.as_str()))
        .chain(reply.locations.iter().map(|location| (location, "")));
    for (location, message) in entries {
        let line = location.range.start_line as usize;
        let byte = location.range.start_character as usize;
        let Some((file, proof)) = targets
            .get(location.path.as_str())
            .filter(|_| location.range.encoding == "utf-8")
        else {
            continue;
        };
        let column = if proof.is_err() {
            0
        } else if let Some(prefix) = drafts.line(file, line).and_then(|text| text.get(..byte)) {
            prefix.chars().count() + 1
        } else {
            continue;
        };
        total += 1;
        if rows.len() < MAX_ROWS {
            rows.push(Row {
                path: location.path.clone(),
                line,
                byte,
                column,
                message: message.to_owned(),
                proof: proof.clone(),
            });
        }
    }
    (total, rows)
}

#[derive(Default)]
pub(super) struct Analysis {
    pub(super) available: bool,
    serial: u64,
    pending: bool,
    task: Option<tokio::task::AbortHandle>,
    cycle: Option<u64>,
    epoch: u64,
    ledger: Ledger,
    drafts: Drafts,
    line: usize,
    pub(super) draft: Option<ComposerBuffer>,
    outcome: Option<Outcome>,
}

impl Analysis {
    pub(super) fn invalidate(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
        self.pending = false;
        self.outcome = None;
        self.serial = self.serial.wrapping_add(1);
    }

    pub(super) fn reject_line_break(&mut self) {
        self.fail(LINE_BREAK);
    }

    fn fail(&mut self, message: &'static str) {
        self.invalidate();
        self.outcome = Some(Err(message));
    }

    fn begin(&mut self) -> u64 {
        self.invalidate();
        self.pending = true;
        self.serial
    }

    fn finish(&mut self, serial: u64) -> bool {
        if !self.pending || self.serial != serial {
            return false;
        }
        self.pending = false;
        self.task = None;
        true
    }

    fn complete(
        &mut self,
        serial: u64,
        sent: &Target,
        current: Option<&Target>,
        outcome: Option<Outcome>,
    ) {
        if self.finish(serial) && current == Some(sent) {
            self.outcome = Some(outcome.unwrap_or(Err(INTERRUPTED)));
        }
    }

    fn forget_proofs(&mut self) {
        self.invalidate();
        self.epoch = self.epoch.wrapping_add(1);
    }

    fn stash(&mut self, file: &SessionFileContentResponse) -> Result<(), &'static str> {
        let Some(draft) = self.draft.as_mut() else {
            return Ok(());
        };
        draft.unmark_text();
        let Some(original) = file.content.lines().nth(self.line) else {
            return Ok(());
        };
        if draft.text() == original {
            self.drafts.unset(file, self.line);
        } else if is_single_line(draft.text()) {
            self.drafts.set(file, self.line, draft.text());
        } else {
            return Err(LINE_BREAK);
        }
        let valid = self
            .drafts
            .pending(file)
            .is_none_or(|lines| lines.values().all(|text| is_single_line(text)));
        if valid { Ok(()) } else { Err(LINE_BREAK) }
    }

    fn preview(&self, file: &SessionFileContentResponse) -> Result<String, &'static str> {
        let mut lines = self.drafts.pending(file).cloned().unwrap_or_default();
        if let Some(draft) = &self.draft {
            lines.insert(self.line, draft.text().to_owned());
        }
        compose(&file.content, &lines)
    }

    fn discardable(&self, file: &SessionFileContentResponse) -> bool {
        let original = file.content.lines().nth(self.line).unwrap_or_default();
        self.drafts.pending(file).is_some()
            || self
                .draft
                .as_ref()
                .is_some_and(|draft| draft.text() != original)
    }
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

fn unverified(error: DeskError) -> &'static str {
    match error {
        DeskError::SessionRevoked
        | DeskError::HttpStatus {
            status: 401 | 503, ..
        } => failure(error),
        _ => UNVERIFIABLE,
    }
}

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
    let DeskError::HttpStatus {
        status: 503,
        message,
    } = error
    else {
        return false;
    };
    serde_json::from_str::<serde_json::Value>(message).is_ok_and(|body| {
        body.pointer("/error/code").and_then(|code| code.as_str()) == Some("lsp_not_installed")
    })
}

struct AnalysisRequest {
    project: String,
    file: SessionFileContentResponse,
    preview: String,
    target: Target,
    cycle: u64,
    epoch: u64,
    drafts: Drafts,
    ledger: Ledger,
}

struct Jump {
    source: AnalysisRequest,
    path: String,
    preview: Vec<u8>,
    pid: u32,
    version: i64,
}

impl Jump {
    fn shows_expected(&self, file: &SessionFileContentResponse, drafts: &Drafts) -> bool {
        drafts
            .text(file)
            .is_some_and(|text| fingerprint(&text) == self.preview)
    }

    fn check_connection(&self, client: &DeskClient) -> Result<(), &'static str> {
        if connected(client, self.source.cycle) {
            Ok(())
        } else {
            Err(CHANGED)
        }
    }

    async fn check_source(&self, client: &DeskClient) -> Result<(), &'static str> {
        self.source.check_file(client).await?;
        let paths = self.source.project_files(client).await?;
        self.check_connection(client)?;
        if !paths.contains(&self.path) {
            return Err(CHANGED);
        }
        self.source.check_binding(client).await
    }

    async fn target(
        &self,
        client: &DeskClient,
    ) -> Result<SessionFileContentResponse, &'static str> {
        let file = self
            .source
            .read_text(client, &self.path)
            .await
            .ok_or(UNVERIFIABLE)?;
        self.check_connection(client)?;
        if self.shows_expected(&file, &self.source.drafts) {
            Ok(file)
        } else {
            Err(MISMATCH)
        }
    }

    async fn execute(
        &self,
        client: &DeskClient,
    ) -> Result<SessionFileContentResponse, &'static str> {
        let root = &self.source.target.root;
        let doc = self
            .source
            .ledger
            .slot(root, &self.path)
            .try_lock_owned()
            .map_err(|_| UNVERIFIABLE)?;
        let proven = doc.held
            && doc.last.as_ref().is_some_and(|last| {
                (last.epoch, last.pid, last.version) == (self.source.epoch, self.pid, self.version)
                    && last.preview == self.preview
            });
        if !proven {
            return Err(UNVERIFIABLE);
        }
        self.check_connection(client)?;
        let file = self.target(client).await?;
        self.check_source(client).await?;
        client
            .verify_lsp_document(HeldDocument {
                worktree_root: root,
                path: &self.path,
                pid: self.pid,
                version: self.version,
                content_sha256: hex(&self.preview),
            })
            .await
            .map_err(unverified)?;
        self.check_connection(client)?;
        if self.target(client).await? != file {
            return Err(CHANGED);
        }
        self.check_source(client).await?;
        Ok(file)
    }
}

impl AnalysisRequest {
    fn same_place(&self, other: &Self) -> bool {
        self.project == other.project
            && self.target == other.target
            && self.file == other.file
            && (self.cycle, self.epoch) == (other.cycle, other.epoch)
    }

    async fn check_file(&self, client: &DeskClient) -> Result<(), &'static str> {
        let file = client
            .read_session_file(&self.target.session, &self.target.path)
            .await
            .map_err(failure)?;
        if file != self.file || !connected(client, self.cycle) {
            return Err(CHANGED);
        }
        Ok(())
    }

    async fn check_binding(&self, client: &DeskClient) -> Result<(), &'static str> {
        let snapshot = client
            .get_session_snapshot(&self.target.session, Some(1))
            .await
            .map_err(failure)?;
        if snapshot.session.id != self.target.session
            || snapshot.session.project_id.as_ref() != Some(&self.project)
            || snapshot.project_archived
            || !connected(client, self.cycle)
        {
            return Err(CHANGED);
        }
        Ok(())
    }

    async fn project_files(&self, client: &DeskClient) -> Result<HashSet<String>, &'static str> {
        let list = client
            .list_session_files(&self.target.session)
            .await
            .map_err(failure)?;
        let paths: HashSet<String> = list
            .entries
            .into_iter()
            .filter(|entry| entry.kind == "file")
            .map(|entry| entry.path)
            .collect();
        if list.root != self.target.root || !paths.contains(&self.target.path) {
            return Err(CHANGED);
        }
        Ok(paths)
    }

    async fn sources(
        &self,
        client: &DeskClient,
        wanted: HashSet<String>,
    ) -> HashMap<String, SessionFileContentResponse> {
        let mut sources = HashMap::new();
        for path in wanted {
            if path == self.target.path {
                sources.insert(path, self.file.clone());
            } else if let Some(file) = self.read_text(client, &path).await {
                sources.insert(path, file);
            }
        }
        sources
    }

    async fn read_text(
        &self,
        client: &DeskClient,
        path: &str,
    ) -> Option<SessionFileContentResponse> {
        client
            .read_session_file(&self.target.session, path)
            .await
            .ok()
            .filter(|file| file.path == path && !file.binary && !file.truncated)
    }

    async fn execute(&self, client: &DeskClient) -> Outcome {
        let slot = self.ledger.slot(&self.target.root, &self.target.path);
        let doc = slot.lock_owned().await;
        self.check_file(client).await?;
        let paths = self.project_files(client).await?;
        self.check_binding(client).await?;
        let proofs = self.ledger.proofs(&self.target.root, self.epoch);
        let (trusted, result) = send_lsp_query(
            client,
            doc,
            self.target.clone(),
            self.preview.clone(),
            self.epoch,
            self.cycle,
        )
        .await?;
        let reply = match result {
            Ok(reply) => reply,
            Err(error) if missing_server(&error) => {
                let status = client
                    .lsp_status(&self.target.path)
                    .await
                    .map_err(failure)?;
                return Err(unavailable_message(status));
            }
            Err(error) => return Err(failure(error)),
        };
        if self.target.operation == Operation::Diagnostics && reply.supported && !trusted {
            return Err(UNCONFIRMED);
        }
        let sources = self.sources(client, result_paths(&reply, &paths)).await;
        self.check_file(client).await?;
        self.check_binding(client).await?;
        let (total, rows) = locate(
            &reply,
            &sources,
            &self.drafts,
            &self.target,
            trusted,
            &proofs,
        );
        Ok(Report { reply, total, rows })
    }
}

impl DiffPane {
    pub(super) fn clear_analysis(&mut self) {
        if self.analysis.draft.take().is_some() {
            self.filter_focused = false;
        }
        self.analysis.forget_proofs();
        self.analysis.drafts = Drafts::default();
        self.analysis.cycle = None;
    }

    pub(super) fn reset_analysis(&mut self) {
        if let Some(file) = &self.loaded_file {
            let _ = self.analysis.stash(file);
        }
        if self.analysis.draft.take().is_some() {
            self.filter_focused = false;
        }
        self.analysis.invalidate();
    }

    pub(super) fn sync_analysis_connection(&mut self) {
        let cycle = self
            .workbench_client
            .as_ref()
            .map(|client| client.gate().connection_cycle());
        if self.analysis.cycle != cycle {
            self.analysis.forget_proofs();
            self.analysis.cycle = cycle;
        }
    }

    pub(super) fn commit_analysis_draft(&mut self) -> bool {
        let Some(file) = &self.loaded_file else {
            return true;
        };
        let Err(message) = self.analysis.stash(file) else {
            return true;
        };
        if !self.analysis_enabled() {
            return true;
        }
        self.analysis.fail(message);
        false
    }

    fn discard_analysis_draft(&mut self) {
        self.analysis.draft = None;
        self.filter_focused = false;
        self.analysis.invalidate();
        if let Some(path) = &self.selected_file_path {
            self.analysis.drafts.0.remove(path);
        }
    }

    fn lists_file(&self, path: &str) -> bool {
        self.file_list.as_ref().is_some_and(|list| {
            list.entries
                .iter()
                .any(|entry| entry.kind == "file" && entry.path == path)
        })
    }

    pub(crate) fn analysis_enabled(&self) -> bool {
        self.analysis.available
            && self.inspector_visible
            && self.active_tab == InspectorTab::Files
            && self.session_id.is_some()
            && self.browser_project.is_some()
            && self.workbench_client.as_ref().is_some_and(|client| {
                !client.config().is_remote_attach() && !client.gate().is_revoked()
            })
            && self.files_error.is_none()
            && self.file_error.is_none()
            && !self.file_loading
            && self.loaded_file.as_ref().is_some_and(|file| {
                !file.truncated
                    && !file.binary
                    && !file.content.is_empty()
                    && self.selected_file_path.as_ref() == Some(&file.path)
                    && language_for(&file.path).is_some()
                    && self.lists_file(&file.path)
            })
    }

    pub(super) fn select_analysis_row(&mut self, line: usize) {
        let live = self
            .analysis
            .draft
            .as_ref()
            .filter(|_| self.analysis.line == line)
            .map(|draft| draft.text());
        let Some(text) = live.or_else(|| {
            self.loaded_file
                .as_ref()
                .and_then(|file| self.analysis.drafts.line(file, line))
        }) else {
            return;
        };
        let byte = text.len() - text.trim_start().len();
        self.select_analysis_line(line, byte);
    }

    pub(super) fn select_analysis_line(&mut self, line: usize, byte: usize) {
        self.sync_analysis_connection();
        if !self.analysis_enabled() {
            return;
        }
        if self.analysis.line == line
            && let Some(draft) = self.analysis.draft.as_mut()
        {
            if draft.text().is_char_boundary(byte) && draft.cursor_utf8() != byte {
                draft.set_selection_utf8(byte, byte);
                self.analysis.invalidate();
            }
            return;
        }
        let Some(text) = self
            .loaded_file
            .as_ref()
            .and_then(|file| self.analysis.drafts.line(file, line))
            .filter(|text| text.is_char_boundary(byte))
            .map(str::to_owned)
        else {
            return;
        };
        if !self.commit_analysis_draft() {
            return;
        }
        let mut draft = ComposerBuffer::with_max_bytes(text.len().max(MIN_DRAFT_BYTES));
        draft.replace_text_in_range(None, &text);
        draft.set_selection_utf8(byte, byte);
        self.analysis.invalidate();
        self.analysis.line = line;
        self.analysis.draft = Some(draft);
        self.viewer_lines_scroll
            .scroll_to_item_strict(line, ScrollStrategy::Center);
    }

    fn analysis_request(&self, operation: Operation) -> Result<AnalysisRequest, &'static str> {
        let (
            true,
            Some(draft),
            Some(file),
            Some(session),
            Some(project),
            Some(list),
            Some(client),
            Ok(line),
        ) = (
            self.analysis_enabled(),
            &self.analysis.draft,
            &self.loaded_file,
            &self.session_id,
            &self.browser_project,
            &self.file_list,
            &self.workbench_client,
            u32::try_from(self.analysis.line),
        )
        else {
            return Err(CHANGED);
        };
        let preview = self.analysis.preview(file)?;
        Ok(AnalysisRequest {
            project: project.clone(),
            target: Target {
                session: session.clone(),
                root: list.root.clone(),
                path: file.path.clone(),
                preview: fingerprint(&preview),
                line,
                character: u32::try_from(draft.cursor_utf8()).map_err(|_| CHANGED)?,
                operation,
            },
            file: file.clone(),
            preview,
            cycle: client.gate().connection_cycle(),
            epoch: self.analysis.epoch,
            drafts: self.analysis.drafts.clone(),
            ledger: self.analysis.ledger.clone(),
        })
    }

    fn start_analysis(&mut self, operation: Operation, cx: &mut Context<Self>) {
        self.sync_analysis_connection();
        cx.notify();
        if !self.commit_analysis_draft() {
            return;
        }
        let request = match self.analysis_request(operation) {
            Ok(request) => request,
            Err(message) => {
                self.analysis.fail(message);
                return;
            }
        };
        let (Some(runtime), Some(client)) =
            (self.live_runtime.clone(), self.workbench_client.clone())
        else {
            return;
        };
        let serial = self.analysis.begin();
        let sent = request.target.clone();
        let task = runtime.spawn(async move { request.execute(&client).await });
        self.analysis.task = Some(task.abort_handle());
        cx.spawn(async move |this, cx| {
            let outcome = task.await.ok();
            let _ = this.update(cx, |pane, cx| {
                pane.sync_analysis_connection();
                let current = pane
                    .analysis_request(operation)
                    .ok()
                    .map(|request| request.target);
                pane.analysis
                    .complete(serial, &sent, current.as_ref(), outcome);
                cx.notify();
            });
        })
        .detach();
    }

    fn follow_location(
        &mut self,
        path: String,
        line: usize,
        byte: usize,
        proof: Proof,
        cx: &mut Context<Self>,
    ) {
        self.sync_analysis_connection();
        cx.notify();
        if !self.analysis_enabled() || !self.commit_analysis_draft() {
            return;
        }
        let expected = match proof {
            Ok(expected) => expected,
            Err(message) => {
                self.analysis.fail(message);
                return;
            }
        };
        let same_file = self.selected_file_path.as_ref() == Some(&path);
        match expected.revision {
            None if same_file => {}
            Some((pid, version)) if !same_file => {
                match self.analysis_request(Operation::Definition) {
                    Ok(source) => {
                        let jump = Jump {
                            source,
                            path,
                            preview: expected.preview,
                            pid,
                            version,
                        };
                        self.start_jump(jump, line, byte, cx);
                    }
                    Err(message) => self.analysis.fail(message),
                }
                return;
            }
            _ => {
                self.analysis.fail(UNVERIFIABLE);
                return;
            }
        }
        let shown = self
            .loaded_file
            .as_ref()
            .and_then(|file| self.analysis.preview(file).ok());
        if shown.is_some_and(|text| fingerprint(&text) == expected.preview) {
            self.select_analysis_line(line, byte);
        } else {
            self.analysis.fail(MISMATCH);
        }
    }

    fn start_jump(&mut self, jump: Jump, line: usize, byte: usize, cx: &mut Context<Self>) {
        let (Some(runtime), Some(client)) =
            (self.live_runtime.clone(), self.workbench_client.clone())
        else {
            self.analysis.fail(CHANGED);
            return;
        };
        let serial = self.analysis.begin();
        let jump = Arc::new(jump);
        let request = jump.clone();
        let task = runtime.spawn(async move { request.execute(&client).await });
        self.analysis.task = Some(task.abort_handle());
        cx.spawn(async move |this, cx| {
            let outcome = task.await.unwrap_or(Err(INTERRUPTED));
            let _ = this.update(cx, |pane, cx| {
                pane.sync_analysis_connection();
                cx.notify();
                if !pane.analysis.finish(serial) {
                    return;
                }
                match outcome {
                    Ok(file) if pane.may_finish_jump(&jump, &file) => {
                        pane.open_file(jump.path.clone(), cx);
                        pane.apply_file_content(&jump.path, file);
                        pane.select_analysis_line(line, byte);
                    }
                    Ok(_) => pane.analysis.fail(CHANGED),
                    Err(message) => pane.analysis.fail(message),
                }
            });
        })
        .detach();
    }

    fn may_finish_jump(&self, jump: &Jump, file: &SessionFileContentResponse) -> bool {
        self.lists_file(&jump.path)
            && jump.shows_expected(file, &self.analysis.drafts)
            && self
                .analysis_request(jump.source.target.operation)
                .is_ok_and(|current| current.same_place(&jump.source))
    }

    pub(super) fn render_analysis(
        &self,
        palette: &'static ThemePalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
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
        let (Some(draft), Some(file)) = (&self.analysis.draft, &self.loaded_file) else {
            return panel.child(button("lsp-open", "코드 분석 · 줄을 선택하세요").on_click(
                cx.listener(|pane, _, window, cx| {
                    pane.select_analysis_line(0, 0);
                    pane.focus_filter(window, cx);
                }),
            ));
        };
        let line = self.analysis.line;
        let column = draft.text()[..draft.cursor_utf8()].chars().count() + 1;
        let focused = self.input_focused() && self.focus_handle.is_focused(window);
        let original = file.content.lines().nth(line).unwrap_or_default();
        let edited = draft.text() != original;
        if edited {
            panel = panel.child(
                div()
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .child(format!("변경 전 · {original}")),
            );
        }
        panel = panel
            .child(format!(
                "{}행 {column}열 · 변경 미리보기 · 파일에 저장하지 않음",
                line + 1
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
        if self.analysis.pending {
            actions = actions
                .child("분석 중…")
                .child(button("lsp-cancel", "조회 취소").on_click(cx.listener(
                    |pane, _, _, cx| {
                        pane.analysis.invalidate();
                        cx.notify();
                    },
                )));
        } else {
            for (id, label, operation) in [
                ("lsp-diagnostics", "진단", Operation::Diagnostics),
                ("lsp-definition", "정의", Operation::Definition),
                ("lsp-references", "참조", Operation::References),
            ] {
                actions = actions.child(button(id, label).on_click(
                    cx.listener(move |pane, _, _, cx| pane.start_analysis(operation, cx)),
                ));
            }
        }
        if self.analysis.discardable(file) {
            actions = actions.child(button("lsp-discard", "이 파일 변경 버리기").on_click(
                cx.listener(|pane, _, _, cx| {
                    pane.discard_analysis_draft();
                    cx.notify();
                }),
            ));
        }
        panel = panel.child(
            actions.child(
                button("lsp-close", "닫기").on_click(cx.listener(|pane, _, _, cx| {
                    if pane.commit_analysis_draft() {
                        pane.reset_analysis();
                    }
                    cx.notify();
                })),
            ),
        );
        let report = match &self.analysis.outcome {
            None => return panel,
            Some(Err(message)) => return panel.child(*message),
            Some(Ok(report)) if !report.reply.supported => {
                return panel.child("이 언어 서버가 지원하지 않는 조회입니다.");
            }
            Some(Ok(report)) => report,
        };
        if report.total == 0 {
            return panel.child("표시할 조회 결과가 없습니다.");
        }
        let serial = self.analysis.serial;
        let mut rows = div()
            .id("lsp-results")
            .overflow_y_scroll()
            .max_h(px(dim::legacy::D80));
        for (ix, row) in report.rows.iter().enumerate() {
            let (path, line, byte) = (row.path.clone(), row.line, row.byte);
            let proof = row.proof.clone();
            let place = match proof {
                Ok(_) => format!("{}열", row.column),
                Err(UNPROVEN) => "이동 불가(서버 분석 내용 미확인)".to_owned(),
                Err(_) => "이동 불가(미리보기 불일치)".to_owned(),
            };
            rows = rows.child(
                div()
                    .id(("lsp-row", ix))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(palette.s2)))
                    .on_click(cx.listener(move |pane, _, _, cx| {
                        pane.sync_analysis_connection();
                        if pane.analysis.serial == serial {
                            pane.follow_location(path.clone(), line, byte, proof.clone(), cx);
                        }
                    }))
                    .child(format!(
                        "{} · {}행 {place} {}",
                        row.path,
                        line + 1,
                        row.message
                    )),
            );
        }
        panel
            .child(format!("{}건 · 최대 {MAX_ROWS}건 표시", report.total))
            .child(rows)
    }
}

#[cfg(all(feature = "test-support", unix))]
#[path = "../../tests/lsp_real_server_journey.rs"]
pub mod journey;

#[cfg(test)]
mod tests {
    use super::*;
    use desk_protocol::DeskConfig;
    use serde_json::{Value, json};
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::time::Duration;

    fn file(path: &str, content: &str) -> SessionFileContentResponse {
        serde_json::from_value(json!({"path":path,"content":content})).unwrap()
    }

    fn buffer(text: &str) -> ComposerBuffer {
        let mut draft = ComposerBuffer::with_max_bytes(MIN_DRAFT_BYTES);
        draft.replace_text_in_range(None, text);
        draft
    }

    fn reply(pid: u32, version: i64, generation: u64) -> Value {
        json!({
            "source":"afdesk_lsp_manager","language":"rust","worktreeRoot":"/project",
            "operation":"diagnostics","supported":true,"pid":pid,
            "documentVersion":version,"diagnosticsGeneration":generation,
            "locations":[],"diagnostics":[]
        })
    }

    fn definition_reply() -> String {
        let mut definition = reply(7, 1, 1);
        definition["operation"] = json!("definition");
        definition["documentVersion"] = Value::Null;
        definition["diagnosticsGeneration"] = Value::Null;
        definition.to_string()
    }

    fn report(pid: u32, version: i64, generation: u64) -> Report {
        Report {
            reply: serde_json::from_value(reply(pid, version, generation)).unwrap(),
            total: 0,
            rows: Vec::new(),
        }
    }

    fn accept_request(listener: &TcpListener) -> (TcpStream, String, Vec<u8>) {
        let (socket, _) = listener.accept().unwrap();
        let timeout = Some(Duration::from_secs(5));
        socket.set_read_timeout(timeout).unwrap();
        let mut reader = BufReader::new(socket);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let request = line.trim_end().to_owned();
        let mut size = 0;
        loop {
            line.clear();
            assert_ne!(reader.read_line(&mut line).unwrap(), 0);
            if line == "\r\n" {
                break;
            }
            if let Some((key, value)) = line.split_once(':')
                && key.eq_ignore_ascii_case("content-length")
            {
                size = value.trim().parse().unwrap();
            }
        }
        let mut body = vec![0; size];
        reader.read_exact(&mut body).unwrap();
        (reader.into_inner(), request, body)
    }

    fn accept_query(listener: &TcpListener) -> (TcpStream, String) {
        let (socket, request, body) = accept_request(listener);
        assert_eq!(request, "POST /api/lsp/query HTTP/1.1");
        let body: Value = serde_json::from_slice(&body).unwrap();
        (socket, body["bufferText"].as_str().unwrap().to_owned())
    }

    fn respond(mut socket: TcpStream, status: &str, body: &str) {
        write!(
            socket,
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
    }

    type Sent = Result<(bool, Result<ReadResult, DeskError>), &'static str>;
    type Asked = tokio::task::JoinHandle<Sent>;
    type Jumped = tokio::task::JoinHandle<Result<SessionFileContentResponse, &'static str>>;

    struct Wire {
        listener: TcpListener,
        client: DeskClient,
        runtime: tokio::runtime::Runtime,
        ledger: Ledger,
    }

    impl Wire {
        fn new() -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}", listener.local_addr().unwrap());
            Self {
                listener,
                client: DeskClient::new(DeskConfig::new(url, "t".repeat(32)).unwrap()).unwrap(),
                runtime: tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .build()
                    .unwrap(),
                ledger: Ledger::default(),
            }
        }

        fn ask(&self, text: &str, operation: Operation) -> Asked {
            self.ask_in(1, "a.rs", text, operation)
        }

        fn ask_in(&self, epoch: u64, path: &str, text: &str, operation: Operation) -> Asked {
            let client = self.client.clone();
            let cycle = client.gate().connection_cycle();
            let slot = self.ledger.slot("/project", path);
            let sent = Target {
                path: path.to_owned(),
                operation,
                ..target(text, 0, 0)
            };
            let text = text.to_owned();
            self.runtime.spawn(async move {
                let doc = slot.lock_owned().await;
                send_lsp_query(&client, doc, sent, text, epoch, cycle).await
            })
        }

        fn define(&self, epoch: u64, path: &str, text: &str) -> bool {
            let asked = self.ask_in(epoch, path, text, Operation::Definition);
            respond(self.receive(text), "200 OK", &definition_reply());
            self.trusted(asked)
        }

        fn request(&self) -> AnalysisRequest {
            AnalysisRequest {
                project: "project".into(),
                file: file("a.rs", "c"),
                preview: "c".into(),
                target: target("c", 0, 0),
                cycle: self.client.gate().connection_cycle(),
                epoch: 1,
                drafts: Drafts::default(),
                ledger: self.ledger.clone(),
            }
        }

        fn execute(&self) -> tokio::task::JoinHandle<Outcome> {
            let client = self.client.clone();
            let request = self.request();
            self.runtime
                .spawn(async move { request.execute(&client).await })
        }

        fn jump(&self) -> Jumped {
            let client = self.client.clone();
            let jump = Jump {
                source: self.request(),
                path: "b.rs".into(),
                preview: fingerprint("one\n"),
                pid: 7,
                version: 4,
            };
            self.runtime
                .spawn(async move { jump.execute(&client).await })
        }

        fn jumped(&self, jumped: Jumped) -> Result<SessionFileContentResponse, &'static str> {
            self.assert_idle();
            self.runtime.block_on(jumped).unwrap()
        }

        fn answer_source(&self, project: &str) {
            self.answer_file();
            self.answer("files", &Self::source_files("/project"));
            self.answer_binding(project);
        }

        fn source_files(root: &str) -> Value {
            json!({"root":root,"entries":[
                {"path":"a.rs","kind":"file"},{"path":"b.rs","kind":"file"}
            ]})
        }

        fn diagnose_target(&self, version: i64) {
            let asked = self.ask_in(1, "b.rs", "one\n", Operation::Diagnostics);
            let body = reply(7, version, version.unsigned_abs()).to_string();
            respond(self.receive("one\n"), "200 OK", &body);
            assert!(self.trusted(asked));
        }

        fn answer_target(&self, content: &str) {
            self.answer(
                "files/content?path=b.rs",
                &json!({"path":"b.rs","content":content}),
            );
        }

        fn receive_verify(&self) -> (TcpStream, Value) {
            let (socket, request, body) = accept_request(&self.listener);
            assert_eq!(request, "POST /api/lsp/document/verify HTTP/1.1");
            let body: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(
                body,
                json!({
                    "language":"rust","worktreeRoot":"/project","path":"b.rs",
                    "pid":7,"documentVersion":4,
                    "contentSha256":hex(&fingerprint("one\n"))
                })
            );
            (socket, body)
        }

        fn answer_verify(&self, status: &str, held_version: i64) {
            let (socket, mut body) = self.receive_verify();
            body["documentVersion"] = json!(held_version);
            respond(socket, status, &body.to_string());
        }

        fn receive_read(&self, path: &str) -> TcpStream {
            let (socket, request, _) = accept_request(&self.listener);
            assert_eq!(request, format!("GET /api/sessions/s/{path} HTTP/1.1"));
            socket
        }

        fn answer(&self, path: &str, body: &Value) {
            respond(self.receive_read(path), "200 OK", &body.to_string());
        }

        fn answer_file(&self) {
            self.answer(
                "files/content?path=a.rs",
                &json!({"path":"a.rs","content":"c"}),
            );
        }

        fn answer_binding(&self, project: &str) {
            self.answer(
                "snapshot?turns=1",
                &json!({"seq":1,"session":{"id":"s","projectId":project,"status":"idle"}}),
            );
        }

        fn answer_before_binding(&self) {
            self.answer_file();
            self.answer(
                "files",
                &json!({"root":"/project","entries":[{"path":"a.rs","kind":"file"}]}),
            );
        }

        fn assert_changed(&self, executed: tokio::task::JoinHandle<Outcome>) {
            self.assert_idle();
            let outcome = self.runtime.block_on(executed).unwrap();
            assert!(matches!(outcome, Err(CHANGED)), "{outcome:?}");
        }

        fn receive(&self, expected: &str) -> TcpStream {
            let (socket, text) = accept_query(&self.listener);
            assert_eq!(text, expected);
            socket
        }

        fn assert_idle(&self) {
            self.listener.set_nonblocking(true).unwrap();
            std::thread::sleep(Duration::from_millis(100));
            let early = self.listener.accept();
            assert_eq!(early.unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
            self.listener.set_nonblocking(false).unwrap();
        }

        fn trusted(&self, asked: Asked) -> bool {
            self.runtime.block_on(asked).unwrap().unwrap().0
        }

        fn diagnose(&self, text: &str, version: i64) {
            let asked = self.ask(text, Operation::Diagnostics);
            respond(
                self.receive(text),
                "200 OK",
                &reply(7, version, version.unsigned_abs()).to_string(),
            );
            assert!(self.trusted(asked));
            assert_eq!(self.held(), Some((version, fingerprint(text))));
        }

        fn wait_idle(&self) {
            let slot = self.ledger.slot("/project", "a.rs");
            drop(self.runtime.block_on(slot.lock()));
        }

        fn held(&self) -> Option<(i64, Vec<u8>)> {
            self.ledger
                .proofs("/project", 1)
                .remove("a.rs")
                .map(|last| (last.version, last.preview))
        }
    }

    fn target(text: &str, line: u32, character: u32) -> Target {
        Target {
            session: "s".into(),
            root: "/project".into(),
            path: "a.rs".into(),
            preview: fingerprint(text),
            line,
            character,
            operation: Operation::Diagnostics,
        }
    }

    fn settle(doc: &mut Doc, sent: &Target, epoch: u64, reply: Value) -> bool {
        let before = doc.begin(epoch);
        assert!(!doc.held && doc.unsettled == Some(epoch));
        doc.settle(before, sent, epoch, &serde_json::from_value(reply).unwrap())
    }

    fn version(doc: &Doc) -> Option<i64> {
        doc.last.as_ref().map(|last| last.version)
    }

    fn revision(pid: u32, version: i64, text: &str) -> Revision {
        Revision {
            epoch: 1,
            pid,
            preview: fingerprint(text),
            version,
            generation: 1,
        }
    }

    fn held(text: &str, revision: Option<(u32, i64)>) -> Held {
        Held {
            preview: fingerprint(text),
            revision,
        }
    }

    #[test]
    fn code_analysis_validates_every_pending_line() {
        let source = "가😀\r\nsecond\r\nlast";
        let lines = |entries: &[(usize, &str)]| -> Lines {
            entries
                .iter()
                .map(|(ix, text)| (*ix, (*text).to_owned()))
                .collect()
        };
        assert_eq!(
            compose(source, &lines(&[(0, "변경"), (2, "")])).as_deref(),
            Ok("변경\r\nsecond\r\n")
        );
        for text in ["a\rb", "a\nb", "a\r\nb", "a\r", "a\0b"] {
            assert_eq!(
                compose(source, &lines(&[(0, "ok"), (1, text)])),
                Err(LINE_BREAK)
            );
        }
        assert_eq!(compose(source, &lines(&[(3, "x")])), Err(LINE_BREAK));
        assert_eq!(compose("a\rb\nc\n", &Lines::new()), Err(LINE_BREAK));
    }

    #[test]
    fn code_analysis_keeps_valid_drafts_across_lines_and_files() {
        let (a, b) = (file("a.rs", "one\ntwo\n"), file("b.rs", "other\n"));
        let mut state = Analysis {
            draft: Some(buffer("ONE")),
            ..Analysis::default()
        };
        assert_eq!(state.stash(&a), Ok(()));
        state.line = 1;
        state.draft = Some(buffer("TWO"));
        assert_eq!(state.preview(&a).as_deref(), Ok("ONE\nTWO\n"));
        assert_eq!(state.stash(&a), Ok(()));
        state.line = 0;
        state.draft = Some(buffer("OTHER"));
        assert_eq!(state.stash(&b), Ok(()));
        state.draft = None;
        assert_eq!(state.preview(&a).as_deref(), Ok("ONE\nTWO\n"));
        assert_eq!(state.preview(&b).as_deref(), Ok("OTHER\n"));
        let rewritten = file("a.rs", "new\n");
        assert_eq!(state.preview(&rewritten).as_deref(), Ok("new\n"));

        state.draft = Some(buffer("ONE\rbad"));
        assert_eq!(state.stash(&a), Err(LINE_BREAK));
        assert_eq!(state.drafts.line(&a, 0), Some("ONE"));
        state.draft = Some(buffer("one"));
        assert_eq!(state.stash(&a), Ok(()));
        assert_eq!(state.preview(&a).as_deref(), Ok("one\nTWO\n"));
        state.drafts.set(&a, 1, "T\rWO");
        assert_eq!(state.stash(&a), Err(LINE_BREAK));
    }

    #[test]
    fn code_analysis_offers_discard_only_for_changes_to_the_loaded_content() {
        let (before, after) = (file("a.rs", "one\ntwo\n"), file("a.rs", "new\ntwo\n"));
        let mut state = Analysis::default();
        assert!(!state.discardable(&before));
        state.drafts.set(&before, 0, "ONE");
        assert!(state.discardable(&before));
        assert!(state.drafts.0.contains_key(&after.path));
        assert!(!state.discardable(&after));
        state.draft = Some(buffer("new"));
        assert!(!state.discardable(&after));
        state.draft = Some(buffer("NEW"));
        assert!(state.discardable(&after));
    }

    #[test]
    fn code_analysis_rejects_revisions_the_server_did_not_advance() {
        let (original, edited) = (target("a", 0, 0), target("b", 0, 0));
        let mut doc = Doc::default();
        assert!(settle(&mut doc, &original, 1, reply(7, 2, 5)));
        for (sent, stale) in [
            (&edited, reply(7, 2, 5)),
            (&edited, reply(7, 2, 6)),
            (&edited, reply(7, 3, 5)),
            (&original, reply(7, 1, 6)),
            (&original, reply(7, 2, 4)),
            (&edited, reply(7, 3, 0)),
        ] {
            assert!(!settle(&mut doc, sent, 1, stale));
            assert!(!doc.held && doc.unsettled == Some(1));
            assert_eq!(version(&doc), Some(2));
        }
        assert!(settle(&mut doc, &original, 1, reply(7, 2, 5)));
        assert!(doc.held && doc.unsettled.is_none());
        assert!(settle(&mut doc, &edited, 1, reply(7, 3, 6)));
        assert!(settle(&mut doc, &edited, 1, reply(8, 1, 1)));
        assert!(settle(&mut doc, &edited, 2, reply(8, 1, 1)));
        assert_eq!(version(&doc), Some(1));
    }

    #[test]
    fn code_analysis_unversioned_replies_never_create_proof() {
        let unversioned = |pid: u32| {
            let mut reply = reply(pid, 1, 1);
            reply["operation"] = json!("definition");
            reply["documentVersion"] = Value::Null;
            reply["diagnosticsGeneration"] = Value::Null;
            reply
        };
        let definition = |text: &str| Target {
            operation: Operation::Definition,
            ..target(text, 0, 0)
        };
        let mut doc = Doc::default();
        assert!(settle(&mut doc, &definition("a"), 1, unversioned(7)));
        assert!(!doc.held);
        for (text, pid, epoch, kept) in [
            ("a", 7, 1, true),
            ("b", 7, 1, false),
            ("a", 8, 1, false),
            ("a", 7, 2, false),
        ] {
            let mut doc = Doc::default();
            assert!(settle(&mut doc, &target("a", 0, 0), 1, reply(7, 3, 3)));
            let sent = definition(text);
            assert!(settle(&mut doc, &sent, epoch, unversioned(pid)));
            assert_eq!(doc.held, kept, "{text} {pid} {epoch}");
        }
        doc.begin(1);
        assert!(!settle(&mut doc, &definition("a"), 1, unversioned(7)));
        assert!(!doc.held && doc.unsettled == Some(1));
        assert!(settle(&mut doc, &definition("a"), 2, unversioned(7)));
        assert!(!doc.held && doc.unsettled.is_none());
    }

    #[test]
    fn code_analysis_failure_only_distrusts_its_document_and_connection() {
        let wire = Wire::new();
        let failed = wire.ask("b", Operation::Diagnostics);
        drop(wire.receive("b"));
        assert!(!wire.trusted(failed));
        assert!(!wire.define(1, "a.rs", "c"));
        assert!(wire.define(1, "b.rs", "c"));

        let lost = wire.ask("b", Operation::Diagnostics);
        let socket = wire.receive("b");
        wire.client.gate().advance_connection_cycle();
        let reconnected = wire.ask_in(2, "a.rs", "c", Operation::Definition);
        wire.assert_idle();
        drop(socket);
        assert!(!wire.trusted(lost));
        respond(wire.receive("c"), "200 OK", &definition_reply());
        assert!(wire.trusted(reconnected));
        assert!(wire.define(2, "a.rs", "c"));
        assert!(wire.ledger.proofs("/project", 2).is_empty());
    }

    #[test]
    fn code_analysis_waiter_from_an_old_connection_is_never_sent() {
        let wire = Wire::new();
        let first = wire.ask("c", Operation::Diagnostics);
        let socket = wire.receive("c");
        let waiter = wire.ask("b", Operation::Diagnostics);
        wire.assert_idle();
        wire.client.gate().advance_connection_cycle();
        respond(socket, "200 OK", &reply(7, 1, 1).to_string());
        assert!(wire.trusted(first));
        let refused = wire.runtime.block_on(waiter).unwrap();
        assert!(matches!(refused, Err(CHANGED)));
        wire.assert_idle();
        assert_eq!(wire.held(), Some((1, fingerprint("c"))));
    }

    #[test]
    fn code_analysis_rechecks_project_and_connection_before_dispatch() {
        let wire = Wire::new();
        let moved = wire.execute();
        wire.answer_before_binding();
        wire.answer_binding("other");
        wire.assert_changed(moved);

        let reconnected = wire.execute();
        wire.answer_before_binding();
        wire.client.gate().advance_connection_cycle();
        wire.answer_binding("project");
        wire.assert_changed(reconnected);

        let moved_after_reply = wire.execute();
        wire.answer_before_binding();
        wire.answer_binding("project");
        respond(wire.receive("c"), "200 OK", &reply(7, 1, 1).to_string());
        wire.answer_file();
        wire.answer_binding("other");
        wire.assert_changed(moved_after_reply);
    }

    #[test]
    fn code_analysis_jump_needs_server_confirmation_and_unchanged_context() {
        let wire = Wire::new();
        assert_eq!(wire.jumped(wire.jump()), Err(UNVERIFIABLE));
        wire.diagnose_target(4);
        let ask = || {
            let jumped = wire.jump();
            wire.answer_target("one\n");
            wire.answer_source("project");
            jumped
        };

        let jumped = ask();
        wire.answer_verify("200 OK", 4);
        wire.answer_target("one\n");
        wire.answer_source("project");
        assert_eq!(wire.jumped(jumped), Ok(file("b.rs", "one\n")));

        for (status, held_version) in [("409 Conflict", 4), ("404 Not Found", 4), ("200 OK", 5)] {
            let jumped = ask();
            wire.answer_verify(status, held_version);
            assert_eq!(wire.jumped(jumped), Err(UNVERIFIABLE), "{status}");
        }

        let jumped = wire.jump();
        wire.answer_target("new\none\n");
        assert_eq!(wire.jumped(jumped), Err(MISMATCH));

        let jumped = ask();
        wire.answer_verify("200 OK", 4);
        wire.answer_target("new\none\n");
        assert_eq!(wire.jumped(jumped), Err(MISMATCH));

        let jumped = ask();
        wire.answer_verify("200 OK", 4);
        wire.answer_target("one\n");
        wire.answer_source("other");
        assert_eq!(wire.jumped(jumped), Err(CHANGED));

        let jumped = ask();
        let (socket, body) = wire.receive_verify();
        wire.client.gate().advance_connection_cycle();
        respond(socket, "200 OK", &body.to_string());
        assert_eq!(wire.jumped(jumped), Err(CHANGED));

        wire.diagnose_target(5);
        assert_eq!(wire.jumped(wire.jump()), Err(UNVERIFIABLE));
    }

    #[test]
    fn code_analysis_jump_never_sends_proof_after_context_changes() {
        let wire = Wire::new();
        wire.diagnose_target(4);
        let assert_unsent = |jumped: Jumped| {
            assert_eq!(wire.jumped(jumped), Err(CHANGED));
            wire.assert_idle();
        };

        let reconnected = wire.jump();
        let socket = wire.receive_read("files/content?path=b.rs");
        wire.client.gate().advance_connection_cycle();
        let body = json!({"path":"b.rs","content":"one\n"});
        respond(socket, "200 OK", &body.to_string());
        assert_unsent(reconnected);

        let reconnected = wire.jump();
        wire.answer_target("one\n");
        wire.answer_file();
        let socket = wire.receive_read("files");
        wire.client.gate().advance_connection_cycle();
        respond(
            socket,
            "200 OK",
            &Wire::source_files("/project").to_string(),
        );
        assert_unsent(reconnected);

        let moved = wire.jump();
        wire.answer_target("one\n");
        wire.answer_source("other");
        assert_unsent(moved);

        let rerooted = wire.jump();
        wire.answer_target("one\n");
        wire.answer_file();
        wire.answer("files", &Wire::source_files("/other"));
        assert_unsent(rerooted);
    }

    #[test]
    fn code_analysis_drops_reply_after_edit_and_move() {
        let sent = target("a", 0, 0);
        for current in [target("b", 0, 0), target("a", 1, 0), target("b", 1, 2)] {
            let mut state = Analysis::default();
            let serial = state.begin();
            state.complete(serial, &sent, Some(&current), Some(Ok(report(7, 1, 1))));
            assert!(!state.pending && state.outcome.is_none());
        }
        let mut state = Analysis::default();
        let lost = state.begin();
        state.complete(lost, &sent, Some(&sent), None);
        assert!(matches!(state.outcome, Some(Err(INTERRUPTED))));
        let stale = state.begin();
        let fresh = state.begin();
        state.complete(stale, &sent, Some(&sent), Some(Ok(report(7, 1, 1))));
        assert!(state.pending && state.outcome.is_none());
        state.complete(fresh, &sent, Some(&sent), Some(Ok(report(7, 1, 1))));
        assert!(!state.pending && state.outcome.is_some());
    }

    #[test]
    fn code_analysis_filters_locations_before_count_and_limit() {
        let entry = |path: &str, line: u32, byte: u32, encoding: &str| -> Value {
            json!({"path":path,
                "range":{"startLine":line,"startCharacter":byte,"encoding":encoding}})
        };
        let mut locations = vec![
            entry("external.rs", 0, 0, "utf-8"),
            entry("a.rs", 0, 0, "utf-16"),
            entry("a.rs", 0, 5, "utf-8"),
            entry("a.rs", 9, 0, "utf-8"),
        ];
        locations.extend(vec![entry("a.rs", 0, 7, "utf-8"); MAX_ROWS + 1]);
        let mut reply = report(7, 1, 1).reply;
        reply.locations = serde_json::from_value(Value::Array(locations)).unwrap();
        let source = file("a.rs", "가😀x\n");
        let sources = HashMap::from([("a.rs".to_owned(), source.clone())]);
        let mut drafts = Drafts::default();
        let (sent, proofs) = (target("", 0, 0), Proofs::new());
        let (total, rows) = locate(&reply, &sources, &drafts, &sent, true, &proofs);
        assert_eq!((total, rows.len()), (MAX_ROWS + 1, MAX_ROWS));
        assert_eq!((rows[0].byte, rows[0].column), (7, 3));
        assert_eq!(rows[0].proof, Ok(held("", None)));
        let (_, rows) = locate(&reply, &sources, &drafts, &sent, false, &proofs);
        assert_eq!((&rows[0].proof, rows[0].column), (&Err(UNPROVEN), 0));
        drafts.set(&source, 0, "");
        let (total, _) = locate(&reply, &sources, &drafts, &sent, true, &proofs);
        assert_eq!(total, 0);
    }

    #[test]
    fn code_analysis_cancelled_request_still_blocks_and_settles_its_document() {
        let wire = Wire::new();
        let source = file("a.rs", "c");
        let proof = || {
            target_proof(
                &wire.ledger.proofs("/project", 1),
                7,
                &source,
                &Drafts::default(),
            )
        };
        wire.diagnose("c", 3);
        assert_eq!(proof(), Ok(held("c", Some((7, 3)))));

        let cancelled = wire.ask("b", Operation::Diagnostics);
        let socket = wire.receive("b");
        cancelled.abort();
        assert_eq!(proof(), Err(UNPROVEN));
        let back = wire.ask("c", Operation::Diagnostics);
        wire.assert_idle();
        assert_eq!(proof(), Err(UNPROVEN));
        respond(socket, "200 OK", &reply(7, 4, 4).to_string());
        let socket = wire.receive("c");
        assert_eq!(proof(), Err(UNPROVEN));
        respond(socket, "200 OK", &reply(7, 5, 5).to_string());
        assert!(wire.trusted(back));
        assert_eq!(proof(), Ok(held("c", Some((7, 5)))));

        let cancelled = wire.ask("b", Operation::Diagnostics);
        let socket = wire.receive("b");
        cancelled.abort();
        respond(socket, "200 OK", &reply(7, 6, 6).to_string());
        wire.wait_idle();
        assert_eq!(wire.held(), Some((6, fingerprint("b"))));
        assert_eq!(proof(), Err(MISMATCH));
        wire.diagnose("c", 7);
        assert_eq!(proof(), Ok(held("c", Some((7, 7)))));
    }

    #[test]
    fn code_analysis_cancelled_waiter_is_never_sent() {
        let wire = Wire::new();
        let first = wire.ask("c", Operation::Diagnostics);
        let socket = wire.receive("c");
        let waiter = wire.ask("b", Operation::Diagnostics);
        wire.assert_idle();
        waiter.abort();
        assert!(wire.runtime.block_on(waiter).unwrap_err().is_cancelled());
        respond(socket, "200 OK", &reply(7, 1, 1).to_string());
        assert!(wire.trusted(first));
        wire.assert_idle();
        assert_eq!(wire.held(), Some((1, fingerprint("c"))));
    }

    #[test]
    fn code_analysis_ambiguous_failures_drop_proof_until_diagnosed_again() {
        let wire = Wire::new();
        let mut version = 3;
        wire.diagnose("c", version);
        for failure in [
            Some(("500 Internal Server Error", "{}".to_owned())),
            Some(("200 OK", "{".to_owned())),
            Some(("200 OK", reply(0, 9, 9).to_string())),
            Some(("200 OK", reply(7, 1, 1).to_string())),
            None,
        ] {
            let asked = wire.ask("b", Operation::Diagnostics);
            let socket = wire.receive("b");
            match &failure {
                Some((status, body)) => respond(socket, status, body),
                None => drop(socket),
            }
            assert!(!wire.trusted(asked), "{failure:?}");
            assert_eq!(wire.held(), None, "{failure:?}");

            let asked = wire.ask("c", Operation::Definition);
            let mut definition = reply(7, 1, 1);
            definition["operation"] = json!("definition");
            respond(wire.receive("c"), "200 OK", &definition.to_string());
            assert!(!wire.trusted(asked), "{failure:?}");
            assert_eq!(wire.held(), None, "{failure:?}");

            version += 2;
            wire.diagnose("c", version);
        }
    }

    #[test]
    fn code_analysis_refuses_positions_for_text_the_server_does_not_hold() {
        let source = file("b.rs", "one\n");
        let moved = file("b.rs", "new\none\n");
        let mut drafts = Drafts::default();
        let holds =
            |pid: u32, text: &str| Proofs::from([("b.rs".to_owned(), revision(pid, 2, text))]);
        let proof = |proofs: &Proofs, file: &SessionFileContentResponse, drafts: &Drafts| {
            target_proof(proofs, 7, file, drafts)
        };
        let (original, edited) = (holds(7, "one\n"), holds(7, "ONE\n"));
        assert_eq!(proof(&Proofs::new(), &source, &drafts), Err(UNPROVEN));
        assert_eq!(
            proof(&original, &source, &drafts),
            Ok(held("one\n", Some((7, 2))))
        );
        assert_eq!(proof(&original, &moved, &drafts), Err(MISMATCH));
        let restarted = holds(6, "one\n");
        assert_eq!(proof(&restarted, &source, &drafts), Err(UNPROVEN));
        drafts.set(&source, 0, "ONE");
        assert_eq!(proof(&original, &source, &drafts), Err(MISMATCH));
        assert_eq!(
            proof(&edited, &source, &drafts),
            Ok(held("ONE\n", Some((7, 2))))
        );
        drafts.unset(&source, 0);
        assert_eq!(proof(&edited, &source, &drafts), Err(MISMATCH));
    }

    #[test]
    fn code_analysis_proofs_stay_within_their_project_and_connection() {
        let mut state = Analysis::default();
        let slot = state.ledger.slot("/project", "a.rs");
        assert!(settle(
            &mut slot.try_lock().unwrap(),
            &target("a", 0, 0),
            state.epoch,
            reply(7, 1, 1)
        ));
        assert_eq!(state.ledger.proofs("/project", state.epoch).len(), 1);
        assert!(state.ledger.proofs("/other", state.epoch).is_empty());
        state.forget_proofs();
        assert!(state.ledger.proofs("/project", state.epoch).is_empty());
        assert!(Arc::ptr_eq(&slot, &state.ledger.slot("/project", "a.rs")));
    }

    #[test]
    fn code_analysis_rows_carry_target_proof_or_reason() {
        let mut reply = report(7, 1, 1).reply;
        reply.locations = serde_json::from_value(json!([
            {"path":"b.rs","range":{"startLine":0,"startCharacter":2,"encoding":"utf-8"}}
        ]))
        .unwrap();
        let sources = HashMap::from([("b.rs".to_owned(), file("b.rs", "one\n"))]);
        let sent = target("a", 0, 0);
        for (entry, proof, column) in [
            (None, Err(UNPROVEN), 0),
            (Some(revision(6, 4, "one\n")), Err(UNPROVEN), 0),
            (Some(revision(7, 4, "old\n")), Err(MISMATCH), 0),
            (
                Some(revision(7, 4, "one\n")),
                Ok(held("one\n", Some((7, 4)))),
                3,
            ),
        ] {
            let proofs: Proofs = entry
                .map(|last| ("b.rs".to_owned(), last))
                .into_iter()
                .collect();
            let drafts = Drafts::default();
            let (total, rows) = locate(&reply, &sources, &drafts, &sent, true, &proofs);
            assert_eq!(total, 1);
            assert_eq!((&rows[0].proof, rows[0].column), (&proof, column));
        }
    }
}
