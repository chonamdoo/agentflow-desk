use super::{DiffPane, FileFilterHook, InspectorTab};
use crate::composer::ComposerBuffer;
use crate::theme::{ThemePalette, dim, primary_action_style, radius, space, type_scale};
use crate::ui_components::nara::NaraDisplayLang;
use desk_protocol::lsp::{
    ApprovalOrigin, HeldDocument, InstallActionRequest, InstallActionResponse,
    InstallPreviewResponse, InstallState, LSP_ACTION_APPROVE, LSP_ACTION_CANCEL,
    LSP_ACTION_CONTINUE_WITHOUT, LSP_ACTION_DEFER, LspInstallMode, LspUnavailableCode, Operation,
    ReadQuery, ReadResult, ServerStatus, language_for,
};
use desk_protocol::types::SessionFileContentResponse;
use desk_protocol::{DeskClient, DeskError};
use desk_ui_kit::lang_format;
use gpui::{
    ClipboardItem, Context, FontWeight, InteractiveElement, ParentElement, ScrollStrategy, Styled,
    Window, div, prelude::*, px, rgb, rgba,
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
type Outcome = Result<Report, AnalysisFailure>;

#[derive(Debug)]
enum AnalysisFailure {
    Text(&'static str),
    Unavailable {
        message: &'static str,
        root: String,
        path: String,
        status: Box<ServerStatus>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum InstallApprovalPhase {
    Idle,
    Loading,
    Installed,
    Denied,
    Deferred,
    Error,
}

#[derive(Clone, Debug)]
pub(super) struct InstallApprovalState {
    pub(super) root: String,
    pub(super) path: String,
    pub(super) status: ServerStatus,
    pub(super) proposal: Option<InstallPreviewResponse>,
    pub(super) phase: InstallApprovalPhase,
    pub(super) message: Option<String>,
    pub(super) dismissed: bool,
    serial: u64,
    in_flight_action: Option<&'static str>,
    task: Option<tokio::task::AbortHandle>,
}

impl InstallApprovalState {
    fn new(root: String, path: String, status: ServerStatus) -> Self {
        Self {
            root,
            path,
            status,
            proposal: None,
            phase: InstallApprovalPhase::Idle,
            message: None,
            dismissed: false,
            serial: 0,
            in_flight_action: None,
            task: None,
        }
    }

    pub(super) fn set_proposal(
        &mut self,
        proposal: InstallPreviewResponse,
    ) -> Result<(), &'static str> {
        if proposal.proposal.root.trim().is_empty()
            || proposal.proposal.language != self.status.language
        {
            return Err("설치 제안이 현재 프로젝트나 언어와 일치하지 않습니다.");
        }
        self.proposal = Some(proposal);
        self.status.install_state = InstallState::PendingApproval;
        self.phase = InstallApprovalPhase::Idle;
        self.message = None;
        self.dismissed = false;
        Ok(())
    }

    fn detach_in_flight(&mut self) {
        self.task = None;
        self.in_flight_action = None;
        self.serial = self.serial.wrapping_add(1);
    }

    fn cancel_in_flight(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
        self.in_flight_action = None;
        self.serial = self.serial.wrapping_add(1);
        if self.phase == InstallApprovalPhase::Loading {
            self.phase = InstallApprovalPhase::Idle;
        }
    }

    fn begin_action(&mut self, action: Option<&'static str>) -> u64 {
        self.cancel_in_flight();
        self.phase = InstallApprovalPhase::Loading;
        self.in_flight_action = action;
        self.message = None;
        self.serial
    }

    fn can_approve(&self) -> bool {
        self.phase != InstallApprovalPhase::Loading
            && self.proposal.is_some()
            && !matches!(
                self.status.install_state,
                InstallState::Installing | InstallState::Installed
            )
    }

    fn can_deny(&self) -> bool {
        self.phase != InstallApprovalPhase::Loading && self.proposal.is_some()
    }

    fn apply_action_result(
        &mut self,
        serial: u64,
        action: &str,
        result: Result<InstallActionResponse, DeskError>,
    ) -> bool {
        if self.phase != InstallApprovalPhase::Loading || self.serial != serial {
            return false;
        }
        self.task = None;
        self.in_flight_action = None;
        match result {
            Ok(resp) if action == LSP_ACTION_APPROVE => {
                if let Some(outcome) = resp.outcome {
                    self.status.install_state = outcome.state;
                    if outcome.state == InstallState::Installed {
                        self.status.installed = true;
                        self.status.compatibility = "compatible".to_owned();
                        self.status.last_install_error = None;
                        self.proposal = None;
                        self.phase = InstallApprovalPhase::Installed;
                        self.message =
                            Some("설치를 마쳤습니다. 다시 진단할 수 있습니다.".to_owned());
                    } else {
                        self.phase = InstallApprovalPhase::Idle;
                    }
                } else {
                    self.phase = InstallApprovalPhase::Error;
                    self.message =
                        Some("설치 결과를 확인하지 못했습니다. 다시 확인해 주세요.".to_owned());
                }
            }
            Ok(resp) if action == LSP_ACTION_CANCEL => {
                self.status.install_state = resp.state.unwrap_or(InstallState::Cancelled);
                self.proposal = None;
                self.phase = InstallApprovalPhase::Denied;
                self.message =
                    Some("설치를 취소했습니다. 설치 없이 편집을 계속할 수 있습니다.".to_owned());
            }
            Ok(resp) if action == LSP_ACTION_CONTINUE_WITHOUT => {
                self.status.install_state = resp.state.unwrap_or(InstallState::NotInstalled);
                self.proposal = None;
                self.phase = InstallApprovalPhase::Deferred;
                self.dismissed = true;
            }
            Ok(_) if action == LSP_ACTION_DEFER => {
                self.phase = InstallApprovalPhase::Deferred;
                self.dismissed = true;
            }
            Ok(_) => {
                self.phase = InstallApprovalPhase::Idle;
            }
            Err(error) => {
                if is_dead_proposal_error(&error) {
                    self.proposal = None;
                    if self.status.install_state == InstallState::PendingApproval {
                        self.status.install_state = InstallState::NotInstalled;
                    }
                }
                let text = install_failure_message(&error);
                self.status.last_install_error = Some(text.to_owned());
                self.phase = InstallApprovalPhase::Error;
                self.message = Some(text.to_owned());
            }
        }
        true
    }

    fn apply_rediscover_result(
        &mut self,
        serial: u64,
        result: Result<(bool, ServerStatus), DeskError>,
    ) -> bool {
        if self.phase != InstallApprovalPhase::Loading || self.serial != serial {
            return false;
        }
        self.task = None;
        self.in_flight_action = None;
        match result {
            Ok((enabled, status)) => {
                let ready = enabled && status.availability().query_available;
                let pending = status.pending_proposal.clone();
                let msg = if !enabled {
                    "코드 분석이 꺼져 있습니다.".to_owned()
                } else if ready {
                    "언어 서버를 찾았습니다. 이제 코드 분석을 사용할 수 있습니다.".to_owned()
                } else {
                    unavailable_message(&status).to_owned()
                };
                self.status = status;
                if ready {
                    self.proposal = None;
                    self.phase = InstallApprovalPhase::Installed;
                    self.message = Some(msg);
                } else if let Some(proposal) = pending
                    && self.set_proposal(proposal).is_ok()
                {
                    self.message = None;
                } else {
                    self.proposal = None;
                    self.phase = InstallApprovalPhase::Idle;
                    self.message = Some(msg);
                }
            }
            Err(error) => {
                let text = install_failure_message(&error);
                self.phase = InstallApprovalPhase::Error;
                self.message = Some(text.to_owned());
            }
        }
        true
    }
}

fn error_code_of(error: &DeskError) -> Option<String> {
    let DeskError::HttpStatus { message, .. } = error else {
        return None;
    };
    serde_json::from_str::<serde_json::Value>(message)
        .ok()
        .and_then(|body| {
            body.pointer("/error/code")
                .and_then(|c| c.as_str())
                .map(str::to_owned)
        })
}

fn is_dead_proposal_error(error: &DeskError) -> bool {
    matches!(
        error_code_of(error).as_deref(),
        Some(
            "install_intent_expired_or_used"
                | "lsp_approval_expired_or_consumed"
                | "install_intent_not_found"
                | "install_intent_hash_mismatch"
                | "lsp_replay_read_only"
                | "lsp_untrusted_surface_issuer"
                | "install_binding_mismatch"
                | "lsp_approval_binding_mismatch"
                | "download_failed"
                | "download_transport_unavailable"
                | "network_download_not_configured"
                | "manual_install_required"
                | "install_cancelled"
                | "install_artifact_missing"
        )
    )
}

fn install_failure_message(error: &DeskError) -> &'static str {
    if let Some(code) = error_code_of(error) {
        match code.as_str() {
            "owner_approval_required" => {
                return "데스크톱 소유자가 직접 승인한 경우에만 설치할 수 있습니다.";
            }
            "lsp_untrusted_surface_issuer" | "lsp_replay_read_only" => {
                return "신뢰할 수 없거나 만료된 설치 카드입니다. 다시 확인해 주세요.";
            }
            "install_intent_expired_or_used" | "lsp_approval_expired_or_consumed" => {
                return "승인 제안이 만료되었거나 이미 사용됐습니다. 다시 확인해 주세요.";
            }
            "install_intent_not_found" => {
                return "승인 제안을 찾을 수 없습니다. 다시 확인해 주세요.";
            }
            "install_intent_hash_mismatch" => {
                return "승인 제안 내용이 바뀌었습니다. 다시 확인해 주세요.";
            }
            "install_binding_mismatch" | "lsp_approval_binding_mismatch" => {
                return "프로젝트나 설정이 바뀌어 이 제안을 사용할 수 없습니다.";
            }
            "install_already_in_progress" => {
                return "이미 설치가 진행 중입니다. 잠시 후 다시 확인해 주세요.";
            }
            "manual_install_required" => {
                return "이 도구는 안내된 명령으로 직접 설치해야 합니다.";
            }
            "download_failed" => {
                return "도구를 내려받지 못했습니다. 네트워크 상태를 확인하고 다시 시도하세요.";
            }
            "download_transport_unavailable" => {
                return "다운로드 연결을 사용할 수 없습니다. 네트워크나 설정을 확인한 뒤 다시 시도하세요.";
            }
            "install_cancelled" => {
                return "설치를 취소했습니다. 설치 없이 편집을 계속할 수 있습니다.";
            }
            "install_artifact_missing" => {
                return "내려받은 설치 파일을 찾지 못했습니다. 다시 확인해 주세요.";
            }
            "network_download_not_configured" => {
                return "직접 내려받기가 설정되어 있지 않습니다. 안내된 명령으로 직접 설치하세요.";
            }
            _ => {}
        }
    }
    match error {
        DeskError::SessionRevoked
        | DeskError::HttpStatus {
            status: 401 | 403, ..
        } => "이 기기에서는 코드 분석 도구를 설치할 권한이 없습니다.",
        DeskError::HttpStatus { status: 409, .. } => {
            "설치 요청이 현재 상태와 맞지 않습니다. 다시 확인해 주세요."
        }
        DeskError::HttpStatus { status: 501, .. } => {
            "이 운영체제에서는 해당 언어 서버 설치를 지원하지 않습니다."
        }
        DeskError::HttpStatus { status: 503, .. } => {
            "지금은 언어 서버를 설치할 수 없습니다. 잠시 후 다시 시도하세요."
        }
        _ => "요청을 처리하지 못했습니다. 잠시 후 다시 시도하세요.",
    }
}

fn unavailable_code_text(code: LspUnavailableCode, required_runtime: Option<&str>) -> &'static str {
    match code {
        LspUnavailableCode::UnsupportedPlatform => {
            "이 운영체제에서는 해당 언어 서버를 지원하지 않습니다."
        }
        LspUnavailableCode::ClassBOff => "전역 안전 스위치로 코드 분석이 꺼져 있습니다.",
        LspUnavailableCode::LspOff => "서버 설정으로 코드 분석이 꺼져 있습니다.",
        LspUnavailableCode::Disabled => "설정에서 코드 분석이 꺼져 있습니다.",
        LspUnavailableCode::MissingRuntime => match required_runtime {
            Some(_) => "필요한 실행 환경이 설치되어 있지 않습니다.",
            None => "필수 실행 환경이 설치되어 있지 않습니다.",
        },
        LspUnavailableCode::NotInstalled => "언어 서버가 아직 설치되어 있지 않습니다.",
        LspUnavailableCode::Incompatible => "설치된 언어 서버 버전이 호환되지 않습니다.",
        LspUnavailableCode::NetworkDownloadNotConfigured => {
            "직접 내려받기가 꺼져 있어 직접 설치가 필요합니다."
        }
    }
}

fn format_bytes(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = 1024 * 1024;
    if bytes >= MB {
        format!("{:.1} MB", bytes as f64 / MB as f64)
    } else if bytes >= KB {
        format!("{:.1} KB", bytes as f64 / KB as f64)
    } else {
        format!("{bytes} B")
    }
}

fn short_sha256(sha: &str) -> String {
    if sha.len() > 20 {
        format!("{}…{}", &sha[..12], &sha[sha.len() - 8..])
    } else {
        sha.to_owned()
    }
}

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
    install_gen: u64,
    pub(super) install_approval: Option<InstallApprovalState>,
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

    pub(super) fn clear_install_approval(&mut self) {
        self.install_gen = self.install_gen.wrapping_add(1);
        if let Some(mut state) = self.install_approval.take() {
            if state.phase == InstallApprovalPhase::Loading
                && state.in_flight_action == Some(LSP_ACTION_APPROVE)
            {
                state.detach_in_flight();
            } else {
                state.cancel_in_flight();
            }
        }
    }

    pub(super) fn reject_line_break(&mut self) {
        self.fail(LINE_BREAK);
    }

    fn fail(&mut self, message: &'static str) {
        self.invalidate();
        self.outcome = Some(Err(AnalysisFailure::Text(message)));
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
            match outcome {
                Some(Err(AnalysisFailure::Unavailable {
                    message,
                    root,
                    path,
                    status,
                })) => {
                    let active_install = self.install_approval.as_ref().is_some_and(|s| {
                        (s.phase == InstallApprovalPhase::Loading
                            || s.status.install_state == InstallState::Installing)
                            && s.in_flight_action.is_some()
                    });
                    if active_install {
                        self.outcome = Some(Err(AnalysisFailure::Text(message)));
                        return;
                    }
                    let server_pending = status.pending_proposal.clone();
                    let mut next = InstallApprovalState::new(root, path, *status);
                    if let Some(proposal) = server_pending {
                        let _ = next.set_proposal(proposal);
                    }
                    self.clear_install_approval();
                    self.install_approval = Some(next);
                    self.outcome = Some(Err(AnalysisFailure::Text(message)));
                }
                Some(other) => {
                    if other.is_ok() {
                        self.clear_install_approval();
                    }
                    self.outcome = Some(other);
                }
                None => self.outcome = Some(Err(AnalysisFailure::Text(INTERRUPTED))),
            }
        }
    }

    fn forget_proofs(&mut self) {
        self.invalidate();
        self.clear_install_approval();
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

fn analysis_copy(lang: NaraDisplayLang, message: &str) -> &str {
    if lang == NaraDisplayLang::Ko {
        return message;
    }
    match message {
        LINE_BREAK => {
            "This line contains a line break. Remove it or discard the change, then try again."
        }
        CHANGED => "The project or file changed. Open the file again.",
        INTERRUPTED => "The analysis was interrupted. Try again.",
        UNCONFIRMED => "The diagnostics for this preview can't be confirmed. Try again.",
        MISMATCH => {
            "The preview differs from what the server analyzed, so it can't be opened. Open that file and analyze it again."
        }
        UNPROVEN => {
            "What the server analyzed is unknown, so it can't be opened. Open that file and run diagnostics."
        }
        UNVERIFIABLE => {
            "The server's current text can't be confirmed, so it can't be opened. Open it from the file list."
        }
        NO_SERVER => "There is no language server. You can keep editing without installing it.",
        "설치 제안이 현재 프로젝트나 언어와 일치하지 않습니다." => {
            "The install proposal doesn't match the current project or language."
        }
        "설치를 마쳤습니다. 다시 진단할 수 있습니다." => {
            "Installed. You can run diagnostics again."
        }
        "설치 결과를 확인하지 못했습니다. 다시 확인해 주세요." => {
            "Couldn't confirm the install result. Check again."
        }
        "설치를 취소했습니다. 설치 없이 편집을 계속할 수 있습니다." => {
            "The install was canceled. You can keep editing without it."
        }
        "코드 분석이 꺼져 있습니다." => "Code analysis is off.",
        "언어 서버를 찾았습니다. 이제 코드 분석을 사용할 수 있습니다." => {
            "The language server was found. Code analysis is ready to use."
        }
        "데스크톱 소유자가 직접 승인한 경우에만 설치할 수 있습니다." => {
            "It can be installed only when the desktop owner approves it."
        }
        "신뢰할 수 없거나 만료된 설치 카드입니다. 다시 확인해 주세요." => {
            "This install card is untrusted or expired. Check again."
        }
        "승인 제안이 만료되었거나 이미 사용됐습니다. 다시 확인해 주세요." => {
            "The approval proposal expired or was already used. Check again."
        }
        "승인 제안을 찾을 수 없습니다. 다시 확인해 주세요." => {
            "The approval proposal was not found. Check again."
        }
        "승인 제안 내용이 바뀌었습니다. 다시 확인해 주세요." => {
            "The approval proposal changed. Check again."
        }
        "프로젝트나 설정이 바뀌어 이 제안을 사용할 수 없습니다." => {
            "The project or settings changed, so this proposal can't be used."
        }
        "이미 설치가 진행 중입니다. 잠시 후 다시 확인해 주세요." => {
            "An install is already in progress. Check again shortly."
        }
        "이 도구는 안내된 명령으로 직접 설치해야 합니다." => {
            "Install this tool yourself with the command shown."
        }
        "도구를 내려받지 못했습니다. 네트워크 상태를 확인하고 다시 시도하세요." => {
            "The tool could not be downloaded. Check the network and try again."
        }
        "다운로드 연결을 사용할 수 없습니다. 네트워크나 설정을 확인한 뒤 다시 시도하세요." => {
            "The download connection isn't available. Check the network or settings and try again."
        }
        "내려받은 설치 파일을 찾지 못했습니다. 다시 확인해 주세요." => {
            "The downloaded installer was not found. Check again."
        }
        "직접 내려받기가 설정되어 있지 않습니다. 안내된 명령으로 직접 설치하세요." => {
            "Direct download isn't set up. Install it yourself with the command shown."
        }
        "이 기기에서는 코드 분석 도구를 설치할 권한이 없습니다." => {
            "This device isn't allowed to install code analysis tools."
        }
        "설치 요청이 현재 상태와 맞지 않습니다. 다시 확인해 주세요." => {
            "The install request doesn't match the current state. Check again."
        }
        "이 운영체제에서는 해당 언어 서버 설치를 지원하지 않습니다." => {
            "Installing this language server isn't supported on this operating system."
        }
        "지금은 언어 서버를 설치할 수 없습니다. 잠시 후 다시 시도하세요." => {
            "The language server can't be installed right now. Try again shortly."
        }
        "요청을 처리하지 못했습니다. 잠시 후 다시 시도하세요." => {
            "The request could not be processed. Try again shortly."
        }
        "이 운영체제에서는 해당 언어 서버를 지원하지 않습니다." => {
            "This language server isn't supported on this operating system."
        }
        "전역 안전 스위치로 코드 분석이 꺼져 있습니다." => {
            "Code analysis is off because of the global safety switch."
        }
        "서버 설정으로 코드 분석이 꺼져 있습니다." => {
            "Code analysis is off in the server settings."
        }
        "설정에서 코드 분석이 꺼져 있습니다." => "Code analysis is off in Settings.",
        "필요한 실행 환경이 설치되어 있지 않습니다." => {
            "The required runtime isn't installed."
        }
        "필수 실행 환경이 설치되어 있지 않습니다." => {
            "A required runtime isn't installed."
        }
        "언어 서버가 아직 설치되어 있지 않습니다." => {
            "The language server isn't installed yet."
        }
        "설치된 언어 서버 버전이 호환되지 않습니다." => {
            "The installed language server version isn't compatible."
        }
        "직접 내려받기가 꺼져 있어 직접 설치가 필요합니다." => {
            "Direct download is off, so you need to install it yourself."
        }
        "이 기기에서는 코드를 분석할 권한이 없습니다." => {
            "This device isn't allowed to analyze code."
        }
        "언어 서버를 지금 사용할 수 없습니다." => {
            "The language server isn't available right now."
        }
        "분석할 수 없습니다. 파일을 다시 열고 시도하세요." => {
            "The file can't be analyzed. Open it again and retry."
        }
        "설치 승인을 기다리고 있습니다. 편집을 계속할 수 있습니다." => {
            "Waiting for install approval. You can keep editing."
        }
        "언어 서버를 설치하고 있습니다. 잠시 후 다시 시도하세요." => {
            "The language server is being installed. Try again shortly."
        }
        "언어 서버를 실행할 수 없습니다. 설치 상태를 확인하세요." => {
            "The language server can't run. Check the installation."
        }
        "설치에 실패했습니다. 설치 없이 편집을 계속할 수 있습니다." => {
            "The install failed. You can keep editing without it."
        }
        "설치 명령을 복사했습니다." => "Install command copied.",
        other => other,
    }
}

fn is_install_notice_headline(message: &str) -> bool {
    matches!(
        message,
        NO_SERVER
            | "설치 승인을 기다리고 있습니다. 편집을 계속할 수 있습니다."
            | "언어 서버를 설치하고 있습니다. 잠시 후 다시 시도하세요."
            | "설치를 취소했습니다. 설치 없이 편집을 계속할 수 있습니다."
            | "언어 서버를 실행할 수 없습니다. 설치 상태를 확인하세요."
            | "설치에 실패했습니다. 설치 없이 편집을 계속할 수 있습니다."
    )
}

fn unavailable_message(status: &ServerStatus) -> &'static str {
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
    matches!(
        error_code_of(error).as_deref(),
        Some("lsp_not_installed" | "lsp_incompatible")
    )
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
        self.check_file(client)
            .await
            .map_err(AnalysisFailure::Text)?;
        let paths = self
            .project_files(client)
            .await
            .map_err(AnalysisFailure::Text)?;
        self.check_binding(client)
            .await
            .map_err(AnalysisFailure::Text)?;
        let proofs = self.ledger.proofs(&self.target.root, self.epoch);
        let (trusted, result) = send_lsp_query(
            client,
            doc,
            self.target.clone(),
            self.preview.clone(),
            self.epoch,
            self.cycle,
        )
        .await
        .map_err(AnalysisFailure::Text)?;
        let reply = match result {
            Ok(reply) => reply,
            Err(error) if missing_server(&error) => {
                let (_, status) = client
                    .lsp_status_for_root(&self.target.root, &self.target.path)
                    .await
                    .map_err(|err| AnalysisFailure::Text(failure(err)))?;
                return Err(AnalysisFailure::Unavailable {
                    message: unavailable_message(&status),
                    root: self.target.root.clone(),
                    path: self.target.path.clone(),
                    status: Box::new(status),
                });
            }
            Err(error) => return Err(AnalysisFailure::Text(failure(error))),
        };
        if self.target.operation == Operation::Diagnostics && reply.supported && !trusted {
            return Err(AnalysisFailure::Text(UNCONFIRMED));
        }
        let sources = self.sources(client, result_paths(&reply, &paths)).await;
        self.check_file(client)
            .await
            .map_err(AnalysisFailure::Text)?;
        self.check_binding(client)
            .await
            .map_err(AnalysisFailure::Text)?;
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
        self.analysis.clear_install_approval();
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

    fn dispatch_install_action(&mut self, action: &'static str, cx: &mut Context<Self>) {
        self.sync_analysis_connection();
        if self.session_read_only {
            return;
        }
        let (Some(runtime), Some(client)) =
            (self.live_runtime.clone(), self.workbench_client.clone())
        else {
            return;
        };
        let cycle = client.gate().connection_cycle();
        if !connected(&client, cycle) {
            return;
        }
        let install_gen = self.analysis.install_gen;
        let Some(state) = self.analysis.install_approval.as_mut() else {
            return;
        };
        let Some(proposal) = state.proposal.clone() else {
            return;
        };
        if (action == LSP_ACTION_APPROVE && !state.can_approve())
            || (action == LSP_ACTION_CANCEL && !state.can_deny())
            || ((action == LSP_ACTION_DEFER || action == LSP_ACTION_CONTINUE_WITHOUT)
                && state.phase == InstallApprovalPhase::Loading)
        {
            return;
        }
        let expected_path = state.path.clone();
        let request = InstallActionRequest {
            action: action.to_owned(),
            surface_id: proposal.proposal_card.surface_id,
            approval_id: Some(proposal.proposal.approval_id),
            intent_hash: (action == LSP_ACTION_APPROVE).then_some(proposal.proposal.intent_hash),
            language: Some(proposal.proposal.language),
            origin: (action == LSP_ACTION_APPROVE).then_some(ApprovalOrigin::Owner),
        };
        let serial = state.begin_action(Some(action));
        let task = runtime.spawn(async move {
            if !connected(&client, cycle) {
                return Err(DeskError::SessionRevoked);
            }
            client.perform_lsp_install_action(&request).await
        });
        state.task = Some(task.abort_handle());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = task
                .await
                .unwrap_or_else(|_| Err(DeskError::Protocol(INTERRUPTED.to_owned())));
            let _ = this.update(cx, |pane, cx| {
                pane.sync_analysis_connection();
                if pane.analysis.install_gen != install_gen
                    || pane.selected_file_path.as_deref() != Some(expected_path.as_str())
                {
                    return;
                }
                if let Some(state) = pane.analysis.install_approval.as_mut() {
                    let applied = state.apply_action_result(serial, action, result);
                    if applied && state.phase == InstallApprovalPhase::Installed {
                        pane.analysis.outcome = None;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn recheck_lsp_status(&mut self, cx: &mut Context<Self>) {
        self.sync_analysis_connection();
        let (Some(runtime), Some(client)) =
            (self.live_runtime.clone(), self.workbench_client.clone())
        else {
            return;
        };
        let cycle = client.gate().connection_cycle();
        if !connected(&client, cycle) {
            return;
        }
        let install_gen = self.analysis.install_gen;
        let Some(state) = self.analysis.install_approval.as_mut() else {
            return;
        };
        if state.phase == InstallApprovalPhase::Loading {
            return;
        }
        let root = state.root.clone();
        let path = state.path.clone();
        let expected_path = path.clone();
        let serial = state.begin_action(None);
        let task = runtime.spawn(async move {
            if !connected(&client, cycle) {
                return Err(DeskError::SessionRevoked);
            }
            client.rediscover_lsp(&root, &path).await
        });
        state.task = Some(task.abort_handle());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = task
                .await
                .unwrap_or_else(|_| Err(DeskError::Protocol(INTERRUPTED.to_owned())));
            let _ = this.update(cx, |pane, cx| {
                pane.sync_analysis_connection();
                if pane.analysis.install_gen != install_gen
                    || pane.selected_file_path.as_deref() != Some(expected_path.as_str())
                {
                    return;
                }
                if let Some(state) = pane.analysis.install_approval.as_mut() {
                    let applied = state.apply_rediscover_result(serial, result);
                    if applied && state.phase == InstallApprovalPhase::Installed {
                        pane.analysis.outcome = None;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn render_install_approval_card(
        &self,
        state: &InstallApprovalState,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let lang = self.display_lang;
        let availability = state.status.availability();
        let install_mode = availability.install_mode;
        let server_name = state.status.display_name().to_owned();
        let (badge_label, badge_color) = match state.phase {
            InstallApprovalPhase::Loading => (lang.text("처리 중…", "Working…"), palette.running),
            InstallApprovalPhase::Installed => (lang.text("설치 완료", "Installed"), palette.done),
            InstallApprovalPhase::Denied => {
                (lang.text("설치 취소됨", "Install canceled"), palette.fg3)
            }
            InstallApprovalPhase::Deferred => {
                (lang.text("나중에 확인", "Check later"), palette.fg3)
            }
            InstallApprovalPhase::Error => (lang.text("오류", "Error"), palette.failed),
            InstallApprovalPhase::Idle => match install_mode {
                LspInstallMode::Unsupported => {
                    (lang.text("지원 안 함", "Not supported"), palette.fg3)
                }
                LspInstallMode::Disabled => (lang.text("비활성화됨", "Turned off"), palette.fg3),
                _ => match state.status.install_state {
                    InstallState::PendingApproval => (
                        lang.text("승인 대기", "Waiting for approval"),
                        palette.needs,
                    ),
                    InstallState::Installing => {
                        (lang.text("설치 중…", "Installing…"), palette.running)
                    }
                    InstallState::Cancelled => {
                        (lang.text("설치 취소됨", "Install canceled"), palette.fg3)
                    }
                    InstallState::Installed => (lang.text("설치 완료", "Installed"), palette.done),
                    InstallState::NotInstalled => {
                        (lang.text("설치 필요", "Install needed"), palette.needs)
                    }
                },
            },
        };
        let guide_reason = state
            .status
            .manual_guide
            .as_ref()
            .map(|g| g.reason.trim())
            .filter(|r| !r.is_empty());
        let code_reason = availability.unavailable_code.map(|code| {
            analysis_copy(
                lang,
                unavailable_code_text(code, state.status.required_runtime.as_deref()),
            )
        });
        let reason_text = if let Some(err) = state
            .status
            .last_install_error
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| analysis_copy(lang, s))
        {
            match guide_reason {
                Some(guide) if !err.contains(guide) => format!("{err} {guide}"),
                _ => err.to_owned(),
            }
        } else if let Some(compat) = state
            .status
            .compatibility_reason
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            match guide_reason {
                Some(guide) if !compat.contains(guide) => format!("{compat} {guide}"),
                _ => compat.to_owned(),
            }
        } else {
            match (code_reason, guide_reason) {
                (Some(code), Some(guide)) if !code.contains(guide) => format!("{code} {guide}"),
                (Some(code), _) => code.to_owned(),
                (None, Some(guide)) => guide.to_owned(),
                (None, None) => analysis_copy(lang, unavailable_message(&state.status)).to_owned(),
            }
        };

        let mut card = div()
            .id("lsp-install-approval-card")
            .flex()
            .flex_col()
            .gap(px(space::S1_5U))
            .p(px(space::S2U))
            .w_full()
            .rounded(px(radius::MD))
            .bg(rgb(palette.sunk))
            .border_1()
            .border_color(rgba(palette.line2))
            .text_size(px(type_scale::XS2))
            .text_color(rgb(palette.fg2))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S1U))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(dim::legacy::D80))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child(lang_format!(
                                lang,
                                "{server_name} 설치 안내",
                                "Install {server_name}"
                            )),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .px(px(space::S1_5U))
                            .py(px(space::S0_5U))
                            .rounded(px(radius::PILL))
                            .bg(rgb(palette.s2))
                            .border_1()
                            .border_color(rgba(palette.line))
                            .text_size(px(type_scale::XS3))
                            .text_color(rgb(badge_color))
                            .child(badge_label),
                    ),
            )
            .child(div().w_full().child(lang_format!(
                lang,
                "대상 프로젝트 · {}",
                "Target project · {}",
                state.root
            )))
            .child(div().w_full().child(reason_text));

        if let Some(runtime) = state.status.required_runtime.as_deref() {
            let runtime_state = if state.status.runtime_available {
                lang.text("있음", "available")
            } else {
                lang.text("없음", "missing")
            };
            card = card.child(div().child(lang_format!(
                lang,
                "실행 환경 · {runtime} ({runtime_state})",
                "Runtime · {runtime} ({runtime_state})"
            )));
        }
        if let Some(version) = state.status.detected_version.as_deref() {
            card = card.child(div().child(lang_format!(
                lang,
                "감지된 버전 · {version}",
                "Detected version · {version}"
            )));
        }

        if let Some(preview) = &state.proposal {
            let info = &preview.proposal;
            card = card.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U))
                    .p(px(space::S1_5U))
                    .rounded(px(radius::SM))
                    .bg(rgb(palette.s1))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child(lang_format!(lang, "설치 제안 · {} {}", "Install proposal · {} {}", info.server_name, info.version)),
                    )
                    .child(div().child(lang_format!(lang,
                        "출처 · {} ({})", "Source · {} ({})",
                        info.source.official_provider,
                        format_bytes(info.source.size_bytes)
                    )))
                    .child(div().child(lang_format!(lang, "검증값 · {}", "Checksum · {}", short_sha256(&info.source.sha256))))
                    .child(div().child(lang_format!(lang,
                        "연결 도메인 · {}", "Domain · {}",
                        info.required_permissions.outbound_domain
                    )))
                    .child(div().child(lang_format!(lang, "설치 경로 · {}", "Install path · {}", info.target_path)))
                    .child(
                        div().text_color(rgb(palette.fg3)).child(
                            lang.text("직접 승인한 경우에만 공식 경로에서 내려받아 검증 후 설치합니다.", "It is downloaded from the official source, verified, and installed only after you approve it."),
                        ),
                    ),
            );
        } else if install_mode == LspInstallMode::Direct {
            card = card.child(
                div()
                    .text_color(rgb(palette.fg3))
                    .child(lang.text("직접 내려받기가 허용되어 있습니다. 검증된 설치 제안이 발급되면 이 화면에서 승인하거나 거부할 수 있습니다.", "Direct download is allowed. Once a verified install proposal arrives, you can approve or decline it here.")),
            );
        }

        if matches!(
            install_mode,
            LspInstallMode::Manual | LspInstallMode::Direct
        ) && state.proposal.is_none()
            && let Some(guide) = &state.status.manual_guide
            && !guide.recommended_command.trim().is_empty()
        {
            let cmd_text = guide.recommended_command.clone();
            let mut guide_box = div()
                .flex()
                .flex_col()
                .gap(px(space::S1U))
                .p(px(space::S1_5U))
                .rounded(px(radius::SM))
                .bg(rgb(palette.s1))
                .border_1()
                .border_color(rgba(palette.line))
                .child(
                    div()
                        .text_color(rgb(palette.fg3))
                        .child(lang.text("수동 설치 명령", "Manual install command")),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(space::S1U))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(dim::legacy::D80))
                                .text_color(rgb(palette.fg))
                                .child(cmd_text.clone()),
                        )
                        .child(
                            div()
                                .id("lsp-install-copy-cmd")
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .px(px(space::S1_5U))
                                .py(px(space::S0_5U))
                                .rounded(px(radius::SM))
                                .bg(rgb(palette.s2))
                                .border_1()
                                .border_color(rgba(palette.line))
                                .text_size(px(type_scale::XS3))
                                .text_color(rgb(palette.fg2))
                                .when(state.phase != InstallApprovalPhase::Loading, |d| {
                                    d.cursor_pointer()
                                        .hover(|s| s.bg(rgb(palette.s3)))
                                        .on_click(cx.listener(move |pane, _, _, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                cmd_text.clone(),
                                            ));
                                            if let Some(approval) =
                                                pane.analysis.install_approval.as_mut()
                                            {
                                                approval.message =
                                                    Some("설치 명령을 복사했습니다.".to_owned());
                                            }
                                            cx.notify();
                                        }))
                                })
                                .child(lang.text("복사", "Copy")),
                        ),
                );
            if guide.official_url.starts_with("https://") {
                guide_box = guide_box.child(
                    div()
                        .text_color(rgb(palette.fg3))
                        .child(guide.official_url.clone()),
                );
            }
            card = card.child(guide_box);
        }

        if self.session_read_only {
            card = card.child(div().text_color(rgb(palette.fg3)).child(lang.text(
                "읽기 전용 세션에서는 설치를 승인하거나 변경할 수 없습니다.",
                "A read-only session can't approve or change an install.",
            )));
        }

        if let Some(msg) = &state.message {
            let color = match state.phase {
                InstallApprovalPhase::Error => palette.failed,
                InstallApprovalPhase::Installed => palette.done,
                _ => palette.fg2,
            };
            card = card.child(
                div()
                    .text_color(rgb(color))
                    .child(analysis_copy(self.display_lang, msg).to_owned()),
            );
        }

        let is_loading = state.phase == InstallApprovalPhase::Loading;
        let read_only = self.session_read_only;
        let can_approve = state.can_approve() && !read_only;
        let can_deny = state.can_deny() && !read_only;
        let can_dismiss = !is_loading;
        let (approve_bg, approve_fg) = primary_action_style(palette, can_approve);
        let mut actions = div().flex().flex_wrap().gap(px(space::S1U));
        if state.proposal.is_some() && state.phase != InstallApprovalPhase::Installed {
            let approve_btn = div()
                .id("lsp-install-approve")
                .flex_shrink_0()
                .whitespace_nowrap()
                .px(px(space::S2U))
                .py(px(space::S1U))
                .rounded(px(radius::SM))
                .bg(approve_bg)
                .text_color(approve_fg)
                .when(can_approve, |d| {
                    d.cursor_pointer().on_click(cx.listener(|pane, _, _, cx| {
                        pane.dispatch_install_action(LSP_ACTION_APPROVE, cx);
                    }))
                })
                .child(if is_loading {
                    lang.text("설치 중…", "Installing…")
                } else {
                    lang.text("승인 및 설치", "Approve and install")
                });
            let deny_btn = div()
                .id("lsp-install-deny")
                .flex_shrink_0()
                .whitespace_nowrap()
                .px(px(space::S2U))
                .py(px(space::S1U))
                .rounded(px(radius::SM))
                .bg(rgb(palette.s2))
                .border_1()
                .border_color(rgba(palette.line))
                .text_color(rgb(palette.fg2))
                .when(can_deny, |d| {
                    d.cursor_pointer()
                        .hover(|s| s.bg(rgb(palette.s3)))
                        .on_click(cx.listener(|pane, _, _, cx| {
                            pane.dispatch_install_action(LSP_ACTION_CANCEL, cx);
                        }))
                })
                .child(lang.text("거부", "Decline"));
            actions = actions.child(approve_btn).child(deny_btn);
        }
        if matches!(
            install_mode,
            LspInstallMode::Manual | LspInstallMode::Direct
        ) && state.phase != InstallApprovalPhase::Installed
        {
            actions = actions.child(
                div()
                    .id("lsp-install-recheck")
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .px(px(space::S2U))
                    .py(px(space::S1U))
                    .rounded(px(radius::SM))
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .text_color(rgb(palette.fg2))
                    .when(!is_loading, |d| {
                        d.cursor_pointer()
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .on_click(cx.listener(|pane, _, _, cx| {
                                pane.recheck_lsp_status(cx);
                            }))
                    })
                    .child(if is_loading {
                        lang.text("확인 중…", "Checking…")
                    } else {
                        lang.text("다시 확인", "Check again")
                    }),
            );
        }
        actions = actions
            .child(
                div()
                    .id("lsp-install-defer")
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .px(px(space::S2U))
                    .py(px(space::S1U))
                    .rounded(px(radius::SM))
                    .bg(rgb(palette.s2))
                    .text_color(rgb(palette.fg2))
                    .when(can_dismiss, |d| {
                        d.cursor_pointer()
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .on_click(cx.listener(|pane, _, _, cx| {
                                let has_proposal =
                                    pane.analysis.install_approval.as_ref().is_some_and(|s| {
                                        s.proposal.is_some()
                                            && !s.phase.eq(&InstallApprovalPhase::Installed)
                                    });
                                if has_proposal && !pane.session_read_only {
                                    pane.dispatch_install_action(LSP_ACTION_DEFER, cx);
                                } else if let Some(state) = pane.analysis.install_approval.as_mut()
                                {
                                    state.cancel_in_flight();
                                    state.phase = InstallApprovalPhase::Deferred;
                                    state.dismissed = true;
                                }
                                cx.notify();
                            }))
                    })
                    .child(lang.text("나중에", "Later")),
            )
            .child(
                div()
                    .id("lsp-install-continue-without")
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .px(px(space::S2U))
                    .py(px(space::S1U))
                    .rounded(px(radius::SM))
                    .bg(rgb(palette.s2))
                    .text_color(rgb(palette.fg2))
                    .when(can_dismiss, |d| {
                        d.cursor_pointer()
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .on_click(cx.listener(|pane, _, _, cx| {
                                let has_proposal =
                                    pane.analysis.install_approval.as_ref().is_some_and(|s| {
                                        s.proposal.is_some()
                                            && !s.phase.eq(&InstallApprovalPhase::Installed)
                                    });
                                if has_proposal && !pane.session_read_only {
                                    pane.dispatch_install_action(LSP_ACTION_CONTINUE_WITHOUT, cx);
                                } else if let Some(state) = pane.analysis.install_approval.as_mut()
                                {
                                    state.cancel_in_flight();
                                    state.phase = InstallApprovalPhase::Deferred;
                                    state.dismissed = true;
                                }
                                cx.notify();
                            }))
                    })
                    .child(lang.text("설치 없이 계속", "Continue without it")),
            );
        card.child(actions)
    }

    pub(super) fn render_analysis(
        &self,
        palette: &'static ThemePalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let lang = self.display_lang;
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
            return panel.child(
                button(
                    "lsp-open",
                    lang.text(
                        "코드 분석 · 줄을 선택하세요",
                        "Code analysis · select a line",
                    ),
                )
                .on_click(cx.listener(|pane, _, window, cx| {
                    pane.select_analysis_line(0, 0);
                    pane.focus_filter(window, cx);
                })),
            );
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
                    .child(lang_format!(
                        lang,
                        "변경 전 · {original}",
                        "Before · {original}"
                    )),
            );
        }
        panel = panel
            .child(lang_format!(
                lang,
                "{}행 {column}열 · 변경 미리보기 · 파일에 저장하지 않음",
                "Line {}, column {column} · change preview · not saved to the file",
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
                        placeholder: lang.text(
                            "이 줄에 변경할 내용을 입력하세요",
                            "Type the new text for this line",
                        ),
                        text: draft.text().to_string(),
                        selected: draft.selected_range(),
                        marked: draft.marked_range(),
                        focused,
                        caret_visible: focused,
                    }),
            );
        let mut actions = div().flex().flex_wrap().gap(px(space::S1U));
        if self.analysis.pending {
            actions = actions.child(lang.text("분석 중…", "Analyzing…")).child(
                button("lsp-cancel", lang.text("조회 취소", "Cancel")).on_click(cx.listener(
                    |pane, _, _, cx| {
                        pane.analysis.invalidate();
                        cx.notify();
                    },
                )),
            );
        } else {
            for (id, label, operation) in [
                (
                    "lsp-diagnostics",
                    lang.text("진단", "Diagnostics"),
                    Operation::Diagnostics,
                ),
                (
                    "lsp-definition",
                    lang.text("정의", "Definition"),
                    Operation::Definition,
                ),
                (
                    "lsp-references",
                    lang.text("참조", "References"),
                    Operation::References,
                ),
            ] {
                actions = actions.child(button(id, label).on_click(
                    cx.listener(move |pane, _, _, cx| pane.start_analysis(operation, cx)),
                ));
            }
        }
        if self.analysis.discardable(file) {
            actions = actions.child(
                button(
                    "lsp-discard",
                    lang.text("이 파일 변경 버리기", "Discard changes to this file"),
                )
                .on_click(cx.listener(|pane, _, _, cx| {
                    pane.discard_analysis_draft();
                    cx.notify();
                })),
            );
        }
        panel = panel.child(actions.child(
            button("lsp-close", lang.text("닫기", "Close")).on_click(cx.listener(
                |pane, _, _, cx| {
                    if pane.commit_analysis_draft() {
                        pane.reset_analysis();
                    }
                    cx.notify();
                },
            )),
        ));
        let report = match &self.analysis.outcome {
            None => {
                if let Some(state) = self
                    .analysis
                    .install_approval
                    .as_ref()
                    .filter(|s| !s.dismissed)
                {
                    return panel.child(self.render_install_approval_card(state, palette, cx));
                }
                return panel;
            }
            Some(Err(AnalysisFailure::Text(message))) => {
                let card = self
                    .analysis
                    .install_approval
                    .as_ref()
                    .filter(|s| !s.dismissed);
                let hide_stale_headline = card.is_some_and(|s| {
                    matches!(
                        s.phase,
                        InstallApprovalPhase::Denied | InstallApprovalPhase::Error
                    ) && is_install_notice_headline(message)
                });
                if !hide_stale_headline {
                    panel = panel.child(analysis_copy(self.display_lang, message));
                }
                if let Some(state) = card
                    && (hide_stale_headline
                        || !matches!(
                            *message,
                            CHANGED | UNCONFIRMED | MISMATCH | UNPROVEN | UNVERIFIABLE | LINE_BREAK
                        ))
                {
                    panel = panel.child(self.render_install_approval_card(state, palette, cx));
                }
                return panel;
            }
            Some(Err(AnalysisFailure::Unavailable { message, .. })) => {
                if let Some(state) = self
                    .analysis
                    .install_approval
                    .as_ref()
                    .filter(|s| !s.dismissed)
                {
                    return panel.child(self.render_install_approval_card(state, palette, cx));
                }
                return panel.child(analysis_copy(self.display_lang, message));
            }
            Some(Ok(report)) if !report.reply.supported => {
                return panel.child(lang.text(
                    "이 언어 서버가 지원하지 않는 조회입니다.",
                    "This language server doesn't support this query.",
                ));
            }
            Some(Ok(report)) => report,
        };
        if report.total == 0 {
            return panel.child(lang.text("표시할 조회 결과가 없습니다.", "No results to show."));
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
                Ok(_) => lang_format!(lang, "{}열", "column {}", row.column),
                Err(UNPROVEN) => lang
                    .text(
                        "이동 불가(서버 분석 내용 미확인)",
                        "can't open (server analysis not confirmed)",
                    )
                    .to_owned(),
                Err(_) => lang
                    .text("이동 불가(미리보기 불일치)", "can't open (preview differs)")
                    .to_owned(),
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
                    .child(lang_format!(
                        lang,
                        "{} · {}행 {place} {}",
                        "{} · line {}, {place} {}",
                        row.path,
                        line + 1,
                        row.message
                    )),
            );
        }
        panel
            .child(lang_format!(
                lang,
                "{}건 · 최대 {MAX_ROWS}건 표시",
                "{} results · showing up to {MAX_ROWS}",
                report.total
            ))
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
            assert!(
                matches!(outcome, Err(AnalysisFailure::Text(CHANGED))),
                "{outcome:?}"
            );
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
        assert!(matches!(
            state.outcome,
            Some(Err(AnalysisFailure::Text(INTERRUPTED)))
        ));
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

    fn sample_server_status(language: &str, install_state: &str, mode: &str) -> ServerStatus {
        serde_json::from_value(json!({
            "language": language,
            "serverName": "rust-analyzer",
            "installed": false,
            "compatibility": "not_installed",
            "compatibilityReason": null,
            "detectedVersion": null,
            "requiredRuntime": "rustup/cargo",
            "runtimeAvailable": true,
            "directInstallSupported": true,
            "platformSupported": true,
            "queryAvailable": false,
            "directDownloadEnabled": mode == "direct",
            "installMode": mode,
            "unavailableCode": "not_installed",
            "manualGuide": {
                "officialUrl": "https://rust-analyzer.github.io/manual.html#installation",
                "recommendedCommand": "rustup component add rust-analyzer",
                "reason": "Install via rustup",
                "rediscoverEndpoint": "/api/lsp/rediscover"
            },
            "installState": install_state,
            "lastInstallError": null
        }))
        .unwrap()
    }

    fn sample_install_preview(root: &str, language: &str) -> InstallPreviewResponse {
        serde_json::from_value(json!({
            "proposal": {
                "approvalId": "appr-1",
                "intentHash": "hash-1",
                "owner": "local-owner",
                "host": "127.0.0.1",
                "root": root,
                "policyGeneration": 1,
                "language": language,
                "serverName": "rust-analyzer",
                "version": "2026-12-01",
                "source": {
                    "officialProvider": "github-rust-lang",
                    "httpsUrl": "https://github.com/rust-lang/rust-analyzer/releases/download/2026-12-01/rust-analyzer",
                    "sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
                    "sizeBytes": 12345678
                },
                "targetPath": "/tmp/tools/rust-analyzer",
                "requiredPermissions": {
                    "outboundDomain": "github.com",
                    "writeDir": "/tmp/tools",
                    "executableMode": "0755",
                    "toolchainInvocation": true,
                    "readScope": "worktree_only"
                },
                "expiresAtMs": 9999999999999u64
            },
            "proposalCard": {
                "templateId": "af.lsp.install_proposal",
                "surfaceId": "surface-1",
                "version": "1",
                "catalogId": "default"
            }
        }))
        .unwrap()
    }

    #[test]
    fn install_approval_transitions_cover_approve_deny_loading_error_and_rediscover() {
        let mut state = InstallApprovalState::new(
            "/project".to_owned(),
            "src/lib.rs".to_owned(),
            sample_server_status("rust", "not_installed", "direct"),
        );
        assert!(!state.can_approve());
        assert!(!state.can_deny());
        assert!(
            state
                .set_proposal(sample_install_preview("", "rust"))
                .is_err()
        );
        assert!(
            state
                .set_proposal(sample_install_preview("/var/lib/nara-data", "swift"))
                .is_err()
        );
        assert!(state.proposal.is_none());

        state
            .set_proposal(sample_install_preview("/var/lib/nara-data", "rust"))
            .unwrap();
        assert_eq!(state.status.install_state, InstallState::PendingApproval);
        assert!(state.can_approve());
        assert!(state.can_deny());

        let stale = state.begin_action(Some(LSP_ACTION_APPROVE));
        assert_eq!(state.phase, InstallApprovalPhase::Loading);
        assert!(!state.can_approve());
        assert!(!state.can_deny());

        let fresh = state.begin_action(Some(LSP_ACTION_APPROVE));
        assert!(
            !state.apply_action_result(
                stale,
                LSP_ACTION_APPROVE,
                Ok(serde_json::from_value(json!({
                    "action": LSP_ACTION_APPROVE,
                    "outcome": {
                        "serverName": "rust-analyzer",
                        "version": "2026-12-01",
                        "installedPath": "/tmp/tools/rust-analyzer",
                        "verifiedSha256": "abc",
                        "verifiedBytes": 1,
                        "state": "installed"
                    }
                }))
                .unwrap()),
            )
        );
        assert_eq!(state.phase, InstallApprovalPhase::Loading);

        assert!(
            state.apply_action_result(
                fresh,
                LSP_ACTION_APPROVE,
                Err(DeskError::HttpStatus {
                    status: 409,
                    message: json!({
                        "error": {
                            "code": "lsp_approval_expired_or_consumed",
                            "message": "expired"
                        }
                    })
                    .to_string(),
                }),
            )
        );
        assert_eq!(state.phase, InstallApprovalPhase::Error);
        assert!(state.message.as_deref().is_some_and(|m| m.contains("만료")));
        assert!(state.proposal.is_none());
        assert!(!state.can_approve());

        state
            .set_proposal(sample_install_preview("/var/lib/nara-data", "rust"))
            .unwrap();
        let approve_ok = state.begin_action(Some(LSP_ACTION_APPROVE));
        assert!(
            state.apply_action_result(
                approve_ok,
                LSP_ACTION_APPROVE,
                Ok(serde_json::from_value(json!({
                    "action": LSP_ACTION_APPROVE,
                    "outcome": {
                        "serverName": "rust-analyzer",
                        "version": "2026-12-01",
                        "installedPath": "/tmp/tools/rust-analyzer",
                        "verifiedSha256": "abc",
                        "verifiedBytes": 123,
                        "state": "installed"
                    }
                }))
                .unwrap()),
            )
        );
        assert_eq!(state.phase, InstallApprovalPhase::Installed);
        assert!(state.status.installed);
        assert!(state.proposal.is_none());

        state
            .set_proposal(sample_install_preview("/var/lib/nara-data", "rust"))
            .unwrap();
        let deny_serial = state.begin_action(Some(LSP_ACTION_CANCEL));
        assert!(
            state.apply_action_result(
                deny_serial,
                LSP_ACTION_CANCEL,
                Ok(serde_json::from_value(json!({
                    "action": LSP_ACTION_CANCEL,
                    "cancelled": true,
                    "installed": false,
                    "state": "cancelled"
                }))
                .unwrap()),
            )
        );
        assert_eq!(state.phase, InstallApprovalPhase::Denied);
        assert_eq!(state.status.install_state, InstallState::Cancelled);
        assert!(state.proposal.is_none());

        state
            .set_proposal(sample_install_preview("/var/lib/nara-data", "rust"))
            .unwrap();
        let cont_serial = state.begin_action(Some(LSP_ACTION_CONTINUE_WITHOUT));
        assert!(
            state.apply_action_result(
                cont_serial,
                LSP_ACTION_CONTINUE_WITHOUT,
                Ok(serde_json::from_value(json!({
                    "action": LSP_ACTION_CONTINUE_WITHOUT,
                    "continueWithoutLsp": true,
                    "installed": false,
                    "state": "not_installed"
                }))
                .unwrap()),
            )
        );
        assert_eq!(state.phase, InstallApprovalPhase::Deferred);
        assert!(state.dismissed);
        assert!(state.proposal.is_none());

        let rediscover_pending = state.begin_action(None);
        let mut pending_status = sample_server_status("rust", "pending_approval", "direct");
        pending_status.pending_proposal =
            Some(sample_install_preview("/var/lib/nara-data", "rust"));
        assert!(state.apply_rediscover_result(rediscover_pending, Ok((true, pending_status))));
        assert!(state.proposal.is_some());
        assert!(state.can_approve());
        assert!(!state.dismissed);

        let rediscover_cleared = state.begin_action(None);
        let cancelled_status = sample_server_status("rust", "cancelled", "direct");
        assert!(state.apply_rediscover_result(rediscover_cleared, Ok((true, cancelled_status))));
        assert!(state.proposal.is_none());
        assert!(!state.can_approve());

        let rediscover_serial = state.begin_action(None);
        let mut ready_status = sample_server_status("rust", "installed", "direct");
        ready_status.installed = true;
        ready_status.compatibility = "compatible".to_owned();
        ready_status.query_available = Some(true);
        assert!(state.apply_rediscover_result(rediscover_serial, Ok((true, ready_status))));
        assert_eq!(state.phase, InstallApprovalPhase::Installed);
        assert!(state.status.availability().query_available);

        assert!(missing_server(&DeskError::HttpStatus {
            status: 503,
            message: json!({"error": {"code": "lsp_incompatible", "message": "old"}}).to_string(),
        }));
        for (code, expected_msg, clears_proposal) in [
            (
                "install_intent_expired_or_used",
                "승인 제안이 만료되었거나 이미 사용됐습니다. 다시 확인해 주세요.",
                true,
            ),
            (
                "install_intent_not_found",
                "승인 제안을 찾을 수 없습니다. 다시 확인해 주세요.",
                true,
            ),
            (
                "install_intent_hash_mismatch",
                "승인 제안 내용이 바뀌었습니다. 다시 확인해 주세요.",
                true,
            ),
            (
                "install_binding_mismatch",
                "프로젝트나 설정이 바뀌어 이 제안을 사용할 수 없습니다.",
                true,
            ),
            (
                "install_already_in_progress",
                "이미 설치가 진행 중입니다. 잠시 후 다시 확인해 주세요.",
                false,
            ),
            (
                "manual_install_required",
                "이 도구는 안내된 명령으로 직접 설치해야 합니다.",
                true,
            ),
            (
                "download_failed",
                "도구를 내려받지 못했습니다. 네트워크 상태를 확인하고 다시 시도하세요.",
                true,
            ),
            (
                "download_transport_unavailable",
                "다운로드 연결을 사용할 수 없습니다. 네트워크나 설정을 확인한 뒤 다시 시도하세요.",
                true,
            ),
            (
                "install_cancelled",
                "설치를 취소했습니다. 설치 없이 편집을 계속할 수 있습니다.",
                true,
            ),
            (
                "install_artifact_missing",
                "내려받은 설치 파일을 찾지 못했습니다. 다시 확인해 주세요.",
                true,
            ),
            (
                "network_download_not_configured",
                "직접 내려받기가 설정되어 있지 않습니다. 안내된 명령으로 직접 설치하세요.",
                true,
            ),
        ] {
            state
                .set_proposal(sample_install_preview("/var/lib/nara-data", "rust"))
                .unwrap();
            let err_serial = state.begin_action(Some(LSP_ACTION_APPROVE));
            let err = DeskError::HttpStatus {
                status: 409,
                message: json!({"error": {"code": code, "message": "err"}}).to_string(),
            };
            assert_eq!(install_failure_message(&err), expected_msg, "{code}");
            assert!(state.apply_action_result(err_serial, LSP_ACTION_APPROVE, Err(err)));
            assert_eq!(state.phase, InstallApprovalPhase::Error, "{code}");
            assert_eq!(state.message.as_deref(), Some(expected_msg), "{code}");
            assert_eq!(state.proposal.is_none(), clears_proposal, "{code}");
        }
    }

    #[test]
    fn install_approval_preserves_in_flight_approve_across_file_switch_and_reanalysis() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        let task = rt.spawn(async move {
            let _ = rx.await;
        });
        let abort_handle = task.abort_handle();

        let mut analysis = Analysis::default();
        let mut approval = InstallApprovalState::new(
            "/project".to_owned(),
            "a.rs".to_owned(),
            sample_server_status("rust", "pending_approval", "direct"),
        );
        approval
            .set_proposal(sample_install_preview("/var/lib/nara-data", "rust"))
            .unwrap();
        let _ = approval.begin_action(Some(LSP_ACTION_APPROVE));
        approval.task = Some(abort_handle);
        analysis.install_approval = Some(approval);

        let sent = target("a", 0, 0);
        let serial = analysis.begin();
        analysis.complete(
            serial,
            &sent,
            Some(&sent),
            Some(Err(AnalysisFailure::Unavailable {
                message: NO_SERVER,
                root: "/project".to_owned(),
                path: "a.rs".to_owned(),
                status: Box::new(sample_server_status("rust", "not_installed", "direct")),
            })),
        );
        assert_eq!(
            analysis.install_approval.as_ref().map(|s| s.phase),
            Some(InstallApprovalPhase::Loading)
        );
        assert!(
            analysis
                .install_approval
                .as_ref()
                .is_some_and(|s| s.proposal.is_some())
        );

        let prev_gen = analysis.install_gen;
        analysis.clear_install_approval();
        assert_ne!(analysis.install_gen, prev_gen);
        assert!(analysis.install_approval.is_none());
        assert!(!task.is_finished());

        let _ = tx.send(());
        rt.block_on(task).unwrap();

        let mut stale_installing = Analysis::default();
        let orphan = InstallApprovalState::new(
            "/project".to_owned(),
            "a.rs".to_owned(),
            sample_server_status("rust", "installing", "direct"),
        );
        stale_installing.install_approval = Some(orphan);
        let serial2 = stale_installing.begin();
        let mut recovered = sample_server_status("rust", "not_installed", "direct");
        recovered.last_install_error = Some("failed".to_owned());
        stale_installing.complete(
            serial2,
            &sent,
            Some(&sent),
            Some(Err(AnalysisFailure::Unavailable {
                message: NO_SERVER,
                root: "/project".to_owned(),
                path: "a.rs".to_owned(),
                status: Box::new(recovered),
            })),
        );
        assert_eq!(
            stale_installing
                .install_approval
                .as_ref()
                .map(|s| s.status.install_state),
            Some(InstallState::NotInstalled)
        );
        assert!(is_install_notice_headline(NO_SERVER));
        assert!(is_install_notice_headline(
            "설치 승인을 기다리고 있습니다. 편집을 계속할 수 있습니다."
        ));
        assert!(!is_install_notice_headline(CHANGED));
        assert!(!is_install_notice_headline(LINE_BREAK));
        assert!(!is_install_notice_headline(UNVERIFIABLE));
        assert!(!is_install_notice_headline(
            "이 기기에서는 코드를 분석할 권한이 없습니다."
        ));
    }

    #[test]
    fn install_approval_wire_round_trip_matches_server_routes() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let client =
            DeskClient::new(DeskConfig::new(format!("http://{addr}"), "test-owner-token").unwrap())
                .unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();

        let approve_task = runtime.spawn({
            let client = client.clone();
            async move {
                client
                    .perform_lsp_install_action(&InstallActionRequest {
                        action: LSP_ACTION_APPROVE.to_owned(),
                        surface_id: "surface-1".to_owned(),
                        approval_id: Some("appr-1".to_owned()),
                        intent_hash: Some("hash-1".to_owned()),
                        language: Some("rust".to_owned()),
                        origin: Some(ApprovalOrigin::Owner),
                    })
                    .await
                    .unwrap()
            }
        });
        let (socket, request, body) = accept_request(&listener);
        assert_eq!(request, "POST /api/lsp/install/action HTTP/1.1");
        let parsed: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(parsed["action"], LSP_ACTION_APPROVE);
        assert_eq!(parsed["surfaceId"], "surface-1");
        assert_eq!(parsed["approvalId"], "appr-1");
        assert_eq!(parsed["intentHash"], "hash-1");
        assert_eq!(parsed["origin"], "owner");
        respond(
            socket,
            "200 OK",
            &json!({
                "action": LSP_ACTION_APPROVE,
                "outcome": {
                    "serverName": "rust-analyzer",
                    "version": "2026-12-01",
                    "installedPath": "/tmp/tools/rust-analyzer",
                    "verifiedSha256": "abc",
                    "verifiedBytes": 123,
                    "state": "installed"
                }
            })
            .to_string(),
        );
        let resp = runtime.block_on(approve_task).unwrap();
        assert_eq!(resp.outcome.unwrap().state, InstallState::Installed);

        let cancel_task = runtime.spawn({
            let client = client.clone();
            async move {
                client
                    .perform_lsp_install_action(&InstallActionRequest {
                        action: LSP_ACTION_CANCEL.to_owned(),
                        surface_id: "surface-1".to_owned(),
                        approval_id: Some("appr-1".to_owned()),
                        intent_hash: None,
                        language: Some("rust".to_owned()),
                        origin: None,
                    })
                    .await
                    .unwrap()
            }
        });
        let (socket, request, body) = accept_request(&listener);
        assert_eq!(request, "POST /api/lsp/install/action HTTP/1.1");
        let parsed: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(parsed["action"], LSP_ACTION_CANCEL);
        assert!(parsed.get("origin").is_none());
        respond(
            socket,
            "200 OK",
            &json!({
                "action": LSP_ACTION_CANCEL,
                "cancelled": true,
                "installed": false,
                "state": "cancelled"
            })
            .to_string(),
        );
        let resp = runtime.block_on(cancel_task).unwrap();
        assert_eq!(resp.state, Some(InstallState::Cancelled));

        let rediscover_task = runtime.spawn({
            let client = client.clone();
            async move {
                client
                    .rediscover_lsp("/project", "src/lib.rs")
                    .await
                    .unwrap()
            }
        });
        let (socket, request, _) = accept_request(&listener);
        assert_eq!(
            request,
            "POST /api/lsp/rediscover?worktreeRoot=%2Fproject HTTP/1.1"
        );
        respond(
            socket,
            "200 OK",
            &json!({
                "enabled": true,
                "servers": [{
                    "language": "rust",
                    "serverName": "rust-analyzer",
                    "installed": true,
                    "compatibility": "compatible",
                    "runtimeAvailable": true,
                    "directInstallSupported": true,
                    "platformSupported": true,
                    "queryAvailable": true,
                    "directDownloadEnabled": true,
                    "installMode": "direct",
                    "unavailableCode": null,
                    "installState": "installed",
                    "lastInstallError": null
                }]
            })
            .to_string(),
        );
        let (enabled, status) = runtime.block_on(rediscover_task).unwrap();
        assert!(enabled);
        assert!(status.availability().query_available);
    }
}
