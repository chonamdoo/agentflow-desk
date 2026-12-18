use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{ChildStdin, ChildStdout};
use tokio::sync::{Mutex, Notify, oneshot};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use super::LspError;
use super::evidence::AdvertisedLspCapabilities;
use super::install::LspLanguage;
use super::path_guard::{CanonicalWorktreeRoot, path_to_file_uri};

const MAX_LSP_MESSAGE_BYTES: usize = 16 * 1024 * 1024;
const MAX_LSP_HEADER_LINE_BYTES: usize = 8 * 1024;
const MAX_LSP_HEADERS: usize = 32;
const CANCEL_WRITE_TIMEOUT: Duration = Duration::from_millis(250);
const SERVER_REPLY_WRITE_TIMEOUT: Duration = Duration::from_millis(500);
const MAX_ACTIVE_PROGRESS_TOKENS: usize = 256;

const ALLOWED_CLIENT_METHODS: &[&str] = &[
    "initialize",
    "initialized",
    "shutdown",
    "exit",
    "$/cancelRequest",
    "textDocument/didOpen",
    "textDocument/didChange",
    "textDocument/didClose",
    "textDocument/definition",
    "textDocument/typeDefinition",
    "textDocument/references",
    "textDocument/hover",
    "textDocument/documentSymbol",
    "workspace/symbol",
    "textDocument/diagnostic",
];

type PendingResponseMap = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, LspError>>>>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PositionEncoding {
    Utf8,
    Utf16,
    Utf32,
}

impl PositionEncoding {
    pub fn from_wire(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "utf-8" => Self::Utf8,
            "utf-32" => Self::Utf32,
            _ => Self::Utf16,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Utf8 => "utf-8",
            Self::Utf16 => "utf-16",
            Self::Utf32 => "utf-32",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadQueryKind {
    Definition,
    References,
    Hover,
    DocumentSymbols,
    WorkspaceSymbols,
    Diagnostics,
    TypeDefinition,
    Impact,
}

pub fn validate_readonly_method(method: &str) -> Result<(), LspError> {
    let trimmed = method.trim();
    if ALLOWED_CLIENT_METHODS.contains(&trimmed) {
        return Ok(());
    }
    Err(LspError::new(
        StatusCode::FORBIDDEN,
        "lsp_write_forbidden",
        format!("LSP bridge is strictly read-only; method `{trimmed}` is not allowlisted"),
    ))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NormalizedRange {
    pub start_line: u32,
    pub start_character: u32,
    pub end_line: u32,
    pub end_character: u32,
    pub encoding: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NormalizedLocation {
    pub path: String,
    pub range: NormalizedRange,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NormalizedSymbol {
    pub name: String,
    pub kind: u64,
    pub path: String,
    pub range: NormalizedRange,
    pub container_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NormalizedDiagnostic {
    pub path: String,
    pub severity: u64,
    pub code: Option<String>,
    pub source: Option<String>,
    pub message: String,
    pub range: NormalizedRange,
    pub generation: u64,
    pub document_version: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticsState {
    Complete,
    Indexing,
    Pending,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentDiagnostics {
    pub generation: Option<u64>,
    pub document_version: Option<i64>,
    pub items: Vec<NormalizedDiagnostic>,
    pub state: DiagnosticsState,
}

#[derive(Debug, Default)]
struct IndexingState {
    active_progress_tokens: HashSet<String>,
    server_quiescent: Option<bool>,
    expects_quiescent_signal: bool,
}

impl IndexingState {
    fn is_indexing(&self) -> bool {
        if let Some(quiescent) = self.server_quiescent {
            return !quiescent;
        }
        if self.expects_quiescent_signal {
            return true;
        }
        !self.active_progress_tokens.is_empty()
    }
}

#[derive(Debug, Clone)]
pub struct StoredDiagnostics {
    pub generation: u64,
    pub document_version: Option<i64>,
    pub items: Vec<NormalizedDiagnostic>,
    pub provisional_indexing_empty: bool,
}

#[derive(Debug, Clone)]
struct OpenDocument {
    uri: String,
    version: i64,
    content_sha256: String,
    text: String,
}

struct DocumentWriteGuard<'a> {
    unhealthy: &'a AtomicBool,
    recorded: bool,
}

impl Drop for DocumentWriteGuard<'_> {
    fn drop(&mut self) {
        if !self.recorded {
            self.unhealthy.store(true, Ordering::Release);
        }
    }
}

pub fn convert_utf8_col_to_encoding(
    line: &str,
    utf8_byte_col: u32,
    encoding: PositionEncoding,
) -> u32 {
    let clamped = (utf8_byte_col as usize).min(line.len());
    let boundary = floor_char_boundary(line, clamped);
    let prefix = &line[..boundary];
    match encoding {
        PositionEncoding::Utf8 => prefix.len() as u32,
        PositionEncoding::Utf16 => prefix.encode_utf16().count() as u32,
        PositionEncoding::Utf32 => prefix.chars().count() as u32,
    }
}

pub fn convert_encoding_col_to_utf8(
    line: &str,
    encoded_col: u32,
    encoding: PositionEncoding,
) -> u32 {
    match encoding {
        PositionEncoding::Utf8 => {
            floor_char_boundary(line, (encoded_col as usize).min(line.len())) as u32
        }
        PositionEncoding::Utf16 => {
            let mut units = 0u32;
            for (byte_idx, ch) in line.char_indices() {
                if units >= encoded_col {
                    return byte_idx as u32;
                }
                units = units.saturating_add(ch.len_utf16() as u32);
            }
            line.len() as u32
        }
        PositionEncoding::Utf32 => {
            let mut chars = 0u32;
            for (byte_idx, _) in line.char_indices() {
                if chars >= encoded_col {
                    return byte_idx as u32;
                }
                chars = chars.saturating_add(1);
            }
            line.len() as u32
        }
    }
}

fn floor_char_boundary(s: &str, mut index: usize) -> usize {
    if index >= s.len() {
        return s.len();
    }
    while index > 0 && !s.is_char_boundary(index) {
        index -= 1;
    }
    index
}

fn line_at(text: &str, line_idx: u32) -> &str {
    text.lines().nth(line_idx as usize).unwrap_or("")
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut out = String::with_capacity(digest.len() * 2);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

pub struct LspConnection {
    worktree_root: CanonicalWorktreeRoot,
    stdin: Arc<Mutex<ChildStdin>>,
    pending: PendingResponseMap,
    diagnostics: Arc<Mutex<HashMap<String, StoredDiagnostics>>>,
    diagnostics_notify: Arc<Notify>,
    indexing_state: Arc<Mutex<IndexingState>>,
    push_diagnostics_wait: Duration,
    open_documents: Arc<Mutex<HashMap<PathBuf, OpenDocument>>>,
    document_sync: Mutex<()>,
    next_id: AtomicU64,
    diagnostics_generation: Arc<AtomicU64>,
    discarded_late_responses: Arc<AtomicU64>,
    discarded_stale_diagnostics: Arc<AtomicU64>,
    blocked_server_edits: Arc<AtomicU64>,
    unhealthy: Arc<AtomicBool>,
    position_encoding: PositionEncoding,
    advertised_capabilities: AdvertisedLspCapabilities,
    reader_task: JoinHandle<()>,
}

#[derive(Clone, Copy)]
pub struct DocumentPositionQuery<'a> {
    pub canonical_doc: &'a PathBuf,
    pub language_id: &'a str,
    pub line: u32,
    pub utf8_character: u32,
    pub override_text: Option<&'a str>,
    pub timeout: Duration,
}

impl LspConnection {
    pub async fn handshake(
        worktree_root: CanonicalWorktreeRoot,
        language: LspLanguage,
        stdin: ChildStdin,
        stdout: ChildStdout,
        init_timeout: Duration,
        push_diagnostics_wait: Duration,
    ) -> Result<Self, LspError> {
        let stdin = Arc::new(Mutex::new(stdin));
        let pending: PendingResponseMap = Arc::new(Mutex::new(HashMap::new()));
        let diagnostics: Arc<Mutex<HashMap<String, StoredDiagnostics>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let diagnostics_notify = Arc::new(Notify::new());
        let indexing_state = Arc::new(Mutex::new(IndexingState::default()));
        let open_documents: Arc<Mutex<HashMap<PathBuf, OpenDocument>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let diagnostics_generation = Arc::new(AtomicU64::new(0));
        let discarded_late_responses = Arc::new(AtomicU64::new(0));
        let discarded_stale_diagnostics = Arc::new(AtomicU64::new(0));
        let blocked_server_edits = Arc::new(AtomicU64::new(0));
        let unhealthy = Arc::new(AtomicBool::new(false));
        let encoding_slot = Arc::new(Mutex::new(PositionEncoding::Utf16));

        let reader_task = spawn_reader_loop(
            stdout,
            ReaderLoopContext {
                stdin: Arc::clone(&stdin),
                worktree_root: worktree_root.clone(),
                pending: Arc::clone(&pending),
                diagnostics: Arc::clone(&diagnostics),
                diagnostics_notify: Arc::clone(&diagnostics_notify),
                indexing_state: Arc::clone(&indexing_state),
                open_documents: Arc::clone(&open_documents),
                diagnostics_generation: Arc::clone(&diagnostics_generation),
                discarded_late_responses: Arc::clone(&discarded_late_responses),
                discarded_stale_diagnostics: Arc::clone(&discarded_stale_diagnostics),
                blocked_server_edits: Arc::clone(&blocked_server_edits),
                unhealthy: Arc::clone(&unhealthy),
                encoding_slot: Arc::clone(&encoding_slot),
            },
        );

        let mut conn = Self {
            worktree_root,
            stdin,
            pending,
            diagnostics,
            diagnostics_notify,
            indexing_state,
            push_diagnostics_wait,
            open_documents,
            document_sync: Mutex::new(()),
            next_id: AtomicU64::new(1),
            diagnostics_generation,
            discarded_late_responses,
            discarded_stale_diagnostics,
            blocked_server_edits,
            unhealthy,
            position_encoding: PositionEncoding::Utf16,
            advertised_capabilities: AdvertisedLspCapabilities::default(),
            reader_task,
        };

        let root_uri = conn.worktree_root.to_file_uri()?;
        let mut init_params = json!({
            "processId": std::process::id(),
            "rootUri": root_uri,
            "workspaceFolders": [{
                "uri": root_uri,
                "name": conn.worktree_root.path().file_name().and_then(|s| s.to_str()).unwrap_or("workspace"),
            }],
            "capabilities": {
                "general": {
                    "positionEncodings": ["utf-8", "utf-16"]
                },
                "window": {
                    "workDoneProgress": true
                },
                "workspace": {
                    "applyEdit": false,
                    "workspaceEdit": { "documentChanges": false },
                    "diagnostics": { "refreshSupport": true }
                },
                "textDocument": {
                    "synchronization": {
                        "dynamicRegistration": false,
                        "willSave": false,
                        "didSave": false
                    },
                    "definition": { "linkSupport": true },
                    "typeDefinition": { "linkSupport": true },
                    "references": {},
                    "hover": { "contentFormat": ["markdown", "plaintext"] },
                    "documentSymbol": { "hierarchicalDocumentSymbolSupport": true },
                    "publishDiagnostics": { "versionSupport": true },
                    "diagnostic": {}
                }
            }
        });

        if language == LspLanguage::Rust {
            init_params["capabilities"]["experimental"] = json!({
                "serverStatusNotification": true
            });
            init_params["initializationOptions"] = json!({
                "cargo": {
                    "extraArgs": ["--frozen"],
                    "buildScripts": { "enable": false }
                },
                "procMacro": { "enable": false },
                "checkOnSave": false,
                "diagnostics": { "experimental": { "enable": true } }
            });
        }

        let init_result = conn
            .send_request("initialize", init_params, init_timeout)
            .await?;
        if init_result
            .get("serverInfo")
            .and_then(|s| s.get("name"))
            .and_then(Value::as_str)
            == Some("rust-analyzer")
        {
            conn.indexing_state.lock().await.expects_quiescent_signal = true;
        }
        conn.advertised_capabilities =
            AdvertisedLspCapabilities::from_server_capabilities(&init_result);
        let negotiated = init_result
            .get("capabilities")
            .and_then(|c| c.get("positionEncoding"))
            .and_then(Value::as_str)
            .map(PositionEncoding::from_wire)
            .unwrap_or(PositionEncoding::Utf16);
        conn.position_encoding = negotiated;
        *encoding_slot.lock().await = negotiated;
        conn.send_notification("initialized", json!({}), init_timeout)
            .await?;
        Ok(conn)
    }

    pub fn position_encoding(&self) -> PositionEncoding {
        self.position_encoding
    }

    pub fn effective_capabilities(&self) -> AdvertisedLspCapabilities {
        let mut caps = self.advertised_capabilities;
        if self.diagnostics_generation.load(Ordering::Acquire) > 0 {
            caps.diagnostics = true;
        }
        caps
    }

    pub fn is_unhealthy(&self) -> bool {
        self.unhealthy.load(Ordering::Acquire)
    }

    pub fn discarded_late_responses(&self) -> u64 {
        self.discarded_late_responses.load(Ordering::Relaxed)
    }

    pub fn discarded_stale_diagnostics(&self) -> u64 {
        self.discarded_stale_diagnostics.load(Ordering::Relaxed)
    }

    pub fn blocked_server_edits(&self) -> u64 {
        self.blocked_server_edits.load(Ordering::Relaxed)
    }

    pub async fn open_document_count(&self) -> usize {
        self.open_documents.lock().await.len()
    }

    pub async fn holds_document(
        &self,
        canonical_doc: &Path,
        version: i64,
        content_sha256: &str,
    ) -> bool {
        let Ok(_sync) = self.document_sync.try_lock() else {
            return false;
        };
        let docs = self.open_documents.lock().await;
        !self.is_unhealthy()
            && docs
                .get(canonical_doc)
                .is_some_and(|doc| doc.version == version && doc.content_sha256 == content_sha256)
    }

    pub async fn sync_document(
        &self,
        canonical_doc: &PathBuf,
        language_id: &str,
        override_text: Option<&str>,
        write_timeout: Duration,
    ) -> Result<(String, String, i64), LspError> {
        let text = match override_text {
            Some(buf) => buf.to_string(),
            None => tokio::fs::read_to_string(canonical_doc)
                .await
                .map_err(|_| {
                    LspError::new(
                        StatusCode::NOT_FOUND,
                        "document_not_found",
                        "Could not read document inside worktree",
                    )
                })?,
        };
        let uri = path_to_file_uri(canonical_doc)?;
        let digest = sha256_hex(text.as_bytes());
        let deadline = Instant::now() + write_timeout;
        let _sync = tokio::time::timeout(write_timeout, self.document_sync.lock())
            .await
            .map_err(|_| {
                LspError::new(
                    StatusCode::GATEWAY_TIMEOUT,
                    "lsp_request_timeout",
                    "Timed out waiting for another document sync",
                )
            })?;
        let write_timeout = remaining_from(deadline);
        let planned = {
            let docs = self.open_documents.lock().await;
            if let Some(existing) = docs.get(canonical_doc) {
                if existing.content_sha256 == digest {
                    None
                } else {
                    Some((false, existing.version.saturating_add(1)))
                }
            } else {
                Some((true, 1))
            }
        };
        let mut write = DocumentWriteGuard {
            unhealthy: &self.unhealthy,
            recorded: planned.is_none(),
        };
        let current_version = match planned {
            Some((true, version)) => {
                self.send_notification(
                    "textDocument/didOpen",
                    json!({
                        "textDocument": {
                            "uri": uri,
                            "languageId": language_id,
                            "version": version,
                            "text": text,
                        }
                    }),
                    write_timeout,
                )
                .await?;
                self.open_documents.lock().await.insert(
                    canonical_doc.clone(),
                    OpenDocument {
                        uri: uri.clone(),
                        version,
                        content_sha256: digest,
                        text: text.clone(),
                    },
                );
                version
            }
            Some((false, version)) => {
                self.send_notification(
                    "textDocument/didChange",
                    json!({
                        "textDocument": {
                            "uri": uri,
                            "version": version,
                        },
                        "contentChanges": [{ "text": text }],
                    }),
                    write_timeout,
                )
                .await?;
                self.open_documents.lock().await.insert(
                    canonical_doc.clone(),
                    OpenDocument {
                        uri: uri.clone(),
                        version,
                        content_sha256: digest,
                        text: text.clone(),
                    },
                );
                version
            }
            None => {
                let docs = self.open_documents.lock().await;
                docs.get(canonical_doc).map(|d| d.version).unwrap_or(1)
            }
        };
        write.recorded = true;
        Ok((uri, text, current_version))
    }

    pub async fn definition(
        &self,
        query: DocumentPositionQuery<'_>,
    ) -> Result<Vec<NormalizedLocation>, LspError> {
        self.position_locations("textDocument/definition", query, None)
            .await
    }

    pub async fn type_definition(
        &self,
        query: DocumentPositionQuery<'_>,
    ) -> Result<Vec<NormalizedLocation>, LspError> {
        self.position_locations("textDocument/typeDefinition", query, None)
            .await
    }

    async fn position_locations(
        &self,
        method: &'static str,
        query: DocumentPositionQuery<'_>,
        context: Option<Value>,
    ) -> Result<Vec<NormalizedLocation>, LspError> {
        validate_readonly_method(method)?;
        let deadline = Instant::now() + query.timeout;
        let (uri, text, _) = self
            .sync_document(
                query.canonical_doc,
                query.language_id,
                query.override_text,
                remaining_from(deadline),
            )
            .await?;
        let encoded_col = convert_utf8_col_to_encoding(
            line_at(&text, query.line),
            query.utf8_character,
            self.position_encoding,
        );
        let mut params = json!({
            "textDocument": { "uri": uri },
            "position": { "line": query.line, "character": encoded_col }
        });
        if let (Some(ctx), Some(obj)) = (context, params.as_object_mut()) {
            obj.insert("context".to_string(), ctx);
        }
        let raw = self
            .send_request(method, params, remaining_from(deadline))
            .await?;
        Ok(self.normalize_locations(&raw).await)
    }

    pub async fn references(
        &self,
        query: DocumentPositionQuery<'_>,
        include_declaration: bool,
    ) -> Result<Vec<NormalizedLocation>, LspError> {
        self.position_locations(
            "textDocument/references",
            query,
            Some(json!({ "includeDeclaration": include_declaration })),
        )
        .await
    }

    pub async fn hover(
        &self,
        query: DocumentPositionQuery<'_>,
    ) -> Result<Option<String>, LspError> {
        let deadline = Instant::now() + query.timeout;
        let (uri, text, _) = self
            .sync_document(
                query.canonical_doc,
                query.language_id,
                query.override_text,
                remaining_from(deadline),
            )
            .await?;
        let encoded_col = convert_utf8_col_to_encoding(
            line_at(&text, query.line),
            query.utf8_character,
            self.position_encoding,
        );
        let raw = self
            .send_request(
                "textDocument/hover",
                json!({
                    "textDocument": { "uri": uri },
                    "position": { "line": query.line, "character": encoded_col }
                }),
                remaining_from(deadline),
            )
            .await?;
        Ok(extract_hover_text(&raw))
    }

    pub async fn document_symbols(
        &self,
        canonical_doc: &PathBuf,
        language_id: &str,
        override_text: Option<&str>,
        timeout: Duration,
    ) -> Result<Vec<NormalizedSymbol>, LspError> {
        let deadline = Instant::now() + timeout;
        let (uri, text, _) = self
            .sync_document(
                canonical_doc,
                language_id,
                override_text,
                remaining_from(deadline),
            )
            .await?;
        let rel_path = self
            .worktree_root
            .normalize_returned_uri(&uri)
            .unwrap_or_default();
        let raw = self
            .send_request(
                "textDocument/documentSymbol",
                json!({
                    "textDocument": { "uri": uri }
                }),
                remaining_from(deadline),
            )
            .await?;
        let open_texts = self.snapshot_open_texts_by_rel_path().await;
        Ok(self.normalize_document_symbols(&raw, &rel_path, &text, &open_texts))
    }

    pub async fn workspace_symbols(
        &self,
        query: &str,
        timeout: Duration,
    ) -> Result<Vec<NormalizedSymbol>, LspError> {
        let raw = self
            .send_request("workspace/symbol", json!({ "query": query }), timeout)
            .await?;
        let open_texts = self.snapshot_open_texts_by_rel_path().await;
        Ok(self.normalize_workspace_symbols(&raw, &open_texts))
    }

    pub async fn diagnostics_for_document(
        &self,
        canonical_doc: &PathBuf,
        language_id: &str,
        override_text: Option<&str>,
        pull_timeout: Duration,
    ) -> Result<DocumentDiagnostics, LspError> {
        let deadline = Instant::now() + pull_timeout;
        let (uri, text, version) = self
            .sync_document(
                canonical_doc,
                language_id,
                override_text,
                remaining_from(deadline),
            )
            .await?;
        if let Some((generation, document_version, items)) =
            self.cached_diagnostics(&uri, version).await
        {
            return Ok(DocumentDiagnostics {
                generation: Some(generation),
                document_version,
                items,
                state: DiagnosticsState::Complete,
            });
        }
        let indexing_before_pull = self.is_indexing().await;
        let pull_result = self
            .send_request(
                "textDocument/diagnostic",
                json!({ "textDocument": { "uri": uri } }),
                remaining_from(deadline),
            )
            .await;
        match pull_result {
            Ok(pulled) => {
                if let Some(items) = pulled.get("items").and_then(Value::as_array) {
                    if items.is_empty() && self.is_indexing().await {
                        return Ok(DocumentDiagnostics {
                            generation: None,
                            document_version: Some(version),
                            items: Vec::new(),
                            state: DiagnosticsState::Indexing,
                        });
                    }
                    if items.is_empty() && indexing_before_pull {
                        match self
                            .send_request(
                                "textDocument/diagnostic",
                                json!({ "textDocument": { "uri": uri } }),
                                remaining_from(deadline),
                            )
                            .await
                        {
                            Ok(repulled) => {
                                if let Some(reitems) =
                                    repulled.get("items").and_then(Value::as_array)
                                {
                                    if reitems.is_empty() && self.is_indexing().await {
                                        return Ok(DocumentDiagnostics {
                                            generation: None,
                                            document_version: Some(version),
                                            items: Vec::new(),
                                            state: DiagnosticsState::Indexing,
                                        });
                                    }
                                    return Ok(self.complete_pulled_diagnostics(
                                        &uri, &text, version, reitems,
                                    ));
                                }
                            }
                            Err(err)
                                if err.code == "lsp_connection_closed"
                                    || self.unhealthy.load(Ordering::Acquire) =>
                            {
                                return Err(err);
                            }
                            Err(_) => {
                                return Ok(DocumentDiagnostics {
                                    generation: None,
                                    document_version: Some(version),
                                    items: Vec::new(),
                                    state: DiagnosticsState::Indexing,
                                });
                            }
                        }
                    }
                    return Ok(self.complete_pulled_diagnostics(&uri, &text, version, items));
                }
            }
            Err(err) => {
                if err.code == "lsp_connection_closed" || self.unhealthy.load(Ordering::Acquire) {
                    return Err(err);
                }
            }
        }
        let wait_deadline =
            Instant::now() + remaining_from(deadline).min(self.push_diagnostics_wait);
        loop {
            let notified = self.diagnostics_notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if let Some((generation, document_version, items)) =
                self.cached_diagnostics(&uri, version).await
            {
                return Ok(DocumentDiagnostics {
                    generation: Some(generation),
                    document_version,
                    items,
                    state: DiagnosticsState::Complete,
                });
            }
            if self.unhealthy.load(Ordering::Acquire) {
                return Err(LspError::new(
                    StatusCode::BAD_GATEWAY,
                    "lsp_connection_closed",
                    "LSP server exited unexpectedly",
                ));
            }
            if tokio::time::timeout(remaining_from(wait_deadline), notified)
                .await
                .is_err()
            {
                break;
            }
        }
        if self.is_indexing().await {
            return Ok(DocumentDiagnostics {
                generation: None,
                document_version: Some(version),
                items: Vec::new(),
                state: DiagnosticsState::Indexing,
            });
        }
        if let Some((generation, document_version)) =
            self.settle_provisional_empty(&uri, version).await
        {
            return Ok(DocumentDiagnostics {
                generation: Some(generation),
                document_version,
                items: Vec::new(),
                state: DiagnosticsState::Complete,
            });
        }
        Ok(DocumentDiagnostics {
            generation: Some(0),
            document_version: Some(version),
            items: Vec::new(),
            state: DiagnosticsState::Pending,
        })
    }

    fn complete_pulled_diagnostics(
        &self,
        uri: &str,
        text: &str,
        version: i64,
        items: &[Value],
    ) -> DocumentDiagnostics {
        let rel_path = self
            .worktree_root
            .normalize_returned_uri(uri)
            .unwrap_or_default();
        let gen_num = self.diagnostics_generation.fetch_add(1, Ordering::Relaxed) + 1;
        let normalized = normalize_diagnostic_items(
            items,
            &rel_path,
            text,
            self.position_encoding,
            gen_num,
            Some(version),
        );
        DocumentDiagnostics {
            generation: Some(gen_num),
            document_version: Some(version),
            items: normalized,
            state: DiagnosticsState::Complete,
        }
    }

    async fn is_indexing(&self) -> bool {
        self.indexing_state.lock().await.is_indexing()
    }

    async fn cached_diagnostics(
        &self,
        uri: &str,
        version: i64,
    ) -> Option<(u64, Option<i64>, Vec<NormalizedDiagnostic>)> {
        let stored = self.diagnostics.lock().await.get(uri).cloned()?;
        (!stored.provisional_indexing_empty && stored.document_version.is_none_or(|v| v == version))
            .then_some((stored.generation, stored.document_version, stored.items))
    }

    async fn settle_provisional_empty(
        &self,
        uri: &str,
        version: i64,
    ) -> Option<(u64, Option<i64>)> {
        let mut guard = self.diagnostics.lock().await;
        let stored = guard.get_mut(uri)?;
        if !stored.provisional_indexing_empty
            || stored.document_version.is_some_and(|v| v != version)
        {
            return None;
        }
        let gen_num = self.diagnostics_generation.fetch_add(1, Ordering::Relaxed) + 1;
        stored.generation = gen_num;
        stored.provisional_indexing_empty = false;
        Some((gen_num, stored.document_version))
    }

    pub async fn send_request(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, LspError> {
        validate_readonly_method(method)?;
        let deadline = Instant::now() + timeout;
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().await.insert(id, tx);
        let payload = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        if let Err(err) =
            write_lsp_message_with_timeout(&self.stdin, &payload, remaining_from(deadline)).await
        {
            self.pending.lock().await.remove(&id);
            self.unhealthy.store(true, Ordering::Release);
            return Err(err);
        }
        match tokio::time::timeout(remaining_from(deadline), rx).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => {
                self.unhealthy.store(true, Ordering::Release);
                Err(LspError::new(
                    StatusCode::BAD_GATEWAY,
                    "lsp_connection_closed",
                    "LSP server closed before replying",
                ))
            }
            Err(_) => {
                self.pending.lock().await.remove(&id);
                if self
                    .send_notification("$/cancelRequest", json!({ "id": id }), CANCEL_WRITE_TIMEOUT)
                    .await
                    .is_err()
                {
                    self.unhealthy.store(true, Ordering::Release);
                }
                Err(LspError::new(
                    StatusCode::GATEWAY_TIMEOUT,
                    "lsp_request_timeout",
                    format!("LSP request `{method}` timed out and was cancelled"),
                ))
            }
        }
    }

    pub async fn send_notification(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<(), LspError> {
        validate_readonly_method(method)?;
        let res = write_lsp_message_with_timeout(
            &self.stdin,
            &json!({
                "jsonrpc": "2.0",
                "method": method,
                "params": params,
            }),
            timeout,
        )
        .await;
        if res.is_err() {
            self.unhealthy.store(true, Ordering::Release);
        }
        res
    }

    pub async fn shutdown_gracefully(&self, timeout: Duration) -> bool {
        if self.is_unhealthy() {
            return false;
        }
        let deadline = Instant::now() + timeout;
        if self
            .send_request("shutdown", Value::Null, remaining_from(deadline))
            .await
            .is_err()
        {
            return false;
        }
        self.send_notification("exit", Value::Null, remaining_from(deadline))
            .await
            .is_ok()
    }

    async fn snapshot_open_texts_by_rel_path(&self) -> HashMap<String, String> {
        let docs = self.open_documents.lock().await;
        let mut out = HashMap::with_capacity(docs.len());
        for (path, doc) in docs.iter() {
            if let Ok(rel) = path.strip_prefix(self.worktree_root.path()) {
                out.insert(rel.to_string_lossy().replace('\\', "/"), doc.text.clone());
            }
        }
        out
    }

    async fn normalize_locations(&self, raw: &Value) -> Vec<NormalizedLocation> {
        let open_texts = self.snapshot_open_texts_by_rel_path().await;
        let mut out = Vec::new();
        match raw {
            Value::Array(items) => {
                for item in items {
                    if let Some(loc) = self.normalize_single_location(item, &open_texts) {
                        out.push(loc);
                    }
                }
            }
            Value::Object(_) => {
                if let Some(loc) = self.normalize_single_location(raw, &open_texts) {
                    out.push(loc);
                }
            }
            _ => {}
        }
        out
    }

    fn normalize_single_location(
        &self,
        item: &Value,
        open_texts: &HashMap<String, String>,
    ) -> Option<NormalizedLocation> {
        let (uri, range_val) =
            if let Some(target_uri) = item.get("targetUri").and_then(Value::as_str) {
                (
                    target_uri,
                    item.get("targetSelectionRange")
                        .or_else(|| item.get("targetRange"))?,
                )
            } else {
                (item.get("uri").and_then(Value::as_str)?, item.get("range")?)
            };
        let rel_path = self.worktree_root.normalize_returned_uri(uri)?;
        let text = if let Some(buf) = open_texts.get(&rel_path) {
            buf.clone()
        } else {
            let doc_path = self.worktree_root.path().join(&rel_path);
            std::fs::read_to_string(&doc_path).unwrap_or_default()
        };
        let range = normalize_range(range_val, &text, self.position_encoding)?;
        Some(NormalizedLocation {
            path: rel_path,
            range,
        })
    }

    fn normalize_document_symbols(
        &self,
        raw: &Value,
        rel_path: &str,
        text: &str,
        open_texts: &HashMap<String, String>,
    ) -> Vec<NormalizedSymbol> {
        let Some(arr) = raw.as_array() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for item in arr {
            self.collect_symbol_recursive(item, rel_path, text, None, open_texts, &mut out);
        }
        out
    }

    fn collect_symbol_recursive(
        &self,
        item: &Value,
        default_rel_path: &str,
        text: &str,
        parent_name: Option<&str>,
        open_texts: &HashMap<String, String>,
        out: &mut Vec<NormalizedSymbol>,
    ) {
        let Some(name) = item.get("name").and_then(Value::as_str) else {
            return;
        };
        let kind = item.get("kind").and_then(Value::as_u64).unwrap_or(0);
        let container_name = item
            .get("containerName")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned)
            .or_else(|| parent_name.map(ToOwned::to_owned));

        if let Some(location) = item.get("location") {
            if let Some(loc) = self.normalize_single_location(location, open_texts) {
                out.push(NormalizedSymbol {
                    name: name.to_string(),
                    kind,
                    path: loc.path,
                    range: loc.range,
                    container_name,
                });
            }
            return;
        }
        if let Some(range_val) = item.get("selectionRange").or_else(|| item.get("range"))
            && let Some(range) = normalize_range(range_val, text, self.position_encoding)
        {
            out.push(NormalizedSymbol {
                name: name.to_string(),
                kind,
                path: default_rel_path.to_string(),
                range,
                container_name,
            });
        }
        if let Some(children) = item.get("children").and_then(Value::as_array) {
            for child in children {
                self.collect_symbol_recursive(
                    child,
                    default_rel_path,
                    text,
                    Some(name),
                    open_texts,
                    out,
                );
            }
        }
    }

    fn normalize_workspace_symbols(
        &self,
        raw: &Value,
        open_texts: &HashMap<String, String>,
    ) -> Vec<NormalizedSymbol> {
        let Some(arr) = raw.as_array() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for item in arr {
            let Some(name) = item.get("name").and_then(Value::as_str) else {
                continue;
            };
            let kind = item.get("kind").and_then(Value::as_u64).unwrap_or(0);
            let container_name = item
                .get("containerName")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned);
            let Some(location) = item.get("location") else {
                continue;
            };
            if let Some(loc) = self.normalize_single_location(location, open_texts) {
                out.push(NormalizedSymbol {
                    name: name.to_string(),
                    kind,
                    path: loc.path,
                    range: loc.range,
                    container_name,
                });
            }
        }
        out
    }
}

impl Drop for LspConnection {
    fn drop(&mut self) {
        self.reader_task.abort();
    }
}

fn remaining_from(deadline: Instant) -> Duration {
    deadline.saturating_duration_since(Instant::now())
}

fn normalize_range(val: &Value, text: &str, encoding: PositionEncoding) -> Option<NormalizedRange> {
    let start = val.get("start")?;
    let end = val.get("end")?;
    let start_line = start.get("line")?.as_u64()? as u32;
    let start_raw = start.get("character")?.as_u64()? as u32;
    let end_line = end.get("line")?.as_u64()? as u32;
    let end_raw = end.get("character")?.as_u64()? as u32;
    let start_character =
        convert_encoding_col_to_utf8(line_at(text, start_line), start_raw, encoding);
    let end_character = convert_encoding_col_to_utf8(line_at(text, end_line), end_raw, encoding);
    Some(NormalizedRange {
        start_line,
        start_character,
        end_line,
        end_character,
        encoding: "utf-8".to_string(),
    })
}

fn normalize_diagnostic_items(
    items: &[Value],
    rel_path: &str,
    text: &str,
    encoding: PositionEncoding,
    generation: u64,
    document_version: Option<i64>,
) -> Vec<NormalizedDiagnostic> {
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let Some(range_val) = item.get("range") else {
            continue;
        };
        let Some(range) = normalize_range(range_val, text, encoding) else {
            continue;
        };
        let severity = item.get("severity").and_then(Value::as_u64).unwrap_or(1);
        let code = item.get("code").and_then(|c| {
            c.as_str()
                .map(ToOwned::to_owned)
                .or_else(|| c.as_i64().map(|n| n.to_string()))
        });
        let source = item
            .get("source")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        let message = item
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        out.push(NormalizedDiagnostic {
            path: rel_path.to_string(),
            severity,
            code,
            source,
            message,
            range,
            generation,
            document_version,
        });
    }
    out
}

async fn write_lsp_message_with_timeout(
    stdin: &Arc<Mutex<ChildStdin>>,
    payload: &Value,
    timeout: Duration,
) -> Result<(), LspError> {
    if timeout.is_zero() {
        return Err(LspError::new(
            StatusCode::GATEWAY_TIMEOUT,
            "lsp_request_timeout",
            "LSP write deadline exceeded before acquiring stdin",
        ));
    }
    let body = serde_json::to_vec(payload).map_err(|_| {
        LspError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "lsp_encode_failed",
            "Could not serialize JSON-RPC payload",
        )
    })?;
    let header = format!("Content-Length: {}\r\n\r\n", body.len());
    let write_future = async move {
        let mut guard = stdin.lock().await;
        guard.write_all(header.as_bytes()).await.map_err(|_| {
            LspError::new(
                StatusCode::BAD_GATEWAY,
                "lsp_write_failed",
                "Failed to write LSP message header",
            )
        })?;
        guard.write_all(&body).await.map_err(|_| {
            LspError::new(
                StatusCode::BAD_GATEWAY,
                "lsp_write_failed",
                "Failed to write LSP message body",
            )
        })?;
        guard.flush().await.map_err(|_| {
            LspError::new(
                StatusCode::BAD_GATEWAY,
                "lsp_write_failed",
                "Failed to flush LSP message",
            )
        })?;
        Ok(())
    };
    tokio::time::timeout(timeout, write_future)
        .await
        .map_err(|_| {
            LspError::new(
                StatusCode::GATEWAY_TIMEOUT,
                "lsp_request_timeout",
                "Timed out writing JSON-RPC frame to LSP stdin",
            )
        })?
}

async fn read_lsp_message(reader: &mut BufReader<ChildStdout>) -> Option<Value> {
    let mut content_length: Option<usize> = None;
    let mut header_count = 0usize;
    loop {
        let mut line = String::new();
        let n = (&mut *reader)
            .take((MAX_LSP_HEADER_LINE_BYTES + 1) as u64)
            .read_line(&mut line)
            .await
            .ok()?;
        if n == 0 {
            return None;
        }
        if line.len() > MAX_LSP_HEADER_LINE_BYTES || !line.ends_with('\n') {
            return None;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        header_count += 1;
        if header_count > MAX_LSP_HEADERS {
            return None;
        }
        if let Some((name, value)) = trimmed.split_once(':')
            && name.trim().eq_ignore_ascii_case("content-length")
            && let Ok(len) = value.trim().parse::<usize>()
        {
            content_length = Some(len);
        }
    }
    let len = content_length?;
    if len == 0 || len > MAX_LSP_MESSAGE_BYTES {
        return None;
    }
    let mut body = vec![0u8; len];
    reader.read_exact(&mut body).await.ok()?;
    serde_json::from_slice::<Value>(&body).ok()
}

struct ReaderLoopContext {
    stdin: Arc<Mutex<ChildStdin>>,
    worktree_root: CanonicalWorktreeRoot,
    pending: PendingResponseMap,
    diagnostics: Arc<Mutex<HashMap<String, StoredDiagnostics>>>,
    diagnostics_notify: Arc<Notify>,
    indexing_state: Arc<Mutex<IndexingState>>,
    open_documents: Arc<Mutex<HashMap<PathBuf, OpenDocument>>>,
    diagnostics_generation: Arc<AtomicU64>,
    discarded_late_responses: Arc<AtomicU64>,
    discarded_stale_diagnostics: Arc<AtomicU64>,
    blocked_server_edits: Arc<AtomicU64>,
    unhealthy: Arc<AtomicBool>,
    encoding_slot: Arc<Mutex<PositionEncoding>>,
}

fn spawn_reader_loop(stdout: ChildStdout, ctx: ReaderLoopContext) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut reader = BufReader::new(stdout);
        while let Some(msg) = read_lsp_message(&mut reader).await {
            handle_incoming_message(&ctx, msg).await;
        }
        ctx.unhealthy.store(true, Ordering::Release);
        ctx.diagnostics_notify.notify_waiters();
        let mut pending_guard = ctx.pending.lock().await;
        for (_, tx) in pending_guard.drain() {
            let _ = tx.send(Err(LspError::new(
                StatusCode::BAD_GATEWAY,
                "lsp_connection_closed",
                "LSP server exited unexpectedly",
            )));
        }
    })
}

async fn handle_incoming_message(ctx: &ReaderLoopContext, msg: Value) {
    let has_id = msg.get("id").is_some();
    let method = msg.get("method").and_then(Value::as_str);

    if has_id && method.is_none() {
        let Some(id) = msg.get("id").and_then(Value::as_u64) else {
            return;
        };
        let sender = ctx.pending.lock().await.remove(&id);
        let Some(tx) = sender else {
            ctx.discarded_late_responses.fetch_add(1, Ordering::Relaxed);
            return;
        };
        if let Some(err) = msg.get("error") {
            let err_msg = err
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("LSP server error")
                .to_string();
            let _ = tx.send(Err(LspError::new(
                StatusCode::BAD_GATEWAY,
                "lsp_server_error",
                err_msg,
            )));
        } else {
            let result = msg.get("result").cloned().unwrap_or(Value::Null);
            let _ = tx.send(Ok(result));
        }
        return;
    }

    if let (Some(id), Some(method_name)) = (msg.get("id"), method) {
        if matches!(
            method_name,
            "window/workDoneProgress/create" | "workspace/diagnostic/refresh"
        ) {
            if method_name == "workspace/diagnostic/refresh" {
                ctx.diagnostics.lock().await.clear();
                ctx.diagnostics_notify.notify_waiters();
            }
            let reply = json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": Value::Null
            });
            if write_lsp_message_with_timeout(&ctx.stdin, &reply, SERVER_REPLY_WRITE_TIMEOUT)
                .await
                .is_err()
            {
                ctx.unhealthy.store(true, Ordering::Release);
            }
            return;
        }
        ctx.blocked_server_edits.fetch_add(1, Ordering::Relaxed);
        let reply = json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {
                "code": -32601,
                "message": format!("Read-only LSP bridge rejects server request `{method_name}`")
            }
        });
        if write_lsp_message_with_timeout(&ctx.stdin, &reply, SERVER_REPLY_WRITE_TIMEOUT)
            .await
            .is_err()
        {
            ctx.unhealthy.store(true, Ordering::Release);
        }
        return;
    }

    if let (Some(method_name), Some(params)) = (method, msg.get("params")) {
        match method_name {
            "textDocument/publishDiagnostics" => {
                handle_publish_diagnostics(ctx, params).await;
            }
            "$/progress" => {
                handle_progress_notification(ctx, params).await;
            }
            "experimental/serverStatus" => {
                handle_server_status_notification(ctx, params).await;
            }
            _ => {}
        }
    }
}

fn progress_token_key(token: &Value) -> Option<String> {
    match token {
        Value::String(s) => Some(format!("s:{s}")),
        Value::Number(n) => Some(format!("n:{n}")),
        _ => None,
    }
}

async fn handle_progress_notification(ctx: &ReaderLoopContext, params: &Value) {
    let Some(token_key) = params.get("token").and_then(progress_token_key) else {
        return;
    };
    let Some(kind) = params
        .get("value")
        .and_then(|v| v.get("kind"))
        .and_then(Value::as_str)
    else {
        return;
    };
    match kind {
        "begin" => {
            let mut state = ctx.indexing_state.lock().await;
            if state.active_progress_tokens.len() < MAX_ACTIVE_PROGRESS_TOKENS {
                state.active_progress_tokens.insert(token_key);
            }
        }
        "end" => {
            ctx.indexing_state
                .lock()
                .await
                .active_progress_tokens
                .remove(&token_key);
            ctx.diagnostics_notify.notify_waiters();
        }
        _ => {}
    }
}

async fn handle_server_status_notification(ctx: &ReaderLoopContext, params: &Value) {
    let Some(quiescent) = params.get("quiescent").and_then(Value::as_bool) else {
        return;
    };
    ctx.indexing_state.lock().await.server_quiescent = Some(quiescent);
    if quiescent {
        ctx.diagnostics_notify.notify_waiters();
    }
}

async fn handle_publish_diagnostics(ctx: &ReaderLoopContext, params: &Value) {
    let Some(uri) = params.get("uri").and_then(Value::as_str) else {
        return;
    };
    let Some(rel_path) = ctx.worktree_root.normalize_returned_uri(uri) else {
        return;
    };
    let incoming_version = params.get("version").and_then(Value::as_i64);
    let (current_version, text) = {
        let docs = ctx.open_documents.lock().await;
        docs.values()
            .find(|doc| doc.uri == uri)
            .map(|doc| (Some(doc.version), doc.text.clone()))
            .unwrap_or_else(|| {
                let disk = std::fs::read_to_string(ctx.worktree_root.path().join(&rel_path))
                    .unwrap_or_default();
                (None, disk)
            })
    };
    if let (Some(incoming), Some(current)) = (incoming_version, current_version)
        && incoming < current
    {
        ctx.discarded_stale_diagnostics
            .fetch_add(1, Ordering::Relaxed);
        return;
    }
    let items = params
        .get("diagnostics")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    if items.is_empty() && ctx.indexing_state.lock().await.is_indexing() {
        ctx.diagnostics.lock().await.insert(
            uri.to_string(),
            StoredDiagnostics {
                generation: 0,
                document_version: incoming_version.or(current_version),
                items: Vec::new(),
                provisional_indexing_empty: true,
            },
        );
        return;
    }
    let encoding = *ctx.encoding_slot.lock().await;
    let gen_num = ctx.diagnostics_generation.fetch_add(1, Ordering::Relaxed) + 1;
    let normalized = normalize_diagnostic_items(
        items,
        &rel_path,
        &text,
        encoding,
        gen_num,
        incoming_version.or(current_version),
    );
    ctx.diagnostics.lock().await.insert(
        uri.to_string(),
        StoredDiagnostics {
            generation: gen_num,
            document_version: incoming_version.or(current_version),
            items: normalized,
            provisional_indexing_empty: false,
        },
    );
    ctx.diagnostics_notify.notify_waiters();
}

fn extract_hover_text(raw: &Value) -> Option<String> {
    if raw.is_null() {
        return None;
    }
    let contents = raw.get("contents")?;
    let text = match contents {
        Value::String(s) => s.trim().to_string(),
        Value::Object(map) => map
            .get("value")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_string(),
        Value::Array(items) => items
            .iter()
            .filter_map(|item| match item {
                Value::String(s) => Some(s.trim().to_string()),
                Value::Object(map) => map
                    .get("value")
                    .and_then(Value::as_str)
                    .map(|s| s.trim().to_string()),
                _ => None,
            })
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n"),
        _ => String::new(),
    };
    (!text.is_empty()).then_some(text)
}
